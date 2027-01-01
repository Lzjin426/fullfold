//! Main-window coordination.

use crate::*;

impl AppView {
    pub(crate) fn prepare_window_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.request_exit_outcome(
            crate::app::exit_guard::ExitIntent::CloseWindow,
            crate::app::exit_guard::ExitTrigger::User,
            window,
            cx,
        ) {
            crate::app::exit_guard::ExitOutcome::AllowedNow => {
                self.finalize_window_close(window, cx);
                true
            }
            crate::app::exit_guard::ExitOutcome::Waiting
            | crate::app::exit_guard::ExitOutcome::BlockedUnsavedDrafts
            | crate::app::exit_guard::ExitOutcome::ConfirmDiscardAnnotationDrafts
            | crate::app::exit_guard::ExitOutcome::BlockedLibrarySwitch => false,
        }
    }

    /// 真正允许关闭主窗时统一落盘窗口位置并清理附属对照窗（原生关窗与异步等待完成共用）。
    pub(crate) fn finalize_window_close(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.window_controls.bounds_pending = None;
        self.cancel_apple_auto_requests();
        self.cloud_sync_shutdown();
        if let Some(saved) = saved_window_bounds(window, cx) {
            self.persist_window_bounds(saved);
        }
        self.close_all_compare_windows(cx);
        self.close_all_reader_popouts(cx);
        #[cfg(not(target_family = "wasm"))]
        crash_report::end_session(&logging::log_dir());
    }

    pub(crate) fn request_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reader_popout.is_some() {
            // 独立阅读窗关闭：不走主窗退出保护/主窗尺寸落盘，只清理本窗与登记。
            self.close_reader_popout(window, cx);
            return;
        }
        if self.prepare_window_close(window, cx) {
            window.remove_window();
        }
    }

    /// 收起侧栏底部更新卡片（本次会话内不再出现，版本已提前记入已读）。
    pub fn dismiss_whats_new(&mut self, cx: &mut Context<Self>) {
        self.updates.whats_new_open = false;
        self.updates.whats_new_measured = false;
        cx.notify();
    }

    /// 切换界面语言：解析并立即生效、持久化到设置，同步更新常驻输入框占位文案。
    pub fn set_language_pref(&mut self, pref: &str, window: &mut Window, cx: &mut Context<Self>) {
        let normalized = fullfold_core::config::language::normalize_pref(pref);
        self.settings.language = normalized.clone();
        crate::i18n::apply_pref(&normalized);
        crate::platform::app_menu::refresh(cx);
        self.navigation.search.update(cx, |state, cx| {
            state.set_placeholder(
                crate::i18n::t(crate::i18n::t("搜索标题、备注、标签、文件名…")),
                window,
                cx,
            );
        });
        self.window_controls
            .shortcut_search
            .update(cx, |state, cx| {
                state.set_placeholder(
                    crate::i18n::t(crate::i18n::t("搜索操作或按键…")),
                    window,
                    cx,
                );
            });
        if let Some(panel) = &self.navigation.search_panel {
            panel.input.update(cx, |state, cx| {
                state.set_placeholder(crate::i18n::t(crate::i18n::t("搜索...")), window, cx);
            });
        }
        self.save_preferences();
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub fn save_preferences(&mut self) {
        if self.is_fake {
            return;
        }
        if self.reader_popout.is_some() {
            // 独立窗不整份覆盖：只把相对打开快照改过的字段三方合并进磁盘最新设置。
            self.sync_popout_settings();
            return;
        }
        self.settings.theme = self.theme_pref.as_str().to_string();
        self.settings.space = self.space.as_str().to_string();
        self.settings.view_mode = self.navigation.view_mode.as_str().to_string();
        self.settings.tile_scale = self.navigation.tile_scale.round().clamp(140.0, 360.0) as u32;
        self.settings.sidebar_width = self
            .chrome
            .sidebar_w
            .round()
            .clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W) as u32;
        self.settings.clip_feed_width = self
            .chrome
            .clip_feed_w
            .round()
            .clamp(CLIP_FEED_MIN_W, CLIP_FEED_MAX_W) as u32;
        self.settings.inspector_width = self.chrome.inspector_state.width();
        self.settings.gallery_inspector_open = self.chrome.inspector_state.gallery_open();
        self.settings.clips_inspector_open = self.chrome.inspector_state.clips_open();
        self.settings.set_sort(self.navigation.sort);
        self.settings.sidebar_collapsed = self.chrome.sidebar_collapsed;
        settings::save(&self.settings);
    }

    /// 立即把窗口矩形写进设置并落盘（防抖到期或关闭窗口时用）。
    pub(crate) fn persist_window_bounds(&mut self, bounds: window_state::SavedBounds) {
        if self.is_fake || !bounds.is_valid() {
            return;
        }
        self.window_controls.bounds_saved = Some(bounds);
        settings::set_window_bounds(&mut self.settings, bounds);
        settings::save(&self.settings);
    }

    /// 窗口移动/缩放（`cx.observe_window_bounds`）：只记最新矩形，
    /// 由一次性 2s 防抖任务统一落盘；不做帧轮询，空闲不产生任何写盘与帧。
    pub(crate) fn note_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.is_fake {
            return;
        }
        let Some(saved) = saved_window_bounds(window, cx) else {
            return;
        };
        if self.window_controls.bounds_saved == Some(saved)
            && self.window_controls.bounds_pending.is_none()
        {
            return;
        }
        self.window_controls.bounds_pending = Some(saved);
        self.ensure_bounds_debounce(cx);
    }

    /// 起一个 2s 后落盘的防抖任务；已在跑就不再重复起（拖拽时事件再多也只有一个）。
    pub(crate) fn ensure_bounds_debounce(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.bounds_debounce_active
            || self.window_controls.bounds_pending.is_none()
        {
            return;
        }
        self.window_controls.bounds_debounce_active = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, _cx| {
                this.window_controls.bounds_debounce_active = false;
                this.flush_pending_window_bounds();
            });
        })
        .detach();
    }

    /// 把防抖期间攒下的最终矩形落盘；与上次一致时什么都不写。
    pub(crate) fn flush_pending_window_bounds(&mut self) {
        let Some(saved) = self.window_controls.bounds_pending.take() else {
            return;
        };
        if self.window_controls.bounds_saved == Some(saved) {
            return;
        }
        self.persist_window_bounds(saved);
    }

    /// 侧栏收起/展开（工具栏胶囊、侧栏按钮、Cmd+\ 共用），并持久化偏好。
    pub(crate) fn set_sidebar_collapsed(&mut self, collapsed: bool) {
        self.chrome.sidebar_collapsed = collapsed;
        self.chrome.sidebar_spring.set(if collapsed {
            0.0
        } else {
            self.chrome.sidebar_w
        });
        self.save_preferences();
    }

    /// 当前阅读页头像路径（主头像 + 引用头像），仅限头像文件且有界。
    pub(crate) fn collect_reader_avatar_paths(&self) -> Vec<PathBuf> {
        let clip = self.clip_reader.as_ref();
        crate::ui::reader_pane::social::avatar_cache_paths(
            clip.and_then(|clip| clip.item.as_ref()),
            clip.and_then(|clip| clip.dir.as_deref()),
            clip.and_then(|clip| clip.markdown.as_deref()),
        )
    }

    /// 立即释放当前阅读页头像在阅读器缓存中的条目（重抓覆盖同路径后调用），
    /// 不触碰正文其它图片或全局缓存；返回实际命中的释放数。
    pub(crate) fn release_reader_avatar_cache(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let paths = self.collect_reader_avatar_paths();
        if paths.is_empty() {
            return 0;
        }
        let cache = self.library.reader_image_cache.clone();
        let mut released = 0;
        cache.update(cx, |cache, cx| {
            for path in paths {
                if cache.release(&Resource::Path(path.into()), window, cx) {
                    released += 1;
                }
            }
        });
        released
    }

    /// 强制重抓覆盖成功后刷新当前窗口：头像同路径内容已变，先定向失效再重拉正文。
    pub(crate) fn refresh_recaptured_reader(
        &mut self,
        item_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.clip_reader.as_ref().map(|clip| clip.id.as_str()) != Some(item_id) {
            return false;
        }
        self.release_reader_avatar_cache(window, cx);
        self.bg.send(Job::ArticleFull(item_id.to_string()));
        true
    }

    /// 收集当前阅读页的正文首帧与大图路径（不改队列）。
    pub(crate) fn collect_reader_image_release_paths(&mut self) -> Vec<PathBuf> {
        self.collect_reader_image_release_paths_with_avatars(true)
    }

    fn collect_reader_image_release_paths_with_avatars(&mut self, include_avatars: bool) -> Vec<PathBuf> {
        let old_item = self.clip_reader.as_ref().and_then(|c| c.item.clone());
        let mut paths: Vec<PathBuf> = self
            .clip_reader
            .as_ref()
            .map(|c| c.image_overrides.values().cloned().collect())
            .unwrap_or_default();
        if let Some(item) = old_item.filter(|i| i.kind == ItemKind::Image) {
            if let Some(path) = self.library.orig_cache.get(&item.id) {
                paths.push(path.clone());
            }
            if let Some(path) = self.library.thumbs.peek(&item.id, 1024) {
                paths.push(path);
            }
            if let Some(path) = self.library.thumbs.peek(&item.id, 512) {
                paths.push(path);
            }
        }
        if include_avatars {
            paths.extend(self.collect_reader_avatar_paths());
        }
        paths
    }

    /// 把当前阅读页的正文首帧与大图登记为待释放，切文章/离开剪藏/关闭阅读时调用。
    /// 与 Gallery 网格共享的 512 缩略图路径绝不强制释放，交给缓存 LRU 自然回收。
    pub(crate) fn queue_reader_image_releases(&mut self) {
        self.queue_reader_image_releases_with_avatars(true);
    }

    /// 同一篇正文刷新（重抓已经即时失效头像）时保留头像，避免迟到释放把新图清掉。
    pub(crate) fn queue_reader_image_releases_without_avatars(&mut self) {
        self.queue_reader_image_releases_with_avatars(false);
    }

    fn queue_reader_image_releases_with_avatars(&mut self, include_avatars: bool) {
        for path in self.collect_reader_image_release_paths_with_avatars(include_avatars) {
            if self.is_gallery_shared_thumb_path(&path) {
                continue;
            }
            self.library.pending_image_releases.push(path);
        }
    }

    /// Clips → Gallery：把旧空间阅读器图片延迟到新空间首帧 rows 稳定后再释放。
    pub(crate) fn defer_reader_image_releases_for_space_switch(&mut self) {
        for path in self.collect_reader_image_release_paths() {
            if self.is_gallery_shared_thumb_path(&path) {
                continue;
            }
            self.library.deferred_image_releases.push(path);
        }
    }

    pub fn set_space(&mut self, next: AppSpace, window: &mut Window, cx: &mut Context<Self>) {
        if self.space == next {
            return;
        }
        if self.space == AppSpace::Clips {
            // 离开剪藏空间：旧列表的待定位请求作废，回到剪藏时不误滚。
            self.cancel_clip_reveal();
        }
        let from_space = self.space;
        let from_scroll_key = crate::state::navigation::nav_scroll_key(&self.navigation.nav);
        let leaving_gallery_key = if from_space == AppSpace::Gallery && !self.quiet_gallery_active() {
            if !self.collection.applied_query_key.is_empty() {
                self.collection.applied_query_key.clone()
            } else {
                let filter = self.build_filter();
                crate::state::collection::query_key_for(&filter, self.navigation.sort)
            }
        } else {
            String::new()
        };
        let gallery_fallback_paths = if from_space == AppSpace::Gallery && !self.quiet_gallery_active() {
            self.collection_visible_paths_fallback()
        } else {
            Vec::new()
        };
        self.close_apple_menus();
        self.cancel_apple_auto_requests();
        // 切空间前先把未提交的标题 / 备注写回绑定条目，绝不丢字。
        self.flush_editing(cx);
        if self.space == AppSpace::Clips && next == AppSpace::Gallery {
            self.defer_reader_image_releases_for_space_switch();
        }
        self.dismiss_preview_immediately(cx);
        self.collection.hovered_gallery_item = None;
        self.break_view_motion();
        self.leave_clip_images_view();
        self.space = next;
        self.presentation.restored_thumb_fade_ptr = None;
        // 切空间立即按新空间重算标签口径（剪藏不混入外部标签/计数；迟到回包也按当前空间重算）。
        self.reapply_tag_counts();
        // 切空间（Clips ↔ Gallery）一律关闭页内查找并清空命中。
        self.close_reader_find_silent(cx);
        // 分段滑块与空间同源：从当前动画位置接力到新目标（快速连点不闪跳）；
        // 系统要求减少动态效果时直接落位。内容区不重播整块淡入（view_fade 不重置）。
        let reduce = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        self.presentation.on_space_switch(next, reduce, Instant::now());
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        // 切空间立刻卸载活跃原位视频并释放 WebView，不等待空闲计时。
        self.video.deactivate_video();
        self.snapshot_webview.destroy();
        self.clip_focus_mode = false;
        self.navigation.context_menu = None;
        self.navigation.popup = None;
        // 拖动中切空间：先把调色板拖拽收尾（查询 / 历史 / 色号回写），再清零。
        if self.navigation.filter_picker.drag.is_some() {
            self.filter_picker_end_drag(window, cx);
        }
        self.navigation.filter_picker.reset();
        self.hover_intent.reset();
        // 剪藏与图库的文件夹和标签互相隔离，切换空间时重置跨空间的导航与筛选
        if matches!(
            self.navigation.nav,
            NavSel::Unread
                | NavSel::Highlighted
                | NavSel::Folder(_)
                | NavSel::Tag(_)
                | NavSel::QuietRepo(_)
        ) {
            self.navigation.nav = NavSel::All;
        }
        // 条件是单一状态：切空间一并清空（芯片条随之消失，不会出现不可清除的空列表）。
        self.navigation.conds.clear();
        // 两个空间都回到各自的偏好状态；切空间不写偏好。
        // 首帧用目标空间的分栏宽度排版，避免网格在检查器展开途中重新分列。
        let inspector_limit = self.inspector_limit();
        self.chrome.switch_space(next, inspector_limit);
        // 同步换数据：只恢复新空间自己的上次列表（键不一致就为空），
        // 首帧绝不把上一空间 Clips 卡片画进 Gallery 行；后台 Query 到达后再 diff 合并。
        let next_query_key = {
            let filter = self.build_filter();
            crate::state::collection::query_key_for(&filter, self.navigation.sort)
        };
        // 空间切换唯一生产状态机：记忆旧空间滚动/列表快照、隔离滚动句柄、冻结/恢复回访保留集、
        // 提交保护 tiers 并为新空间准备首帧偏移恢复；测试直接驱动同一入口。
        let to_scroll_key = crate::state::navigation::nav_scroll_key(&self.navigation.nav);
        let request = crate::state::space_switch::SpaceSwitchRequest {
            from: from_space,
            to: next,
            library_generation: self.library.library_generation,
            leaving_gallery_key,
            entering_query_key: next_query_key.clone(),
            fallback_gallery_paths: gallery_fallback_paths,
            active_max: crate::app::thumb_paths::PROTECTED_THUMB_MAX,
            from_scroll_key,
            to_scroll_key,
        };
        let cache = self.library.image_cache.clone();
        let result = {
            let surface = &mut self.library.image_surface;
            let collection = &mut self.collection;
            cache.update(cx, |cache, _| {
                crate::state::space_switch::apply_space_switch_state(
                    surface, collection, cache, request,
                )
            })
        };
        let restored = result.entering_list_restored;
        self.library.gallery_protected_paths = result
            .transition
            .active_paths
            .into_iter()
            .collect();
        self.library.gallery_frame_paths.clear();
        self.library.gallery_protection_dirty = false;
        self.merge_collection_items();
        self.collection.layout_sig = (255, 0, 0, 0, false);
        if restored {
            // 列表已同步恢复：首帧重建 rows 后直接应用保存的滚动偏移，不等 Query 落地。
            self.presentation.mark_restored_list(&self.collection.items);
        }
        self.save_preferences();
        self.refresh_stats();
        self.request_query(true);
        if !restored {
            // 未命中快照（筛选/排序变化或首次加载）：仍等新空间 Query 落地再恢复偏移。
            self.collection.arm_scroll_restore_query(self.query_gen);
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn has_top_banner(&self) -> bool {
        (self.space == AppSpace::Clips && self.navigation.search_open) || self.has_active_filters()
    }

    /// 顶部浮层行（筛选条件条）各自的逻辑高度。
    pub(crate) fn overlay_banner_heights(&self) -> Vec<f32> {
        let mut hs = Vec::new();
        if self.has_active_filters() {
            hs.push(30.0);
        }
        hs
    }

    /// 浮层起始 y：默认 52；剪藏搜索栏展开时搜索栏占据 52..86，整体下移一行。
    pub(crate) fn overlay_banner_top(&self) -> f32 {
        if self.space == AppSpace::Clips && self.navigation.search_open {
            92.0
        } else {
            52.0
        }
    }

    /// 浮层最底边；无浮层返回 None。
    pub(crate) fn overlay_banner_bottom(&self) -> Option<f32> {
        let hs = self.overlay_banner_heights();
        if hs.is_empty() {
            return None;
        }
        let mut y = self.overlay_banner_top();
        for (ix, h) in hs.iter().enumerate() {
            if ix > 0 {
                y += 6.0;
            }
            y += h;
        }
        Some(y)
    }

    /// 画廊内容区在 TOP_SAFE_H 之外再让出的高度（单行 42，双行随时间增长）。
    pub fn top_banner_extra(&self) -> f32 {
        self.overlay_banner_bottom()
            .map(|bottom| (bottom - 52.0) + 8.0)
            .unwrap_or(0.0)
    }

    /// 剪藏列表顶部让位高度：无浮层 54（搜索栏展开 94），有浮层取浮层底边 + 8。
    pub fn clips_top_h(&self) -> f32 {
        match self.overlay_banner_bottom() {
            Some(bottom) => bottom + 8.0,
            None => {
                if self.navigation.search_open {
                    94.0
                } else {
                    54.0
                }
            }
        }
    }

    pub fn has_active_filters(&self) -> bool {
        !self.navigation.search_text.trim().is_empty() || !self.navigation.conds.is_empty()
    }

    pub fn current_folder_id(&self) -> Option<FolderId> {
        // 单一文件夹芯片视作当前文件夹（导入默认归入）；多枚时不猜。
        if self.navigation.conds.folders.len() == 1 {
            return self.navigation.conds.folders.first().cloned();
        }
        match &self.navigation.nav {
            NavSel::Folder(id) => Some(id.clone()),
            _ => None,
        }
    }

    // ---------- 库与欢迎层 ----------

    pub fn open_welcome(&mut self, can_cancel: bool) {
        // 欢迎页是模态层：先清悬停气泡并关闭同层菜单/弹层。
        self.dismiss_transient_overlays();
        // 欢迎页/换库都要立刻释放内嵌快照子进程。
        self.snapshot_webview.destroy();
        if self.welcome.is_some() {
            if let Some(w) = &mut self.welcome {
                w.can_cancel = can_cancel;
                w.mode_new = !can_cancel;
                w.created_new = false;
                w.ext_guide = None;
                w.busy = false;
                w.error = None;
                w.place_menu_open = false;
                w.name_dirty = false;
                w.show_full_path = false;
                self.onboarding_switch = Default::default();
                if w.name_text.trim().is_empty() {
                    w.name_text = crate::ui::onboarding::DEFAULT_LIBRARY_FOLDER.to_string();
                }
                // 关闭动画未收尾时重新打开：必须复位，否则透明度停在 0、卡片不可见。
                if w.closing {
                    w.closing = false;
                    w.anim = Spring::new(0.0);
                    w.anim.set(1.0);
                }
            }
            return;
        }
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.welcome = Some(Welcome {
            anim,
            closing: false,
            busy: false,
            error: None,
            can_cancel,
            mode_new: !can_cancel,
            created_new: false,
            ext_guide: None,
            name_input: None,
            name_sub: None,
            name_text: crate::ui::onboarding::DEFAULT_LIBRARY_FOLDER.to_string(),
            name_dirty: false,
            parent_dir: None,
            place_menu_open: false,
            show_full_path: false,
        });
    }

    pub fn close_welcome(&mut self) {
        self.pending_cloud_join = None;
        self.pending_cloud_join_root = None;
        self.pending_cloud_join_expected = None;
        if let Some(w) = &mut self.welcome {
            if crate::ui::onboarding::onboarding_can_dismiss(w.can_cancel) {
                // 尚未发出的延后切库随“返回”撤销；已发出的请求仍由 Opened/代次守门。
                if !self.media_notes.library_switch_in_flight {
                    self.media_notes.deferred_library_switch = None;
                }
                w.closing = true;
                w.anim.set(0.0);
            }
        }
    }

    // ---------- Quiet 双向同步 ----------

    /// 只更新条目上的 Quiet 关联（阅读器 / 单选详情 / 多选列表三处，避免整条覆盖）。
    pub(crate) fn apply_quiet_doc(&mut self, id: &ItemId, doc: Option<QuietDoc>) {
        if let Some(clip) = &mut self.clip_reader {
            if clip.item.as_ref().is_some_and(|item| &item.id == id) {
                if let Some(item) = clip.item.as_mut() {
                    item.quiet_doc = doc.clone();
                }
            }
        }
        if let Some((current, item, _)) = &mut self.collection.sel_item {
            if current == id {
                item.quiet_doc = doc.clone();
            }
        }
        if let Some(slot) = self
            .collection
            .sel_items
            .iter_mut()
            .find(|item| &item.id == id)
        {
            slot.quiet_doc = doc;
        }
    }

    /// 高亮补丁落库后：把新增 / 修改 / 删除的批注立即推送。
    /// `prev` 是补丁前的高亮列表；只有带文字且未在「不推送」名单里的批注才会同步。
    pub(crate) fn maybe_queue_quiet_notes(
        &mut self,
        item: &Item,
        prev: &[crate::api::Highlight],
        cx: &mut Context<Self>,
    ) {
        // 双向同步关闭：批注只留在本地，绝不自动回推 Quiet。
        if !crate::state::quiet_integration::auto_note_push_enabled() {
            return;
        }
        let Some(doc) = item.quiet_doc.as_ref() else {
            return;
        };
        let excluded = |id: &str| doc.excluded_note_ids.iter().any(|x| x == id);
        let mut ops: Vec<QuietPendingComment> = Vec::new();
        // 新增与文字修改。
        for hl in &item.highlights {
            if excluded(&hl.id) {
                continue;
            }
            let note = hl.note.trim();
            if note.is_empty() || hl.quote.trim().is_empty() {
                continue;
            }
            if let Some(link) = doc.comment_ids.get(&hl.id) {
                if link.note.trim() != note {
                    ops.push(QuietPendingComment {
                        highlight_id: hl.id.clone(),
                        quote: hl.quote.clone(),
                        note: hl.note.clone(),
                        created_at: hl.created_at,
                        op: crate::api::QuietNoteOp::Update,
                        comment_id: link.comment_id.clone(),
                    });
                }
                continue;
            }
            // 旧版兜底汇总推过、但没有线程 ID：无法编辑，不再重复新增。
            if doc.synced_note_ids.iter().any(|x| x == &hl.id) {
                continue;
            }
            ops.push(QuietPendingComment {
                highlight_id: hl.id.clone(),
                quote: hl.quote.clone(),
                note: hl.note.clone(),
                created_at: hl.created_at,
                op: crate::api::QuietNoteOp::Add,
                comment_id: String::new(),
            });
        }
        // 删除高亮、或把批注文字清空：已推过的线程同步删除；
        // 若仍在待推/在途新增（尚未写回 comment_ids），也发出空 comment_id 的 Delete，
        // 供后台在合并阶段抵消待推 Add 或按最新磁盘 comment_ids 追删，绝不留孤儿批注。
        for old in prev {
            let current = item.highlights.iter().find(|hl| hl.id == old.id);
            let gone = current.is_none();
            let cleared = current
                .map(|hl| hl.note.trim().is_empty() && !old.note.trim().is_empty())
                .unwrap_or(false);
            if !(gone || cleared) {
                continue;
            }
            if let Some(link) = doc.comment_ids.get(&old.id) {
                ops.push(QuietPendingComment {
                    highlight_id: old.id.clone(),
                    quote: old.quote.clone(),
                    note: String::new(),
                    created_at: old.created_at,
                    op: crate::api::QuietNoteOp::Delete,
                    comment_id: link.comment_id.clone(),
                });
            } else if !old.note.trim().is_empty() && !excluded(&old.id) {
                ops.push(QuietPendingComment {
                    highlight_id: old.id.clone(),
                    quote: old.quote.clone(),
                    note: String::new(),
                    created_at: old.created_at,
                    op: crate::api::QuietNoteOp::Delete,
                    comment_id: String::new(),
                });
            }
        }
        if ops.is_empty() {
            return;
        }
        self.bg.send(Job::QuietPushNotes {
            id: item.id.clone(),
            enqueue: ops,
        });
        cx.notify();
    }
    /// 系统外观变化不会自动重新计算 Fullfold 自己的 Palette。
    /// 只有选择「跟随系统」时响应，手动浅色 / 深色保持固定。
    pub(crate) fn observe_system_appearance(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.observe_window_appearance(window, |this, _window, cx| {
            if this.theme_pref != ThemePref::System {
                return;
            }
            apply_theme(ThemePref::System, cx);
            this.palette = resolve_palette(ThemePref::System, cx);
            this.sync_clip_highlights(cx);
            cx.notify();
        })
    }
}
