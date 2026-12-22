//! Main-window coordination.

use crate::*;
use crate::masonry::{band_buckets, band_count, reset_offset};

impl AppView {
    pub fn reset_pane_widths(&mut self, cx: &mut Context<Self>) {
        self.chrome.sidebar_w = SIDEBAR_W;
        self.chrome.clip_feed_w = CLIP_FEED_W;
        self.set_inspector_width(INSPECTOR_W);
        if !self.chrome.sidebar_collapsed {
            self.chrome.sidebar_spring.snap(self.chrome.sidebar_w);
        }
        self.sync_layout();
        self.save_preferences();
        self.show_notice(crate::i18n::t("已恢复默认分栏宽度").into());
        cx.notify();
    }

    pub fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        let system_dark = !matches!(
            cx.window_appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let next = self
            .theme_pref
            .next_visible(self.palette.is_dark, system_dark);
        self.set_theme_pref(next, cx);
    }

    // ---------- 布局 ----------

    pub fn clip_cover_h(avail_w: f32) -> f32 {
        (avail_w * 0.40).clamp(108.0, 152.0).round()
    }

    pub fn clip_card_height(item: &ItemSummary, avail_w: f32) -> f32 {
        Self::clip_card_height_with_title(item, avail_w, false)
    }
    /// 含列表译题行时的卡片高度（无译题时不增加空白）。
    pub fn clip_card_height_with_title(item: &ItemSummary, avail_w: f32, has_translated_title: bool) -> f32 {
        Self::clip_card_base_height(item, avail_w) + if has_translated_title { 16.0 } else { 0.0 }
    }

    fn clip_card_base_height(item: &ItemSummary, avail_w: f32) -> f32 {
        // 视频卡片始终渲染封面区（无封面时给占位与状态徽章）；带视频的网页文章
        // 与纯视频卡片同构（列表用 platform 判定渲染下载徽章），高度模型必须一致。
        let video_like = item.kind == ItemKind::Video
            || (item.kind == ItemKind::Article && item.platform.is_some());
        if item.has_cover || video_like {
            Self::clip_cover_h(avail_w) + 64.0
        } else if item
            .excerpt
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
        {
            92.0
        } else {
            60.0
        }
    }

    /// 记下当前 (空间, 导航) 的列表滚动位置：切空间 / 切导航 / 前进后退前调用。
    pub(crate) fn remember_current_scroll(&mut self) {
        let key = (self.space, nav_scroll_key(&self.navigation.nav));
        let y = -self.collection.list_handle.offset().y.as_f32();
        if y.is_finite() && y >= 0.0 {
            self.collection.scroll_memory.insert(key, y);
        }
    }

    /// 为新 (空间, 导航) 准备滚动恢复点：新列表落地后由 `sync_layout` 消费。
    /// 同时清掉上一次查询等待臂，由调用方按是否命中空间快照决定是否重新等待。
    pub(crate) fn prepare_scroll_restore(&mut self) {
        let key = (self.space, nav_scroll_key(&self.navigation.nav));
        self.collection.pending_scroll_restore =
            Some(self.collection.scroll_memory.get(&key).copied().unwrap_or(0.0));
        self.collection.scroll_restore_query_gen = None;
    }

    pub(crate) fn sync_layout(&mut self) {
        let is_clips = self.space == AppSpace::Clips;
        let window_width = self.viewport_w;
        let sb = crate::masonry::layout_sidebar_width(
            is_clips,
            self.chrome.sidebar_spring.value,
            self.chrome.sidebar_spring.target,
        );
        // 剪藏的信息栏与图库一样是并排分栏：展开时挤压阅读区，而不是悬浮遮挡。
        let insp = self.chrome.inspector_spring.value.max(0.0);
        let mode = if is_clips {
            3u8
        } else {
            match self.navigation.view_mode {
                ViewMode::Waterfall => 0u8,
                ViewMode::Rows => 1u8,
                ViewMode::List => 2u8,
            }
        };
        let (content_w, avail, cols, tile_w) = if is_clips {
            let content_w = if self.clip_focus_mode {
                0.0
            } else {
                // macOS 收起侧栏时，红绿灯 + 展开钮 + 标题 + 按钮组需要至少 300px 防裁切
                let min_feed = self.feed_min_width();
                // 信息栏展开时先压缩列表、再压缩阅读区，避免阅读区跌破可读宽度。
                let max_feed = (window_width - sb - insp - super::pane_resize::READER_MIN).max(min_feed);
                self.chrome.clip_feed_w
                    .clamp(min_feed, CLIP_FEED_MAX_W.min(max_feed))
            };
            let avail = (content_w - CLIP_PAD_X * 2.0 - CLIP_CARD_EDGE_GUTTER).max(160.0);
            (content_w, avail, 1usize, crate::masonry::grid_tile_w(avail, 1, GRID_GAP))
        } else {
            let m = crate::masonry::gallery_grid_metrics(
                window_width,
                sb,
                insp,
                mode,
                self.navigation.tile_scale,
            );
            (m.content_w, m.avail_w, m.cols, m.tile_w)
        };
        self.collection.content_w = content_w;
        let banner = self.has_top_banner();
        let sig = (mode, cols, self.collection.items.len(), (avail * 2.0) as u32, banner);
        if sig != self.collection.layout_sig {
            self.collection.layout_sig = sig;
            self.collection.cols = cols;
            self.collection.avail_w = avail;
            self.collection.tile_w = tile_w;
            self.rebuild_rows();
            // 空间快照命中时首帧直接落到保存偏移，绝不先回顶闪画顶部行；
            // 直接归零，绝不走 `scroll_to_item(Top)`：首帧 0×0 视口会把
            // Top 算成 Nearest 并留下 -800 的永久偏移（网页 iframe 尤甚）。
            // 新空间 Query 尚未落地时 offset 为 0 占位，不消费待恢复位置。
            #[cfg(feature = "devtools")]
            let restore_target = self.collection.pending_scroll_restore;
            self.collection.apply_layout_rebuild_scroll_offset();
            #[cfg(feature = "devtools")]
            if let Some(target) = restore_target {
                let top = (-self.collection.list_handle.offset().y.as_f32()).max(0.0);
                self.devtools_hub.scroll_restore = Some((target, top));
            }
        }
    }

    pub fn tile_h(&self, s: &ItemSummary) -> f32 {
        crate::masonry::waterfall_card_height(
            crate::masonry::card_aspect(s.width, s.height),
            self.collection.tile_w,
        )
    }

    pub(crate) fn rebuild_rows(&mut self) {
        // 记录本次布局所依据的紧凑布局快照；不再共享 items Rc，原地已读/补丁零深拷贝。
        self.collection.layout_items =
            crate::state::collection::layout_snapshot(&self.collection.items);
        let n = self.collection.items.len();
        let gap = GRID_GAP;
        let top_h = TOP_SAFE_H + self.top_banner_extra();
        let mut rows = Vec::new();
        if self.space == AppSpace::Clips {
            rows.push(size(px(self.collection.avail_w), px(self.clips_top_h())));
            for item in self.collection.items.iter() {
                let has_tr = self.translation.titles.get(&item.id).is_some_and(|t| !t.trim().is_empty());
                let h = Self::clip_card_height_with_title(item, self.collection.avail_w, has_tr) + CLIP_CARD_GAP;
                rows.push(size(px(self.collection.avail_w), px(h)));
            }
            rows.push(size(px(self.collection.avail_w), px(16.0)));
            self.collection.mason = Rc::new(Vec::new());
            self.collection.mason_bands = Rc::new(Vec::new());
            self.collection.mason_h = 0.0;
            self.collection.rows = Rc::new(rows);
            return;
        }
        match self.navigation.view_mode {
            ViewMode::List => {
                rows.push(size(px(self.collection.avail_w), px(top_h)));
                for _ in 0..n {
                    rows.push(size(px(self.collection.avail_w), px(48.0)));
                }
                rows.push(size(px(self.collection.avail_w), px(BOTTOM_SAFE_H)));
                self.collection.mason = Rc::new(Vec::new());
                self.collection.mason_bands = Rc::new(Vec::new());
                self.collection.mason_h = 0.0;
            }
            ViewMode::Rows => {
                // 方格模式固定 1:1：边长等于列宽，不再按密度取等高行高。
                let row_tile_h = self.collection.tile_w;
                rows.push(size(px(self.collection.avail_w), px(top_h)));
                let rc = n.div_ceil(self.collection.cols.max(1));
                for _ in 0..rc {
                    rows.push(size(px(self.collection.avail_w), px(row_tile_h + gap)));
                }
                rows.push(size(px(self.collection.avail_w), px(BOTTOM_SAFE_H)));
                self.collection.mason = Rc::new(Vec::new());
                self.collection.mason_bands = Rc::new(Vec::new());
                self.collection.mason_h = 0.0;
            }
            ViewMode::Waterfall => {
                let cols = self.collection.cols.max(1);
                let aspects: Vec<f32> = self
                    .collection
                    .items
                    .iter()
                    .map(|item| crate::masonry::card_aspect(item.width, item.height))
                    .collect();
                let layout = crate::masonry::waterfall_cards(
                    &aspects,
                    cols,
                    self.collection.tile_w,
                    top_h,
                    gap,
                );
                let cards = layout.cards;
                let total = layout.total_h;
                let count = band_count(total);
                let bands = band_buckets(&cards, count);
                self.collection.mason_h = total;
                self.collection.mason = Rc::new(cards);
                self.collection.mason_bands = Rc::new(bands);
                for i in 0..count {
                    let h = if i + 1 == count {
                        (total - i as f32 * MASONRY_BAND).max(1.0)
                    } else {
                        MASONRY_BAND
                    };
                    rows.push(size(px(self.collection.avail_w), px(h)));
                }
            }
        }
        self.collection.rows = Rc::new(rows);
    }

    // ---------- 每帧动画与后台轮询 ----------

    /// 校验阅读器当前已稳定装载目标条目（非切条目过渡期，且 `clip.item.id == id`），
    /// 防止在飞回调把新条目的视频状态脏写到旧条目上。
    pub(crate) fn clip_matches_loaded_parts(
        clip_id: &str,
        loading: bool,
        loaded_item_id: Option<&str>,
        target_id: &str,
    ) -> bool {
        clip_id == target_id && !loading && loaded_item_id == Some(target_id)
    }

    pub(crate) fn clip_matches_loaded_item(
        clip: &ui::reader_pane::ClipReaderState,
        id: &str,
    ) -> bool {
        Self::clip_matches_loaded_parts(
            &clip.id,
            clip.loading,
            clip.item.as_ref().map(|i| i.id.as_str()),
            id,
        )
    }

    /// 划词浮层遮挡判定（纯函数）：仅在划词浮层真实可见（`pending_sel.is_some()`）时为 true，
    /// 绝不把无选区的点击 误判为遮挡而秒杀原位视频。
    pub(crate) fn selection_popover_occludes(
        view_mode: ui::reader_pane::ReaderViewMode,
        has_pending_sel: bool,
    ) -> bool {
        view_mode == ui::reader_pane::ReaderViewMode::Clean && has_pending_sel
    }

    /// 原位视频是否必须卸载：切条目 / 原生不支持 / 被遮挡；播放态 InlineVideo 菜单已由
    /// 遮挡矩阵豁免，不会被这里判为 occluded。
    pub(crate) fn inline_video_should_teardown(
        still_same_item: bool,
        webview_supported: bool,
        occluded: bool,
    ) -> bool {
        !still_same_item || occluded || !webview_supported
    }

    /// 构造 WebView 统一遮挡矩阵输入（复用于每帧 `should_show_webview` 与下载完成 `auto_play` 前守卫）。
    pub(crate) fn webview_occlusion_input(
        &self,
        mode_snapshot: bool,
        mode_video: bool,
    ) -> crate::snapshot_webview::OcclusionInput {
        let clip = self.clip_reader.as_ref();
        let item = clip.and_then(|c| c.item.as_ref());
        // 切条目期间会保留上一篇的展示：只要还有可展示内容，就不能因为 loading
        // 把内嵌快照藏掉，否则旧快照会闪一帧空白。
        let loading = clip
            .map(|c| c.loading && c.item.is_none())
            .unwrap_or(true);
        let has_error = clip.map(|c| c.error.is_some()).unwrap_or(false);
        let has_snapshot = clip.map(|c| c.snapshot.is_some()).unwrap_or(false);
        let is_article = item
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(false);
        let typography = clip.map(|c| c.typography_open).unwrap_or(false);
        // 阅读器顶栏悬停气泡在视频模式下收在 52px 顶栏内，不遮挡下方正文视频，
        // 悬停顶栏按钮不再切断正在播放的原位视频。
        let hover_tip = if mode_video && !mode_snapshot {
            false
        } else {
            crate::snapshot_webview::should_render_reader_hover_tip(
                mode_snapshot,
                typography,
                self.navigation.popup.is_some(),
            ) && self
                .hover_intent
                .active_id()
                .is_some_and(ui::reader_pane::is_reader_top_tip_key)
        };
        crate::snapshot_webview::OcclusionInput {
            space_clips: self.space == AppSpace::Clips,
            mode_snapshot,
            mode_video,
            loading,
            has_error,
            has_snapshot,
            is_article,
            is_video: mode_video,
            welcome: self.welcome.is_some(),
            settings: self.window_controls.settings_tab.is_some(),
            migration_dialog: self.migration.open,
            quiet_dialog: self.quiet_integration.quiet_dialog.is_some(),
            dialog: self.modal.dialog.is_some() || self.video.close_guard_open,
            overlay: self.modal.overlay.is_some(),
            reader: self.reader.is_some(),
            drag: self.interaction.drag_count > 0,
            context_menu: crate::ui::overlay::inline_video_menu::context_menu_occludes_webview(
                self.navigation.context_menu.as_ref(),
                self.video.active_video.as_ref(),
                mode_video,
            ),
            popup: self.navigation.popup.is_some(),
            typography,
            bottom_folder: clip.map(|c| c.bottom_folder_open || c.bottom_tags_expanded).unwrap_or(false),
            notices: !self.notices.cards.is_empty(),
            clipboard_prompt: self.clipboard_prompt.prompt.is_some(),
            pair_prompt: self.pair_prompt.is_some(),
            inspector_popover: self.navigation.inspector_popover.is_some(),
            image_pick: self.clip_images.pick.is_some(),
            recapture_dialog: !self.modal.recapture_queue.is_empty(),
            quiet_repo_picker: self.quiet.repo_picker.is_some(),
            obsidian_picker: self.quiet.obsidian_picker.is_some(),
            hover_tip,
            selection_popover: self.translation.sel.open || self.translation.reader.menu_open
                || clip.is_some_and(|c| {
                Self::selection_popover_occludes(c.view_mode, c.pending_sel.is_some())
                    || (c.view_mode == ui::reader_pane::ReaderViewMode::Clean
                        && (c.active_hl_pill_open || c.editing_hl.is_some() || c.peek_hl_id.is_some()))
            }),
            image_preview: self.modal.image_preview.is_some(),
            search_panel: self.navigation.search_panel.is_some(),
            archive_confirm: clip.map(|c| c.archive_confirm_open).unwrap_or(false),
            quiet_versions: self.quiet_integration.quiet_versions.is_some(),
            find_bar: clip.is_some_and(|c| c.find.open && c.view_mode == ui::reader_pane::ReaderViewMode::Clean),
            toc_open: clip.is_some_and(|c| c.toc_open()),
            // 原位视频播放中打开标注面板不得拆掉播放器：视频单例继续存活，
            // 仅非视频/快照场景把批注抽屉当作整层遮挡处理。
            anno_overlay: self.annotation_drawer_visible() && !mode_video,
        }
    }

    /// 统一遮挡判定：任何浮层/弹窗/提示出现时都必须立刻隐藏内嵌快照，
    /// 关闭后自动恢复，避免 WebView 原生子窗口穿透到弹窗之上。
    pub(crate) fn should_show_webview(&self) -> bool {
        let clip = self.clip_reader.as_ref();
        let mode_snapshot = clip
            .map(|c| c.view_mode == ui::reader_pane::ReaderViewMode::Snapshot)
            .unwrap_or(false);
        let item = clip.and_then(|c| c.item.as_ref());
        let mode_video = !mode_snapshot
            && self
                .video
                .active_video
                .as_ref()
                .is_some_and(|(aid, _)| item.is_some_and(|i| i.id == *aid));
        let input = self.webview_occlusion_input(mode_snapshot, mode_video);
        crate::snapshot_webview::should_show_webview(&input)
    }

    /// 当前纯净阅读区是否允许立刻自动开播原位视频（无浮层/弹窗/菜单/目录/查找条等遮挡）。
    pub(crate) fn can_auto_play_inline_video(&self) -> bool {
        let input = self.webview_occlusion_input(false, true);
        crate::snapshot_webview::should_show_webview(&input)
    }

    /// 通知阅读器 `TextViewState` 立即重绘（确保原位视频块在 `gpui-fast` 保留子树下立刻刷新）。
    pub(crate) fn notify_reader_text_view(&self, cx: &mut Context<Self>) {
        if let Some(tv) = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone()) {
            tv.update(cx, |_, cx| cx.notify());
        }
    }

    /// 原位视频块（控制条/状态行）状态变化后的统一刷新：阅读器 `TextViewState` 与主窗口一起重绘。
    pub(crate) fn refresh_video_ui(&self, cx: &mut Context<Self>) {
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 把阅读区当前状态推给内嵌快照/原位视频宿主：懒创建、跟随 bounds、视口越界卸载、遮挡隐藏与销毁。
    /// 返回是否需要紧接着请求下一帧动画（用于「先画 1 帧冻结图，再隐藏 WebView」的无缝切换）。
    pub(crate) fn sync_snapshot_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // 网页演示/Linux 没有内嵌 WebView：不尝试挂载原生子窗口，阅读器改用
        // 「在浏览器打开离线快照」的温和降级（快照文件仍然被消费，不是死文件）。
        if !crate::snapshot_webview::supported() {
            self.snapshot_webview.destroy();
            return false;
        }
        if self.video.standalone.is_some() {
            if self.current_preview_video_key().as_deref()
                == self.video.standalone.as_ref().map(|video| video.key.as_str())
                && crate::snapshot_webview::video_webview_supported()
            {
                return self.sync_standalone_webview(window, cx);
            }
            self.stop_standalone_playback();
        }
        let clip = self.clip_reader.as_ref();
        let item = clip.and_then(|c| c.item.clone());
        let item_dir = clip.and_then(|c| c.dir.clone());
        let clip_video = clip.and_then(|c| c.video.clone());
        let item_article = item
            .as_ref()
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(false);
        // 挂载根就是条目目录里的 `files/`（阅读器加载时已缓存到 clip.dir）。
        let mut background = item_dir
            .as_ref()
            .map(|dir| dir.join("files"))
            .filter(|files| files.is_dir())
            .unwrap_or_default();
        let mode_snapshot = clip
            .map(|c| c.view_mode == ui::reader_pane::ReaderViewMode::Snapshot)
            .unwrap_or(false);
        let has_snapshot = clip.map(|c| c.snapshot.is_some()).unwrap_or(false);
        let occluded = !self.should_show_webview();

        // 单例原位视频裁决：切文章 / 切空间 / 切快照 / 触发遮挡才卸载；
        // 正文滚动只裁剪 / 隐藏原生层，不暂停、不重置、不重载播放器。
        let mut video_page = None;
        let mut active_bounds: Option<(f32, f32, f32, f32, f32)> = None;
        let mut active_clip: Option<Vec<(f64, f64, f64, f64)>> = None;
        let mut video_waiting_paint = false;
        let in_lightbox = self.video.lightbox.is_some();
        // 媒体标注面板 / 编辑浮卡（GPUI 顶层）出现时从原生层裁剪中扣除，避免被 WebView 盖住。
        let overlay_excludes = self.media_notes_overlay_exclude_rects();
        if let Some((active_item_id, active_vid)) = self.video.active_video.clone() {
            let still_same_item = self.space == AppSpace::Clips
                && !mode_snapshot
                && item.as_ref().is_some_and(|i| i.id == active_item_id);
            if Self::inline_video_should_teardown(
                still_same_item,
                crate::snapshot_webview::video_webview_supported(),
                occluded,
            ) {
                self.teardown_current_video_lightbox();
                self.video.deactivate_video();
                self.notify_reader_text_view(cx);
                cx.notify();
            } else {
                let v_probe = self.video.video_rect_probe.get();
                let s_probe = self.video.scroll_rect_probe.get();
                let guard = if in_lightbox {
                    if v_probe.paint_gen <= self.video.active_video_activated_gen {
                        crate::snapshot_webview::InlineVideoGuard::WaitingFirstPaint
                    } else if v_probe.size.0 >= 2.0 && v_probe.size.1 >= 2.0 {
                        crate::snapshot_webview::InlineVideoGuard::Visible
                    } else {
                        crate::snapshot_webview::InlineVideoGuard::WaitingFirstPaint
                    }
                } else {
                    crate::snapshot_webview::evaluate_inline_video_guard(
                        v_probe,
                        s_probe,
                        self.video.active_video_activated_gen,
                        self.video.paint_gen,
                    )
                };
                if matches!(
                    guard,
                    crate::snapshot_webview::InlineVideoGuard::WaitingFirstPaint
                ) {
                    if self.snapshot_webview.has_video(&active_item_id, &active_vid) {
                        // Zoom only moves the existing player. Keep its document alive
                        // while the destination waits for its first usable bounds.
                        return true;
                    }
                    video_waiting_paint = true;
                } else {
                    let video_rect = crate::platform::webview::LogicalRect::new(
                        v_probe.origin.0,
                        v_probe.origin.1,
                        v_probe.size.0,
                        v_probe.size.1,
                    );
                    let visible_keep = match guard {
                        crate::snapshot_webview::InlineVideoGuard::Visible => {
                            self.video.active_video_offscreen = false;
                            if in_lightbox {
                                Some(video_rect)
                            } else {
                                crate::snapshot_webview::inline_video_clip_rect(v_probe, s_probe)
                            }
                        }
                        _ => {
                            self.video.active_video_offscreen = true;
                            None
                        }
                    };
                    self.video.video_synced_probe = v_probe;
                    if let Some(item) = item.as_ref()
                        && let Some(video) = item
                            .effective_videos()
                            .into_iter()
                            .find(|v| v.id == active_vid)
                        && let Some(abs_file) =
                            crate::ui::reader_video::resolve_playable_video_file(
                                item_dir.as_deref(),
                                item,
                                &video,
                                clip_video.as_ref(),
                            )
                    {
                        if background.as_os_str().is_empty() {
                            if let Some(files_root) =
                                crate::ui::reader_video::files_root_for_video_file(
                                    item_dir.as_deref(),
                                    &abs_file,
                                )
                            {
                                background = files_root;
                            }
                        }
                        video_page = crate::snapshot_webview::video_page_for(
                            &video.id,
                            &item.title,
                            video.poster.as_deref(),
                            &abs_file,
                            &background,
                            true,
                            self.video.active_video_resume_sec,
                            video.is_gif,
                        );
                        if video_page.is_some() {
                            active_bounds = Some((
                                v_probe.origin.0,
                                v_probe.origin.1,
                                v_probe.size.0,
                                v_probe.size.1,
                                v_probe.scale,
                            ));
                            active_clip = Some(match visible_keep {
                                Some(keep) => crate::snapshot_webview::subtract_logical_rects(
                                    keep,
                                    &overlay_excludes,
                                )
                                .into_iter()
                                .map(|r| (r.x as f64, r.y as f64, r.w as f64, r.h as f64))
                                .collect(),
                                None => Vec::new(),
                            });
                        } else {
                            self.video.set_inline_play_error(
                                active_item_id,
                                active_vid,
                                crate::i18n::t("本地视频路径不在条目目录内，无法内嵌加载").to_string(),
                            );
                            self.notify_reader_text_view(cx);
                            cx.notify();
                        }
                    } else {
                        self.video.set_inline_play_error(
                            active_item_id,
                            active_vid,
                            crate::i18n::t("未找到本地视频文件，可能已被移动或删除").to_string(),
                        );
                        self.notify_reader_text_view(cx);
                        cx.notify();
                    }
                }
            }
        }

        let (x, y, w, h, scale) = active_bounds
            .unwrap_or_else(|| self.snapshot_webview.viewport_sink().get());
        // 快照查找条浮在内容区右上角：打开时从原生 WebView 裁剪区挖洞，避免被盖住。
        if active_clip.is_none() && mode_snapshot {
            active_clip = self.snapshot_find_clip_rects((x, y, w, h));
        }

        // 没有快照且无活跃原位视频 / 未打开阅读器 / 离开剪藏空间：立即销毁子进程。
        let destroy = !(self.space == AppSpace::Clips
            && self.clip_reader.is_some()
            && ((item_article && has_snapshot) || video_page.is_some()));
        let frame = crate::snapshot_webview::SnapshotFrame {
            mode_snapshot,
            video: video_page,
            occluded,
            destroy: destroy || background.as_os_str().is_empty(),
            // 与 files_root 同源：都以正在展示的条目为准，切条目过渡期不会拿
            // 新 item_id 配旧 files_root。
            item_id: item.as_ref().map(|i| i.id.clone()).unwrap_or_default(),
            files_root: background,
            source_url: item.as_ref().and_then(|i| i.source_url.clone()),
            allowed_file: None,
            origin: (x as f64, y as f64),
            size: (w as f64, h as f64),
            scale: if scale > 0.0 { scale } else { 1.0 },
            clip_rects: active_clip,
        };
        // 加载期底色跟随应用画布：暗色主题下原生 WebView 空文档不闪白。
        let canvas = self.palette.canvas.to_rgb();
        self.snapshot_webview.set_backdrop_color((
            (canvas.r * 255.0).round() as u8,
            (canvas.g * 255.0).round() as u8,
            (canvas.b * 255.0).round() as u8,
        ));
        self.snapshot_webview
            .set_video_options(self.video_player_options());
        let actions = self.snapshot_webview.sync(&frame);
        if let Some(job) = actions.create {
            let generation = job.generation;
            // 关键：`build_as_child` 必须在 update 之外执行（Windows 会泵送消息）。
            // `spawn_in` 拿到的窗口上下文可以在创建前再次确认窗口仍然存活。
            cx.spawn_in(
                window,
                async move |this: gpui_kit::WeakEntity<AppView>,
                            cx: &mut gpui_kit::AsyncWindowContext| {
                    // 1) 创建前最后确认：宿主仍要这次创建，且窗口还在（句柄现取，避免悬垂）。
                    let prepared = this.update_in(cx, |this, window, cx| {
                        if !this.snapshot_webview.create_is_current(generation, &job.item_id) {
                            return None;
                        }
                        match crate::snapshot_webview::current_raw(window) {
                            Some(raw) => Some(raw),
                            None => {
                                this.snapshot_webview
                                    .fail(generation, crate::i18n::t("无法获取原生窗口句柄").to_string());
                                this.notify_reader_text_view(cx);
                                cx.notify();
                                None
                            }
                        }
                    });
                    let Ok(Some(raw)) = prepared else {
                        return;
                    };
                    // 2) 原生创建在 update 之外进行。
                    let built = crate::snapshot_webview::create(raw, &job);
                    // 3) 代际不一致的晚到结果会被宿主安全丢弃。
                    let _ = this.update(cx, |this, cx| {
                        match built {
                            Ok(live) => this
                                .snapshot_webview
                                .install(generation, live, &job.item_id),
                            Err(err) => this.snapshot_webview.fail(generation, err),
                        }
                        this.notify_reader_text_view(cx);
                        cx.notify();
                    });
                },
            )
            .detach();
        }
        if let Some(freeze_job) = actions.freeze {
            let generation = freeze_job.generation;
            let item_id = freeze_job.item_id;
            let timeout_tx = freeze_job.timeout_tx;
            let rx = freeze_job.rx;
            // 超时兜底：哪怕 WKWebView 回调异常延迟，120ms 内也必定隐藏 WebView 让出前台给弹窗。
            cx.spawn(async move |_this, cx: &mut gpui_kit::AsyncApp| {
                cx.background_executor()
                    .timer(crate::snapshot_webview::FREEZE_CAPTURE_TIMEOUT)
                    .await;
                let _ = timeout_tx.try_send(crate::snapshot_webview::FreezeOutcome::TimedOut);
            })
            .detach();
            // 注意：绝不能在异步回调中调用 `window.request_animation_frame()`（`rendered_entity_stack` 为空会 panic）；
            // 只需 `cx.notify()` 唤醒下一次 `AppView::render -> tick_animations -> sync_snapshot_webview`。
            cx.spawn(
                async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                    let outcome = rx
                        .recv()
                        .await
                        .unwrap_or(crate::snapshot_webview::FreezeOutcome::TimedOut);
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .snapshot_webview
                            .finish_freeze(generation, &item_id, outcome)
                        {
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        // 切回「纯净阅读」后界面静止就不再出帧，这里补一次 30 秒后的回收唤醒，
        // 保证隐藏的空闲 WebView 一定会被子进程回收，而不是等下一次交互。
        if self.snapshot_webview.take_reap_wakeup() {
            cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                let wait = crate::snapshot_webview::IDLE_REAP_AFTER + Duration::from_millis(500);
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.snapshot_webview.maybe_reap_idle(Instant::now());
                    cx.notify();
                });
            })
            .detach();
        }
        // 纯净阅读 ↔ 网页快照标注双向同步：标注/主题变化时推送全量幂等载荷。
        if mode_snapshot {
            let is_dark = self.palette.is_dark;
            let highlights = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.item.as_ref())
                .map(|item| item.highlights.clone())
                .unwrap_or_default();
            let notes_open = self
                .clip_reader
                .as_ref()
                .map(|c| c.annotations_open)
                .unwrap_or(false);
            let item_id = self.clip_reader.as_ref().and_then(|c| c.item.as_ref())
                .map(|item| item.id.as_str()).unwrap_or("");
            let payload =
                crate::snapshot_webview::annotations_sync_payload_for_item(&highlights, is_dark, notes_open, item_id);
            self.snapshot_webview.sync_annotations(&payload);
            let (find_open, find_query) = self
                .clip_reader
                .as_ref()
                .map(|c| (c.find.open, c.find.run.query.clone()))
                .unwrap_or((false, String::new()));
            self.snapshot_webview.sync_find(find_open, &find_query);
            if let Some(clip) = self.clip_reader.as_ref() {
                if let Some(item) = clip.item.as_ref().filter(|item| item.kind == ItemKind::Article) {
                    let adopt_payload = crate::snapshot_webview::adopt_sync_payload(
                        &item.id,
                        &clip.image_adopt.dests,
                        &clip.image_adopt.statuses,
                        is_dark,
                    );
                    self.snapshot_webview.sync_adopt(&adopt_payload);
                }
            }
        }
        actions.request_next_frame || video_waiting_paint
    }


}

#[cfg(test)]
mod tests {
    use crate::api::{ItemKind, ItemSummary};
    use crate::AppView;

    fn summary(kind: ItemKind, platform: Option<&str>, has_cover: bool, excerpt: Option<&str>) -> ItemSummary {
        ItemSummary {
            id: "cap_test".to_string(),
            title: "示例".to_string(),
            kind,
            ext: "md".to_string(),
            width: 0,
            height: 0,
            bytes: 0,
            added_at: 0,
            favorite: false,
            tags: Vec::new(),
            palette: Vec::new(),
            source_url: None,
            author: None,
            excerpt: excerpt.map(str::to_string),
            reading_min: 0,
            duration_ms: 0,
            expected_bytes: None,
            read: false,
            highlight_count: 0,
            has_cover,
            platform: platform.map(str::to_string),
            video_ready: false,
            site_icon: None,
            origin: None, rating: 0, is_live_photo: false, live_photo_video: None,
        }
    }

    #[test]
    fn coverless_video_article_uses_same_card_height_as_pure_video() {
        let avail_w = 326.0;
        let video_card = AppView::clip_card_height(&summary(ItemKind::Video, None, false, None), avail_w);
        let video_article = AppView::clip_card_height(
            &summary(ItemKind::Article, Some("x"), false, Some("摘要")),
            avail_w,
        );
        let plain_article = AppView::clip_card_height(
            &summary(ItemKind::Article, None, false, Some("摘要")),
            avail_w,
        );
        assert_eq!(
            video_article, video_card,
            "无封面的带视频文章必须预留封面区（下载徽章不被裁切）"
        );
        assert_eq!(video_article, AppView::clip_cover_h(avail_w) + 64.0);
        assert!(plain_article < video_article, "普通无封面文章不应预留封面区");
    }
}
