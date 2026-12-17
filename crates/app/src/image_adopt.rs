//! 正文配图加入图库：纯净阅读与网页快照共用的状态、弹窗与定位流程。
//!
//! 界面只负责收集当前文章的候选本地配图路径，真实校验、硬链接、去重与回滚
//! 全部落在 `fullfold-core`。任何迟到的后台回包都按「库代次 + 当前展示文章 +
//! 请求序号」三重校验后丢弃；切库 / 切文绝不把旧结果落到新页面。

use std::collections::HashMap;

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
    pub statuses: HashMap<String, ArticleImageState>,
    /// 当前状态批次的序号：旧批次回包按序号丢弃。
    pub status_round: u64,
    /// 在飞请求：归一化目标键 → 请求序号。
    pub pending: HashMap<String, u64>,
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
    /// 待定位的图库条目 `(item_id, 是否已发起查询)`。
    pub pending_gallery_locate: Option<(ItemId, bool)>,
}

/// 阅读区右上角轻量胶囊是否显示：只在状态已加载且图片足够大时出现。
pub(crate) fn adopt_button_visible(
    width: f32,
    height: f32,
    status: Option<&ArticleImageState>,
) -> bool {
    status.is_some() && width >= 96.0 && height >= 40.0
}

/// 胶囊文案：已入库显示「✓ 已加入图库」，其余显示「＋ 加入图库」。
pub(crate) fn adopt_button_label(state: &ArticleImageState) -> &'static str {
    if matches!(state, ArticleImageState::InGallery { .. }) {
        crate::i18n::t("✓ 已加入图库")
    } else {
        crate::i18n::t("＋ 加入图库")
    }
}

/// 纯净阅读正文图片右上角的轻量「加入图库 / 已加入图库」按钮。
/// 绝对定位在图片框内右上角，不吞图片本体的点击（不弹灯箱/不触发链接）。
pub(crate) fn adopt_image_button(
    p: &Palette,
    weak: WeakEntity<AppView>,
    article_id: ItemId,
    dest: String,
    state: &ArticleImageState,
    busy: bool,
    id: ElementId,
) -> AnyElement {
    let added = matches!(state, ArticleImageState::InGallery { .. });
    let label = adopt_button_label(state);
    let fg = if added { p.text_secondary } else { p.text };
    let bg = alpha_mul(p.raised, if added { 0.84 } else { 0.94 });
    let weak_click = weak.clone();
    div()
        .id(id)
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .h(px(26.))
        .px(px(9.))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .bg(bg)
        .border_1()
        .border_color(alpha_mul(p.text, if p.is_dark { 0.14 } else { 0.08 }))
        .shadow(crate::ui::widgets::pill_shadow(p.is_dark))
        .flex()
        .items_center()
        .gap(px(3.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.))
        .text_color(fg)
        .cursor_pointer()
        .when(busy, |d| d.opacity(0.62))
        .hover(|s| s.bg(p.raised))
        // 拦下正文拖选与图片点击（图片的 mouse_down 是拖选/灯箱入口）。
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = weak_click.update(cx, |app: &mut AppView, cx| {
                app.request_adopt_article_image(article_id.clone(), dest.clone(), cx);
            });
        })
        .child(label)
        .into_any_element()
}

impl AppView {
    fn next_adopt_seq(&mut self) -> u64 {
        self.image_adopt_flow.request_seq = self.image_adopt_flow.request_seq.wrapping_add(1);
        self.image_adopt_flow.request_seq.max(1)
    }

    fn clip_shows_item(&self, article_id: &ItemId) -> bool {
        self.clip_reader.as_ref().is_some_and(|clip| {
            &clip.id == article_id
                && clip
                    .item
                    .as_ref()
                    .is_some_and(|item| &item.id == article_id && item.kind == ItemKind::Article)
        })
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
        if self.fake_backend || cfg!(target_family = "wasm") || dests.is_empty() {
            return;
        }
        if !self.clip_shows_item(&article_id) {
            return;
        }
        let round = self.next_adopt_seq();
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.statuses.clear();
            clip.image_adopt.pending.clear();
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
        match state {
            Some(ArticleImageState::InGallery { id }) => {
                self.request_locate_gallery_item(id, cx);
                return;
            }
            Some(ArticleImageState::InTrash { id }) => {
                self.open_adopt_restore_dialog(article_id, key, id, cx);
                return;
            }
            _ => {}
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
        cx.notify();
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
            kind,
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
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
            return;
        };
        let mut map = HashMap::new();
        for status in statuses {
            map.insert(canonical_dest_key(&status.dest), status.state);
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.statuses = map;
        }
        cx.notify();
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
                self.set_clip_image_status(&key, ArticleImageState::InGallery { id });
                let notice = if copy {
                    crate::i18n::t("已保存独立副本到图库（收件箱）")
                } else {
                    crate::i18n::t("已加入图库（收件箱）")
                };
                self.show_notice(notice.to_string());
                self.refresh_stats();
            }
            Ok(AdoptImageOutcome::AlreadyInGallery { id }) => {
                self.set_clip_image_status(&key, ArticleImageState::InGallery { id: id.clone() });
                self.request_locate_gallery_item(id, cx);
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
                self.set_clip_image_status(
                    &key,
                    ArticleImageState::InGallery {
                        id: item_id.clone(),
                    },
                );
                self.refresh_stats();
                self.show_notice(crate::i18n::t("已恢复图库图片并定位").to_string());
                self.request_locate_gallery_item(item_id, cx);
            }
            Err(error) => {
                self.notify_important(
                    "adopt-image",
                    crate::i18n::t("恢复图库图片失败"),
                    crate::error_copy::humanize(&error),
                    true,
                    None,
                );
            }
        }
        cx.notify();
    }

    /// 请求切到图库并定位指定条目（从下一帧统一发起，避免点击回调里重入渲染）。
    pub(crate) fn request_locate_gallery_item(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.image_adopt_flow.pending_gallery_locate = Some((id, false));
        cx.notify();
    }

    /// 每帧后台消息消费后推进待定位请求：第一次真正切空间 / 发查询，之后等列表回包。
    pub(crate) fn flush_pending_gallery_locate(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, started)) = self.image_adopt_flow.pending_gallery_locate.clone() else {
            return;
        };
        if started {
            return;
        }
        self.image_adopt_flow.pending_gallery_locate = Some((id, true));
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
        let Some((id, true)) = self.image_adopt_flow.pending_gallery_locate.clone() else {
            return false;
        };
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

    /// 快照页点击「加入图库」IPC：仅接受当前显示文章的本地已存配图目标。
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
        let Some(markdown) = clip.markdown.as_deref() else {
            return;
        };
        let dests = article_image_dests(item, Some(markdown));
        let wanted = canonical_dest_key(&message.dest);
        let Some(dest) = dests
            .into_iter()
            .find(|raw| canonical_dest_key(raw) == wanted)
        else {
            return;
        };
        let article_id = item.id.clone();
        self.request_adopt_article_image(article_id, dest, cx);
    }
}

#[cfg(test)]
#[path = "../tests/unit/image_adopt_tests.rs"]
mod tests;
