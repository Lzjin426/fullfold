//! 剪藏配图目录、批量挑选入库与图库出处解析的应用层流程。

use std::collections::HashSet;

use crate::*;
use crate::state::clip_images::{
    CLIP_IMAGE_BACKFILL_LIMIT, CLIP_IMAGE_PAGE_LIMIT, CLIP_IMAGE_RETRY_LIMIT,
};

impl AppView {
    pub(crate) fn clip_library_gen(&self) -> u64 {
        self.image_adopt_flow.library_generation
    }

    /// 离开剪藏配图视图（切到其它侧栏导航或空间时调用）。
    pub(crate) fn leave_clip_images_view(&mut self) {
        if self.clip_images.active {
            self.clip_images.active = false;
            self.clip_images.selected.clear();
            self.clip_images.anchor = None;
        }
        self.clip_images.pending_reader_id = None;
    }

    /// 请求后台按页读取剪藏正文配图目录；切库代次与批次号随结果校验。
    /// `reset_unreadable_cursor` 仅显式刷新/打开第一页为 true，自动增量刷新传 false 保留轮转游标。
    pub(crate) fn request_clip_images(
        &mut self,
        force: bool,
        reset_unreadable_cursor: bool,
        cx: &mut Context<Self>,
    ) {
        if !force && (self.clip_images.loading || self.clip_images.loaded) {
            return;
        }
        if self.lib.is_none() {
            return;
        }
        let library_gen = self.clip_library_gen();
        let cleared = self.clip_images.selected.len();
        self.clip_images.begin_reload(library_gen);
        if cleared > 0 {
            self.show_notice(crate::i18n::tf(
                "已刷新剪藏配图并清除 {count} 张选择",
                &[("count", format!("{cleared}"))],
            ));
        }
        self.send_clip_images_page(0, reset_unreadable_cursor, cx);
        cx.notify();
    }

    /// 筛选/搜索变化后清除已不可见的选中项，返回清除数（由调用方明确提示）。
    pub(crate) fn prune_hidden_clip_selection(&mut self) -> usize {
        let visible = self.clip_images.visible_entries();
        self.clip_images.retain_selection_visible(&visible)
    }

    /// 有界主动重试读取失败的剪藏文章（只读 unreadable 缓存，不全库重读）。
    pub(crate) fn retry_unreadable_clip_images(&mut self, cx: &mut Context<Self>) {
        if self.clip_images.retry_inflight
            || self.clip_images.loading
            || self.clip_images.page_inflight
            || self.clip_images.backfill_inflight
            || self.clip_images.unreadable_articles == 0
            || self.lib.is_none()
        {
            return;
        }
        self.clip_images.retry_inflight = true;
        self.bg.send(Job::ClipImagesRetryUnreadable {
            library_gen: self.clip_library_gen(),
            request_id: self.clip_images.request_id,
            limit: CLIP_IMAGE_RETRY_LIMIT,
        });
        cx.notify();
    }

    pub(crate) fn apply_clip_images_retry_unreadable(
        &mut self,
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<ClipImageBackfill, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.clip_library_gen()
            || library_gen != self.clip_images.load_gen
            || request_id != self.clip_images.request_id
        {
            return;
        }
        self.clip_images.retry_inflight = false;
        match result {
            Ok(step) => {
                self.clip_images.pending_articles = step.pending_articles;
                self.clip_images.unreadable_articles = step.unreadable_articles;
                self.clip_images.catalog.unreadable_articles = step.unreadable_articles;
                if step.added_entries > 0 {
                    let cleared = self.clip_images.selected.len();
                    self.request_clip_images(true, false, cx);
                    let notice = if cleared > 0 {
                        crate::i18n::tf(
                            "已重试读取剪藏并清除 {cleared} 张选择",
                            &[("cleared", format!("{cleared}"))],
                        )
                    } else {
                        crate::i18n::tf(
                            "已重试读取 {processed} 篇剪藏，新增 {added} 张配图",
                            &[
                                ("processed", format!("{}", step.processed_articles)),
                                ("added", format!("{}", step.added_entries)),
                            ],
                        )
                    };
                    self.show_notice(notice);
                } else if step.processed_articles > 0 {
                    if step.unreadable_articles > 0 {
                        self.show_notice(crate::i18n::tf(
                            "仍有 {count} 篇剪藏读取失败",
                            &[("count", format!("{}", step.unreadable_articles))],
                        ));
                    } else {
                        self.show_notice(crate::i18n::tf(
                            "已重试读取 {processed} 篇剪藏",
                            &[("processed", format!("{}", step.processed_articles))],
                        ));
                    }
                } else {
                    self.show_notice(
                        crate::i18n::t("没有待重试的读取失败剪藏").to_string(),
                    );
                }
            }
            Err(error) => {
                self.notify_important(
                    "clip-retry",
                    crate::i18n::t("重试读取剪藏配图失败"),
                    crate::error_copy::humanize(&error),
                    true,
                    None,
                );
            }
        }
        cx.notify();
    }

    fn send_clip_images_page(
        &mut self,
        offset: usize,
        reset_unreadable_cursor: bool,
        cx: &mut Context<Self>,
    ) {
        let library_gen = self.clip_library_gen();
        if library_gen != self.clip_images.load_gen {
            return;
        }
        self.clip_images.page_inflight = true;
        self.clip_images.loading = true;
        self.bg.send(Job::ClipImagesPage {
            library_gen,
            request_id: self.clip_images.request_id,
            offset,
            limit: CLIP_IMAGE_PAGE_LIMIT,
            reset_unreadable_cursor,
        });
        cx.notify();
    }

    /// 页读完后若有未进入派生索引的旧文章，按有界批次后台补齐。
    fn maybe_start_clip_backfill(&mut self, cx: &mut Context<Self>) {
        if !self.clip_images.active
            || self.clip_images.backfill_inflight
            || self.clip_images.page_inflight
            || self.clip_images.next_offset.is_some()
            || self.clip_images.pending_articles == 0
        {
            return;
        }
        self.clip_images.backfill_inflight = true;
        self.bg.send(Job::ClipImagesBackfill {
            library_gen: self.clip_library_gen(),
            request_id: self.clip_images.request_id,
            limit: CLIP_IMAGE_BACKFILL_LIMIT,
        });
        cx.notify();
    }

    /// 剪藏配图缩略图（缓存键按绝对路径 + 尺寸，不写入主图库）。
    pub(crate) fn clip_thumb_for(&mut self, path: &std::path::Path, px: u32) -> Option<PathBuf> {
        let key = (path.to_path_buf(), px);
        if let Some(hit) = self.clip_images.thumbs.get(&key) {
            return Some(hit.clone());
        }
        if self.clip_images.thumb_failed.contains(&key) || self.clip_images.thumb_pending.contains(&key)
        {
            return None;
        }
        self.clip_images.thumb_pending.insert(key);
        self.bg.send(Job::ClipImageThumb {
            source: path.to_path_buf(),
            px,
            generation: self.clip_library_gen(),
            request_id: self.clip_images.thumb_round,
        });
        None
    }

    pub(crate) fn apply_clip_images_page(
        &mut self,
        library_gen: u64,
        request_id: u64,
        offset: usize,
        result: std::result::Result<ClipImagePage, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.clip_library_gen()
            || library_gen != self.clip_images.load_gen
            || request_id != self.clip_images.request_id
        {
            return;
        }
        self.clip_images.page_inflight = false;
        match result {
            Ok(page) => {
                let next_offset = page.next_offset;
                self.clip_images.error = None;
                self.clip_images.merge_page(offset, page);
                if let Some(next) = next_offset {
                    if self.clip_images.active {
                        self.send_clip_images_page(next, false, cx);
                    } else {
                        self.clip_images.loading = false;
                    }
                } else if self.clip_images.active {
                    self.maybe_start_clip_backfill(cx);
                }
            }
            Err(error) => {
                self.clip_images.loading = false;
                self.clip_images.loaded = false;
                self.clip_images.error = Some(crate::error_copy::humanize(&error));
            }
        }
        cx.notify();
    }

    pub(crate) fn apply_clip_images_backfill(
        &mut self,
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<ClipImageBackfill, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.clip_library_gen()
            || library_gen != self.clip_images.load_gen
            || request_id != self.clip_images.request_id
        {
            return;
        }
        self.clip_images.backfill_inflight = false;
        match result {
            Ok(step) => {
                self.clip_images.pending_articles = step.pending_articles;
                self.clip_images.unreadable_articles = step.unreadable_articles;
                self.clip_images.catalog.unreadable_articles = step.unreadable_articles;
                if step.pending_articles > 0 && step.processed_articles > 0 {
                    if self.clip_images.active {
                        self.maybe_start_clip_backfill(cx);
                    }
                } else if step.pending_articles == 0 && step.processed_articles > 0 {
                    // 增量补齐改写了派生索引：从第一页重新取一轮（仍按页有界读取）。
                    if self.clip_images.active {
                        self.request_clip_images(true, false, cx);
                    }
                }
            }
            Err(error) => {
                self.clip_images.loading = false;
                self.clip_images.error = Some(crate::error_copy::humanize(&error));
            }
        }
        cx.notify();
    }

    pub(crate) fn apply_clip_image_thumb(
        &mut self,
        source: PathBuf,
        px: u32,
        generation: u64,
        request_id: u64,
        result: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.clip_library_gen() {
            return;
        }
        let key = (source, px);
        if self
            .clip_images
            .apply_thumb_result(request_id, key, result.ok())
        {
            cx.notify();
        }
    }

    /// 请求某张图库图片的出处列表；占位条目携带本次序号，迟到旧回包不得覆盖。
    pub(crate) fn request_item_sources(&mut self, item_id: &ItemId, cx: &mut Context<Self>) {
        let source_seq = self.clip_images.begin_source_request(item_id);
        if self.fake_backend || cfg!(target_family = "wasm") {
            self.clip_images
                .apply_source_result(item_id, source_seq, Ok(Vec::new()));
            cx.notify();
            return;
        }
        self.bg.send(Job::ItemSources {
            library_gen: self.clip_library_gen(),
            item_id: item_id.clone(),
            source_seq,
        });
        cx.notify();
    }

    pub(crate) fn apply_item_sources(
        &mut self,
        library_gen: u64,
        item_id: ItemId,
        source_seq: u64,
        result: std::result::Result<Vec<ResolvedItemSource>, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.clip_library_gen() {
            return;
        }
        if self
            .clip_images
            .apply_source_result(&item_id, source_seq, result)
        {
            cx.notify();
        }
    }

    /// 从图库信息栏 / 剪藏配图视图跳到原文并定位到具体一张正文配图。
    pub(crate) fn open_clip_image_at(
        &mut self,
        article_id: ItemId,
        dest: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clip_images.leave();
        self.clip_images.pending_open = Some(state::clip_images::PendingClipOpen {
            article_id: article_id.clone(),
            dest: dest.clone(),
        });
        if self.space != AppSpace::Clips {
            self.set_space(AppSpace::Clips, window, cx);
        }
        self.flush_editing(cx);
        self.dismiss_preview_immediately();
        self.navigation.context_menu = None;
        self.navigation.popup = None;
        self.navigation.nav = NavSel::All;
        self.navigation.conds.clear();
        self.navigation.search_text.clear();
        self.navigation.search_open = false;
        self.navigation.search_focused = false;
        self.navigation.search_debounce_at = None;
        self.navigation.pending_panel_open = None;
        let search = self.navigation.search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        self.break_view_motion();
        self.collection.selection = vec![article_id.clone()];
        self.clip_images.pending_reader_id = Some(article_id.clone());
        let article_id_for_focus = article_id.clone();
        self.open_clip_in_pane(article_id, cx);
        if let Some(clip) = &mut self.clip_reader {
            // 网页快照视图不画正文图片定位框：跳回原文时统一落回纯净阅读。
            if clip.view_mode == ui::reader_pane::ReaderViewMode::Snapshot {
                clip.view_mode = ui::reader_pane::ReaderViewMode::Clean;
                self.presentation.reader_seg_slide.jump(0.0);
            }
            clip.pending_image_focus = Some(dest);
            clip.focused_image_dest = None;
        }
        if self.clip_reader.as_ref().is_some_and(|c| {
            !c.loading
                && c.tv_state.is_some()
                && c.item.as_ref().is_some_and(|item| item.id == article_id_for_focus)
        }) {
            self.reveal_clip_image_focus(cx);
        }
        self.request_query(true);
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 进入阅读器「挑选配图」浮层：先收集当前文章候选图并刷新入库状态。
    pub(crate) fn open_image_pick_sheet(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = self.clip_reader.as_ref() else {
            return;
        };
        let Some(item) = clip.item.as_ref() else {
            return;
        };
        if item.kind != ItemKind::Article || item.id != clip.id {
            return;
        }
        let dests = image_adopt::article_image_dests(item, clip.markdown.as_deref());
        if dests.is_empty() {
            self.show_notice(crate::i18n::t("这篇剪藏没有可加入图库的正文配图").to_string());
            return;
        }
        let article_id = clip.id.clone();
        let title = item.title.clone();
        let needs_query = clip.image_adopt.dests != dests || clip.image_adopt.statuses.is_empty();
        if needs_query {
            self.request_article_image_statuses(article_id.clone(), dests, cx);
        }
        self.clip_images.pick = Some(state::clip_images::ImagePickSheet {
            article_id,
            article_title: title,
            selected: HashSet::new(),
        });
        cx.notify();
    }

    pub(crate) fn close_image_pick_sheet(&mut self, cx: &mut Context<Self>) {
        if self.clip_images.pick.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn toggle_pick_dest(&mut self, dest: &str, cx: &mut Context<Self>) {
        let key = image_adopt::canonical_dest_key(dest);
        if key.is_empty() {
            return;
        }
        let unusable = self.clip_reader.as_ref().is_some_and(|clip| {
            matches!(
                clip.image_adopt.statuses.get(&key),
                Some(ArticleImageState::Unusable { .. })
            )
        });
        if unusable {
            return;
        }
        let Some(pick) = &mut self.clip_images.pick else {
            return;
        };
        if !pick.selected.remove(&key) {
            pick.selected.insert(key);
        }
        cx.notify();
    }

    pub(crate) fn pick_select_all(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = self.clip_reader.as_ref() else {
            return;
        };
        let usable = state::clip_images::pick_usable_dests(&clip.image_adopt);
        let Some(pick) = &mut self.clip_images.pick else {
            return;
        };
        let all_selected = !usable.is_empty()
            && usable.iter().all(|key| pick.selected.contains(key))
            && pick
                .selected
                .iter()
                .all(|key| usable.contains(key));
        if all_selected {
            pick.selected.clear();
        } else {
            pick.selected = usable.into_iter().collect();
        }
        cx.notify();
    }

    /// 确认挑选：单张复用既有单张采纳流程；全部已在图库时直接定位已有图片；
    /// 其余多张批量采纳（不可用项不提交，已选数等于实际提交数）。
    pub(crate) fn confirm_image_pick_sheet(&mut self, cx: &mut Context<Self>) {
        let Some(pick) = self.clip_images.pick.take() else {
            return;
        };
        let article_id = pick.article_id.clone();
        let Some(clip) = self.clip_reader.as_ref() else {
            cx.notify();
            return;
        };
        let showing = clip.id == article_id
            && clip
                .item
                .as_ref()
                .is_some_and(|item| item.id == article_id && item.kind == ItemKind::Article);
        if !showing {
            cx.notify();
            return;
        }
        let usable = state::clip_images::pick_usable_dests(&clip.image_adopt);
        let mut targets: Vec<String> = usable
            .iter()
            .filter(|key| pick.selected.contains(*key))
            .cloned()
            .collect();
        targets.sort();
        if targets.is_empty() {
            cx.notify();
            return;
        }
        let summary = state::clip_images::pick_summary(
            &clip.image_adopt.dests,
            &clip.image_adopt.statuses,
            &pick.selected,
        );
        if summary.all_existing() {
            let existing_id = targets.iter().find_map(|key| match clip.image_adopt.statuses.get(key) {
                Some(ArticleImageState::InGallery { id }) => Some(id.clone()),
                _ => None,
            });
            if let Some(id) = existing_id {
                self.request_locate_gallery_item(id, cx);
            }
            cx.notify();
            return;
        }
        if targets.len() == 1 {
            self.request_adopt_article_image(article_id, targets.remove(0), cx);
            return;
        }
        self.send_adopt_clip_images(
            targets
                .into_iter()
                .map(|dest| (article_id.clone(), dest))
                .collect(),
            state::clip_images::ClipAdoptContext::Picker { article_id },
            cx,
        );
    }

    /// 剪藏配图视图：把勾选的条目按实际选中集合批量加入图库。
    ///
    /// 选中项必须都来自已加载目录、可用且可见；不再静默跳过已在图库的条目，
    /// 而是交给核心如实返回重复结果；异常缺失/不可用项会明确排除并提示重选。
    pub(crate) fn adopt_selected_clip_images(&mut self, cx: &mut Context<Self>) {
        if self.clip_images.batch_inflight.is_some() {
            return;
        }
        let entries = self.clip_images.visible_entries();
        let mut kept = Vec::with_capacity(self.clip_images.selected.len());
        let mut targets: Vec<(ItemId, String)> = Vec::with_capacity(self.clip_images.selected.len());
        let mut invalid = 0usize;
        for key in &self.clip_images.selected {
            match entries.iter().find(|entry| {
                entry.article_id == key.article_id && entry.dest == key.dest
            }) {
                Some(entry) if entry.unavailable.is_none() => {
                    kept.push(key.clone());
                    targets.push((entry.article_id.clone(), entry.dest.clone()));
                }
                _ => invalid += 1,
            }
        }
        if invalid > 0 {
            // 明确列出并移除失效选择，避免“已选 N 张”与实际提交数悄悄不一致。
            self.clip_images.selected = kept;
            self.clip_images.anchor = None;
            self.show_notice(crate::i18n::tf(
                "已排除 {count} 张未加载或不可用的配图，请重新确认选择",
                &[("count", format!("{invalid}"))],
            ));
            cx.notify();
            return;
        }
        if targets.is_empty() {
            self.show_notice(crate::i18n::t("请选择要加入图库的配图").to_string());
            cx.notify();
            return;
        }
        self.send_adopt_clip_images(
            targets,
            state::clip_images::ClipAdoptContext::Catalog,
            cx,
        );
    }

    fn send_adopt_clip_images(
        &mut self,
        targets: Vec<(ItemId, String)>,
        context: state::clip_images::ClipAdoptContext,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            return;
        }
        self.clip_images.batch_seq = self.clip_images.batch_seq.wrapping_add(1);
        let batch_id = self.clip_images.batch_seq.max(1);
        self.clip_images.batch_submitted = targets.len();
        self.clip_images.batch_inflight = Some((batch_id, context));
        self.bg.send(Job::AdoptClipImages {
            library_gen: self.clip_library_gen(),
            batch_id,
            targets,
        });
        cx.notify();
    }

    pub(crate) fn apply_clip_images_adopted(
        &mut self,
        library_gen: u64,
        batch_id: u64,
        result: std::result::Result<AdoptBatchResult, String>,
        cx: &mut Context<Self>,
    ) {
        if library_gen != self.clip_library_gen() {
            return;
        }
        let Some((expected, context)) = self.clip_images.batch_inflight.clone() else {
            return;
        };
        if expected != batch_id {
            return;
        }
        self.clip_images.batch_inflight = None;
        let submitted = self.clip_images.batch_submitted;
        self.clip_images.batch_submitted = 0;
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                self.notify_important(
                    "adopt-image",
                    crate::i18n::t("加入图库失败"),
                    crate::error_copy::humanize(&error),
                    true,
                    None,
                );
                cx.notify();
                return;
            }
        };
        let counts = if submitted == 0 {
            self.clip_images
                .apply_batch_result_submitted(result.items.len(), &result)
        } else {
            self.clip_images
                .apply_batch_result_submitted(submitted, &result)
        };
        let added = counts.added;
        self.clip_images.last_batch = Some(result.clone());
        if let state::clip_images::ClipAdoptContext::Picker { article_id } = context {
            if let Some(clip) = &mut self.clip_reader
                && clip.id == article_id
            {
                for item in &result.items {
                    let key = image_adopt::canonical_dest_key(&item.dest);
                    match &item.outcome {
                        Ok(AdoptImageOutcome::Added { id })
                        | Ok(AdoptImageOutcome::AlreadyInGallery { id }) => {
                            clip.image_adopt
                                .statuses
                                .insert(key, ArticleImageState::InGallery { id: id.clone() });
                        }
                        Ok(AdoptImageOutcome::InTrash { id }) => {
                            clip.image_adopt
                                .statuses
                                .insert(key, ArticleImageState::InTrash { id: id.clone() });
                        }
                        _ => {}
                    }
                }
            }
            for item in &result.items {
                if let Err(error) = &item.outcome {
                    self.notify_important(
                        "adopt-image",
                        crate::i18n::t("加入图库失败"),
                        crate::error_copy::humanize(error),
                        true,
                        None,
                    );
                }
            }
        }
        if added > 0 {
            self.refresh_stats();
            if self.navigation.conds.rating.is_some() && !self.clip_images.active {
                self.defer_query_after_exit();
            }
        }
        if let Some(current_id) = self.collection.selection.first().cloned() {
            let affected = result
                .items
                .iter()
                .filter_map(|item| match &item.outcome {
                    Ok(
                        AdoptImageOutcome::Added { id }
                        | AdoptImageOutcome::AlreadyInGallery { id },
                    ) => Some(id),
                    _ => None,
                })
                .any(|id| id == &current_id);
            if affected {
                self.request_item_sources(&current_id, cx);
            }
        }
        let summary = state::clip_images::batch_summary_copy(&counts);
        self.show_notice(summary);
        cx.notify();
    }

    /// 目录视图活跃时刷新分页（捕获、补丁、扫描等变更后调用）。
    pub(crate) fn refresh_clip_images_if_active(&mut self, cx: &mut Context<Self>) {
        if self.clip_images.active {
            self.request_clip_images(true, false, cx);
        }
    }

    /// 影响文章配图的批量操作完成后刷新活跃目录。
    pub(crate) fn refresh_clip_images_after_op(&mut self, what: &str, cx: &mut Context<Self>) {
        if self.clip_images.active
            && matches!(what, "trash" | "restore" | "purge" | "empty_trash" | "patch_many")
        {
            self.request_clip_images(true, false, cx);
        }
    }
}

impl AppView {
    /// 处理剪藏配图目录 / 缩略图 / 出处 / 批量采纳的后台回包。
    pub(crate) fn handle_clip_images_message(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::ClipImagesPage {
                library_gen,
                request_id,
                offset,
                result,
            } => self.apply_clip_images_page(library_gen, request_id, offset, result, cx),
            Msg::ClipImagesBackfill {
                library_gen,
                request_id,
                result,
            } => self.apply_clip_images_backfill(library_gen, request_id, result, cx),
            Msg::ClipImagesRetryUnreadable {
                library_gen,
                request_id,
                result,
            } => self.apply_clip_images_retry_unreadable(library_gen, request_id, result, cx),
            Msg::ClipImageThumb {
                source,
                px,
                generation,
                request_id,
                result,
            } => self.apply_clip_image_thumb(source, px, generation, request_id, result, cx),
            Msg::ItemSources {
                library_gen,
                item_id,
                source_seq,
                result,
            } => self.apply_item_sources(library_gen, item_id, source_seq, result, cx),
            Msg::ClipImagesAdopted {
                library_gen,
                batch_id,
                result,
            } => self.apply_clip_images_adopted(library_gen, batch_id, result, cx),
            _ => unreachable!("message dispatched to wrong handler"),
        }
    }
}
