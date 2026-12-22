//! 正文配图加入图库：纯净阅读与网页快照共用的状态、弹窗与定位流程。
//!
//! 界面只负责收集当前文章的候选本地配图路径，真实校验、硬链接、去重与回滚
//! 全部落在 `fullfold-core`。任何迟到的后台回包都按「库代次 + 当前展示文章 +
//! 请求序号」三重校验后丢弃；切库 / 切文绝不把旧结果落到新页面。
use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::api::*;
use crate::*;

/// 把正文里的图片目标归一成 host / JS 共用的字典键。
/// 只做 percent-decode 与分隔符归一，不信任其中任何路径成分（核心会再次严格校验）。
pub(crate) fn canonical_dest_key(dest: &str) -> String {
    crate::reader_frames::percent_decode(dest.trim())
        .trim()
        .replace('\\', "/")
}

/// 是否属于当前文章可能被采纳的本地图片目标（排除远程、data、锚点）。
pub(crate) fn is_local_image_dest(raw: &str) -> bool {
    let raw = raw.trim();
    !raw.is_empty()
        && !raw.contains("://")
        && !raw.starts_with("//")
        && !raw.starts_with("data:")
        && !raw.starts_with('#')
}

/// 收集当前文章所有已存正文配图候选：`inline_images`、封面与正文内本地图片目标。
pub(crate) fn article_image_dests(item: &Item, markdown: Option<&str>) -> Vec<String> {
    let mut dests = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |raw: &str| {
        if !is_local_image_dest(raw) {
            return;
        }
        let key = canonical_dest_key(raw);
        if !key.is_empty() && seen.insert(key) {
            dests.push(raw.trim().to_string());
        }
    };
    for image in &item.inline_images {
        push(&image.path);
    }
    if let Some(cover) = item.cover.as_deref() {
        push(cover);
    }
    if let Some(markdown) = markdown {
        for target in crate::reader_frames::collect_local_image_targets(markdown) {
            push(&target);
        }
    }
    dests
}

/// 单篇文章的配图状态与在飞请求（存在 `ClipReaderState`，随切文重置）。
#[derive(Clone, Default)]
pub(crate) struct ImageAdoptState {
    /// 当前文章的本地正文配图候选（快照页右键白名单与状态查询共用）。
    pub dests: Vec<String>,
    pub statuses: HashMap<String, ArticleImageState>,
    /// 当前状态批次的序号：旧批次回包按序号丢弃。
    pub status_round: u64,
    /// 在飞请求：归一化目标键 → 请求序号。
    pub pending: HashMap<String, u64>,
    /// 恢复请求报错后的待复核反馈：状态批回包后按真实状态区分已恢复缺出处与真失败。
    pub restore_feedback: Option<crate::app::image_restore_feedback::PendingRestoreFeedback>,
}

impl ImageAdoptState {
    pub(crate) fn status_for(&self, dest: &str) -> Option<&ArticleImageState> {
        self.statuses.get(&canonical_dest_key(dest))
    }

    pub(crate) fn is_pending(&self, dest: &str) -> bool {
        self.pending.contains_key(&canonical_dest_key(dest))
    }
}

/// 应用级配图采纳流程状态（存在 `AppView`）。
#[derive(Default)]
pub(crate) struct AdoptFlowState {
    /// 当前库代次：切库递增，迟到回包据此丢弃。
    pub library_generation: u64,
    /// 全局递增的请求序号：文章内 pending 映射配合校验。
    pub request_seq: u64,
    /// 待定位的图库条目 `(原库根路径, item_id, 是否已发起查询)`，严格绑定原库与原图。
    pub pending_gallery_locate: Option<(std::path::PathBuf, ItemId, bool)>,
    /// 快照页内一次性配图菜单当前展开的目标 `(item_id, dest)`（用于诊断与防过期误加）。
    pub snapshot_menu: Option<(ItemId, String)>,
}

/// 校验「保存后定位」目标是否仍属于当前打开的资料库，避免切库后跳到错误图库。
pub(crate) fn saved_item_matches_library(
    current_root: Option<&std::path::Path>,
    target_root: &std::path::Path,
) -> bool {
    current_root.is_some_and(|root| root == target_root)
}

/// 单张配图入口点击动作：已记出处才定位；回收站确认恢复；缺出处显式补记采纳，浏览不写库。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArticleImageEntryAction { Locate(ItemId), Restore(ItemId), Adopt }

pub(crate) fn article_image_entry_action(
    state: Option<&ArticleImageState>,
) -> ArticleImageEntryAction {
    match state {
        Some(ArticleImageState::InGallery { id }) => ArticleImageEntryAction::Locate(id.clone()),
        Some(ArticleImageState::InTrash { id }) => ArticleImageEntryAction::Restore(id.clone()),
        _ => ArticleImageEntryAction::Adopt,
    }
}

/// 菜单 / 灯箱工具栏入口文案：已记入出处显示「✓ 已加入图库」；同图已在库但缺出处
/// 显示「补记出处」（显式点击才写入）；其余显示「＋ 加入图库」。
pub(crate) fn adopt_entry_label(state: Option<&ArticleImageState>) -> &'static str {
    match state {
        Some(ArticleImageState::InGallery { .. }) => crate::i18n::t("✓ 已加入图库"),
        Some(ArticleImageState::InGalleryUnlinked { .. }) => crate::i18n::t("补记出处"),
        _ => crate::i18n::t("＋ 加入图库"),
    }
}

/// 解析当前文章中与 `dest` 对应的真实本地正文配图目标（返回条目记录的原始写法）。
/// 只接受文章条目的本地配图候选：`inline_images`、封面或正文 Markdown 内本地图片目标。
pub(crate) fn resolve_article_image_dest(
    item: &Item,
    markdown: Option<&str>,
    dest: &str,
) -> Option<String> {
    if item.kind != ItemKind::Article || !is_local_image_dest(dest) {
        return None;
    }
    let wanted = canonical_dest_key(dest);
    if wanted.is_empty() {
        return None;
    }
    article_image_dests(item, markdown)
        .into_iter()
        .find(|raw| canonical_dest_key(raw) == wanted)
}

impl AppView {
    fn next_adopt_seq(&mut self) -> u64 {
        self.image_adopt_flow.request_seq = self.image_adopt_flow.request_seq.wrapping_add(1);
        self.image_adopt_flow.request_seq.max(1)
    }

    pub(crate) fn clip_shows_item(&self, article_id: &ItemId) -> bool {
        self.clip_reader.as_ref().is_some_and(|clip| {
            &clip.id == article_id
                && clip
                    .item
                    .as_ref()
                    .is_some_and(|item| &item.id == article_id && item.kind == ItemKind::Article)
        })
    }

    /// 校验目标配图确实属于当前展示的文章（防切文 / 切库 / 旧菜单误加）。
    pub(crate) fn current_article_image_dest(
        &self,
        item_id: &str,
        dest: &str,
    ) -> Option<(ItemId, String)> {
        let clip = self.clip_reader.as_ref()?;
        let item = clip.item.as_ref()?;
        if clip.id != item_id || item.id != item_id || item.kind != ItemKind::Article {
            return None;
        }
        let raw = resolve_article_image_dest(item, clip.markdown.as_deref(), dest)?;
        Some((item.id.clone(), raw))
    }

    /// 菜单 / 灯箱工具栏入口的当前目标与已知入库状态（未加载状态时为 `None`）。
    pub(crate) fn current_article_image_entry(
        &self,
        item_id: &str,
        dest: &str,
    ) -> Option<(ItemId, String, Option<ArticleImageState>)> {
        let (article_id, raw) = self.current_article_image_dest(item_id, dest)?;
        let state = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.image_adopt.status_for(&raw))
            .cloned();
        Some((article_id, raw, state))
    }

    fn set_clip_image_status(&mut self, key: &str, state: ArticleImageState) {
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.statuses.insert(key.to_string(), state);
        }
    }

    /// 文章提交后向后台查询候选配图的当前入库状态（纯桌面真实库）。
    pub(crate) fn request_article_image_statuses(
        &mut self,
        article_id: ItemId,
        dests: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if dests.is_empty() || !self.clip_shows_item(&article_id) {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.dests = dests.clone();
            clip.image_adopt.statuses.clear();
            clip.image_adopt.pending.clear();
            clip.image_adopt.restore_feedback = None;
        }
        if self.fake_backend || cfg!(target_family = "wasm") {
            cx.notify();
            return;
        }
        let round = self.next_adopt_seq();
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.status_round = round;
        }
        let library_gen = self.image_adopt_flow.library_generation;
        self.bg.send(Job::ArticleImageStatuses {
            library_gen,
            article_id,
            round,
            dests,
        });
        cx.notify();
    }

    /// 阅读区 / 快照点击「加入图库」：按已知状态分流，不自动恢复、不自动复制。
    pub(crate) fn request_adopt_article_image(
        &mut self,
        article_id: ItemId,
        dest: String,
        cx: &mut Context<Self>,
    ) {
        if !self.clip_shows_item(&article_id) {
            return;
        }
        let key = canonical_dest_key(&dest);
        if key.is_empty() {
            return;
        }
        let Some(clip) = self.clip_reader.as_ref() else {
            return;
        };
        if clip.image_adopt.is_pending(&key) {
            return;
        }
        let state = clip.image_adopt.statuses.get(&key).cloned();
        match article_image_entry_action(state.as_ref()) {
            ArticleImageEntryAction::Locate(id) => {
                self.request_locate_gallery_item(id, cx);
                return;
            }
            ArticleImageEntryAction::Restore(id) => {
                self.open_adopt_restore_dialog(article_id, key, id, cx);
                return;
            }
            ArticleImageEntryAction::Adopt => {}
        }
        let request_id = self.next_adopt_seq();
        let library_gen = self.image_adopt_flow.library_generation;
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.pending.insert(key.clone(), request_id);
        }
        self.bg.send(Job::AdoptArticleImage {
            library_gen,
            request_id,
            article_id,
            dest: key,
        });
        self.notify_reader_text_view(cx); cx.notify();
    }

    /// 明确点击「保存副本」后才发起的独立复制任务。
    pub(crate) fn send_save_article_image_copy(
        &mut self,
        article_id: ItemId,
        dest: String,
        cx: &mut Context<Self>,
    ) {
        if !self.clip_shows_item(&article_id) {
            return;
        }
        let key = canonical_dest_key(&dest);
        if key.is_empty() {
            return;
        }
        if self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.image_adopt.is_pending(&key))
        {
            return;
        }
        let request_id = self.next_adopt_seq();
        let library_gen = self.image_adopt_flow.library_generation;
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.pending.insert(key.clone(), request_id);
        }
        self.bg.send(Job::SaveArticleImageCopy {
            library_gen,
            request_id,
            article_id,
            dest: key,
        });
        cx.notify();
    }

    /// 用户在回收站提示中确认「恢复」后：仅恢复该既有条目，不复制。
    pub(crate) fn send_restore_adopted_image(
        &mut self,
        article_id: ItemId,
        dest: String,
        existing_id: ItemId,
        cx: &mut Context<Self>,
    ) {
        if !self.clip_shows_item(&article_id) {
            return;
        }
        let key = canonical_dest_key(&dest);
        if key.is_empty() || existing_id.is_empty() {
            return;
        }
        let request_id = self.next_adopt_seq();
        let library_gen = self.image_adopt_flow.library_generation;
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.pending.insert(key.clone(), request_id);
        }
        self.bg.send(Job::RestoreAdoptedImage {
            library_gen,
            request_id,
            article_id,
            dest: key,
            item_id: existing_id,
        });
        cx.notify();
    }

    fn open_adopt_restore_dialog(
        &mut self,
        article_id: ItemId,
        dest: String,
        existing_id: ItemId,
        cx: &mut Context<Self>,
    ) {
        self.open_adopt_dialog(
            DialogKind::AdoptRestoreImage {
                article_id,
                dest,
                existing_id,
            },
            cx,
        );
    }

    fn open_adopt_save_copy_dialog(
        &mut self,
        article_id: ItemId,
        dest: String,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        self.open_adopt_dialog(
            DialogKind::AdoptSaveCopy {
                article_id,
                dest,
                reason,
            },
            cx,
        );
    }

    fn open_adopt_dialog(&mut self, kind: DialogKind, cx: &mut Context<Self>) {
        self.dismiss_transient_overlays();
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind,
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    /// 应用配图状态批回包；切库 / 切文 / 旧批次一律丢弃。
    pub(crate) fn apply_article_image_statuses(
        &mut self,
        library_gen: u64,
        article_id: ItemId,
        round: u64,
        result: std::result::Result<Vec<ArticleImageStatus>, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.image_adopt_flow.library_generation {
            return;
        }
        let matches = self.clip_reader.as_ref().is_some_and(|clip| {
            clip.id == article_id
                && clip.image_adopt.status_round == round
                && clip
                    .item
                    .as_ref()
                    .is_some_and(|item| item.id == article_id)
        });
        if !matches {
            return;
        }
        let Ok(statuses) = result else {
            self.resolve_restore_feedback_after_statuses(cx);
            return;
        };
        let mut map = HashMap::new();
        for status in statuses {
            map.insert(canonical_dest_key(&status.dest), status.state);
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.statuses = map;
        }
        self.resolve_restore_feedback_after_statuses(cx);
        let mut removed = 0usize;
        if self
            .clip_images
            .pick
            .as_ref()
            .is_some_and(|pick| pick.article_id == article_id)
        {
            let (dests, statuses) = self
                .clip_reader
                .as_ref()
                .map(|clip| (clip.image_adopt.dests.clone(), clip.image_adopt.statuses.clone()))
                .unwrap_or_default();
            let usable: HashSet<String> =
                state::clip_images::pick_usable_keys(&dests, &statuses)
                    .into_iter()
                    .collect();
            if let Some(pick) = &mut self.clip_images.pick {
                let before = pick.selected.len();
                pick.selected.retain(|key| usable.contains(key));
                removed = before - pick.selected.len();
            }
        }
        if removed > 0 {
            self.show_notice(crate::i18n::tf(
                "已排除 {count} 张不可用配图",
                &[("count", format!("{removed}"))],
            ));
        }
        self.notify_reader_text_view(cx); cx.notify();
    }

    /// 应用「加入图库 / 保存副本」回包；仅当仍停留在同一篇文章且请求序号匹配时生效。
    pub(crate) fn apply_article_image_adopted(
        &mut self,
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
        copy: bool,
        result: std::result::Result<AdoptImageOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.image_adopt_flow.library_generation || !self.clip_shows_item(&article_id)
        {
            return;
        }
        let key = canonical_dest_key(&dest);
        let current = self.clip_reader.as_ref().is_some_and(|clip| {
            clip.image_adopt.pending.get(&key) == Some(&request_id)
        });
        if !current {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.pending.remove(&key);
        }
        match result {
            Ok(AdoptImageOutcome::Added { id }) => {
                self.clip_images.sources.remove(&id);
                self.set_clip_image_status(&key, ArticleImageState::InGallery { id: id.clone() });
                if let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) {
                    let (title, body) = if copy {
                        (
                            crate::i18n::t("已保存副本"),
                            crate::i18n::t("已保存独立副本到图库（收件箱），原文图片已保留。"),
                        )
                    } else {
                        (
                            crate::i18n::t("已加入图库"),
                            crate::i18n::t("已加入图库（收件箱），剪藏和图库共用同一张原图。"),
                        )
                    };
                    self.notices.apply(
                        crate::ui::notifications::NoticeRequest::Important {
                            key: "adopt-saved".into(),
                            title: title.into(),
                            body: body.into(),
                            tone: crate::ui::notifications::Tone::Success,
                            action: Some(crate::ui::notifications::NoticeAction::LocateGalleryItem {
                                library_root,
                                item_id: id,
                            }),
                        },
                        web_time::Instant::now(),
                    );
                } else {
                    let notice = if copy {
                        crate::i18n::t("已保存独立副本到图库（收件箱）")
                    } else {
                        crate::i18n::t("已加入图库（收件箱）")
                    };
                    self.show_notice(notice.to_string());
                }
                self.refresh_stats();
            }
            Ok(AdoptImageOutcome::AlreadyInGallery { id }) => {
                self.clip_images.sources.remove(&id);
                self.set_clip_image_status(&key, ArticleImageState::InGallery { id: id.clone() });
                if let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) {
                    self.locate_saved_gallery_item(library_root, id, cx);
                } else {
                    self.request_locate_gallery_item(id, cx);
                }
            }
            Ok(AdoptImageOutcome::InTrash { id }) => {
                self.set_clip_image_status(&key, ArticleImageState::InTrash { id: id.clone() });
                self.open_adopt_restore_dialog(article_id, key, id, cx);
            }
            Ok(AdoptImageOutcome::LinkUnsupported { reason }) => {
                if copy {
                    self.notify_important(
                        "adopt-image",
                        crate::i18n::t("保存副本失败"),
                        reason,
                        true,
                        None,
                    );
                } else {
                    self.open_adopt_save_copy_dialog(article_id, key, reason, cx);
                }
            }
            Err(error) => {
                let title = if copy {
                    crate::i18n::t("保存副本失败")
                } else {
                    crate::i18n::t("加入图库失败")
                };
                self.notify_important(
                    "adopt-image",
                    title,
                    crate::error_copy::humanize(&error),
                    true,
                    None,
                );
            }
        }
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 应用「恢复回收站图片」回包；成功后只定位既有条目。
    pub(crate) fn apply_article_image_restored(
        &mut self,
        library_gen: u64,
        request_id: u64,
        article_id: ItemId,
        dest: String,
        item_id: ItemId,
        result: std::result::Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.image_adopt_flow.library_generation || !self.clip_shows_item(&article_id)
        {
            return;
        }
        let key = canonical_dest_key(&dest);
        let current = self.clip_reader.as_ref().is_some_and(|clip| {
            clip.image_adopt.pending.get(&key) == Some(&request_id)
        });
        if !current {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.pending.remove(&key);
        }
        match result {
            Ok(()) => {
                self.clip_images.sources.remove(&item_id);
                self.set_clip_image_status(
                    &key,
                    ArticleImageState::InGallery {
                        id: item_id.clone(),
                    },
                );
                self.refresh_stats();
                self.show_notice(crate::i18n::t("已恢复图库图片并定位").to_string());
                if let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) {
                    self.locate_saved_gallery_item(library_root, item_id, cx);
                } else {
                    self.request_locate_gallery_item(item_id, cx);
                }
            }
            Err(error) => self.handle_article_image_restore_failed(article_id, key, item_id, error, cx),
        }
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 从提醒卡定位已保存/导入的图片：严格绑定原资料库与原图 ID，切库后拒绝跳转。
    pub(crate) fn locate_saved_gallery_item(
        &mut self,
        library_root: std::path::PathBuf,
        item_id: ItemId,
        cx: &mut Context<Self>,
    ) {
        if !saved_item_matches_library(self.lib.as_ref().map(|lib| lib.root.as_path()), &library_root) {
            self.show_notice(crate::i18n::t("这张图片保存在另一个资料库，请先切回原库。").into());
            cx.notify();
            return;
        }
        if self.modal.overlay.is_some() {
            self.dismiss_preview_immediately(cx);
        }
        self.request_locate_gallery_item(item_id, cx);
    }

    /// 请求切到图库并定位指定条目（从下一帧统一发起，绑定当前库根路径）。
    pub(crate) fn request_locate_gallery_item(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        if self.modal.overlay.is_some() {
            self.dismiss_preview_immediately(cx);
        }
        self.image_adopt_flow.pending_gallery_locate = Some((library_root, id, false));
        cx.notify();
    }

    /// 每帧后台消息消费后推进待定位请求：第一次真正切空间 / 发查询，之后等列表回包。
    pub(crate) fn flush_pending_gallery_locate(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((library_root, id, started)) = self.image_adopt_flow.pending_gallery_locate.clone()
        else {
            return;
        };
        if !saved_item_matches_library(self.lib.as_ref().map(|lib| lib.root.as_path()), &library_root) {
            self.image_adopt_flow.pending_gallery_locate = None;
            return;
        }
        if started {
            return;
        }
        if self.modal.overlay.is_some() {
            self.dismiss_preview_immediately(cx);
        }
        self.image_adopt_flow.pending_gallery_locate = Some((library_root, id, true));
        self.leave_clip_images_view();
        self.flush_editing(cx);
        self.navigation.nav = crate::NavSel::All;
        self.navigation.conds = Default::default();
        self.navigation.search_text.clear();
        self.navigation.search_open = false;
        self.navigation.search_debounce_at = None;
        self.navigation.search_dirty_at = None;
        let search = self.navigation.search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        if self.space == AppSpace::Gallery {
            self.break_view_motion();
            self.collection.reset_scroll_pending = true;
            self.request_query(true);
        } else {
            self.set_space(AppSpace::Gallery, window, cx);
        }
    }

    /// 图库列表回包后定位目标条目；找不到时给明确提示而不是静默停在旧结果。
    pub(crate) fn apply_pending_gallery_locate(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((library_root, id, true)) = self.image_adopt_flow.pending_gallery_locate.clone()
        else {
            return false;
        };
        if !saved_item_matches_library(self.lib.as_ref().map(|lib| lib.root.as_path()), &library_root) {
            self.image_adopt_flow.pending_gallery_locate = None;
            return false;
        }
        if self.space != AppSpace::Gallery {
            return false;
        }
        self.image_adopt_flow.pending_gallery_locate = None;
        if let Some(ix) = self.collection.items.iter().position(|item| item.id == id) {
            self.select_index(ix, false, cx);
            self.show_notice(crate::i18n::t("已定位到图库中的这张图片").to_string());
            true
        } else {
            self.show_notice(crate::i18n::t("图库中未找到这张图片").to_string());
            false
        }
    }

    /// GPUI 侧收到 Esc：先关闭快照页内一次性配图菜单并由脚本回报收口。
    pub(crate) fn close_snapshot_image_menu(&mut self, cx: &mut Context<Self>) {
        if self.image_adopt_flow.snapshot_menu.take().is_none() {
            return;
        }
        self.snapshot_webview.close_snapshot_menu();
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 应用快照页内配图菜单的开合状态；菜单目标必须仍属于当前展示的快照文章配图。
    pub(crate) fn apply_snapshot_menu_state(
        &mut self,
        message: crate::snapshot_webview::SnapshotMenuStateMessage,
        cx: &mut Context<Self>,
    ) {
        if message.open {
            let in_snapshot = self.clip_reader.as_ref().is_some_and(|clip| {
                clip.view_mode == crate::ui::reader_pane::ReaderViewMode::Snapshot
                    && clip.snapshot.is_some()
            });
            let Some((article_id, dest)) =
                self.current_article_image_dest(&message.item_id, &message.dest)
            else {
                cx.notify();
                return;
            };
            if !in_snapshot {
                cx.notify();
                return;
            }
            self.image_adopt_flow.snapshot_menu = Some((article_id, dest));
        } else if self
            .image_adopt_flow
            .snapshot_menu
            .as_ref()
            .is_some_and(|(item_id, dest)| {
                item_id == &message.item_id && dest == &message.dest
            })
        {
            self.image_adopt_flow.snapshot_menu = None;
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 快照页内一次性配图菜单点击「加入图库」：仅接受当前显示文章的本地已存配图目标。
    pub(crate) fn handle_snapshot_adopt_message(
        &mut self,
        message: crate::snapshot_webview::SnapshotAdoptMessage,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = self.clip_reader.as_ref() else {
            return;
        };
        if clip.view_mode != crate::ui::reader_pane::ReaderViewMode::Snapshot {
            return;
        }
        let Some(item) = clip.item.as_ref() else {
            return;
        };
        if item.kind != ItemKind::Article || item.id != message.item_id {
            return;
        }
        let Some((article_id, dest)) =
            self.current_article_image_dest(&message.item_id, &message.dest)
        else {
            return;
        };
        self.image_adopt_flow.snapshot_menu = None;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        self.request_adopt_article_image(article_id, dest, cx);
    }
}

#[cfg(test)]
#[path = "../tests/unit/image_adopt_tests.rs"]
mod tests;
