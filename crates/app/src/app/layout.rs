//! Main-window coordination.

use crate::*;
use crate::masonry::{band_buckets, band_count, reset_offset};

impl AppView {
    pub fn reset_pane_widths(&mut self, cx: &mut Context<Self>) {
        self.chrome.sidebar_w = SIDEBAR_W;
        self.chrome.clip_feed_w = CLIP_FEED_W;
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

    pub fn thumb_for(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        // 官网 iframe 已滚出视口：离屏休眠期间不再发起新解码，回屏后按可见卡片补载。
        #[cfg(target_family = "wasm")]
        if !self.web_demo_visible {
            return None;
        }
        let cached = self.library.thumbs.get(id, px);
        let key = (id.to_string(), px);
        let new_request = cached.is_none()
            && !self.library.thumbs.pending.contains(&key)
            && !self.library.thumbs.failed.contains(&key);
        if !new_request {
            return cached;
        }
        // 网页版每帧最多发起 3 张新缩略图（360px）：快滚跨过几十张时，其余卡片
        // 本帧保留骨架，渲染结束处会再要一帧继续按可见顺序加载；命中缓存零延迟。
        // 桌面端配额为 usize::MAX，行为与旧版完全一致。
        if !self.library.thumbs.gate.admit(false, THUMB_LOADS_PER_FRAME) {
            return None;
        }
        self.library.thumbs.pending.insert(key);
        self.bg.send(Job::Thumb {
            id: id.to_string(),
            px,
        });
        None
    }

    // ---------- 布局 ----------

    pub fn clip_cover_h(avail_w: f32) -> f32 {
        (avail_w * 0.40).clamp(108.0, 152.0).round()
    }

    pub fn clip_card_height(item: &ItemSummary, avail_w: f32) -> f32 {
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
    pub(crate) fn prepare_scroll_restore(&mut self) {
        let key = (self.space, nav_scroll_key(&self.navigation.nav));
        self.collection.pending_scroll_restore =
            Some(self.collection.scroll_memory.get(&key).copied().unwrap_or(0.0));
    }

    pub(crate) fn sync_layout(&mut self) {        let is_clips = self.space == AppSpace::Clips;
        let window_width = self.viewport_w;
        let sb = self.chrome.sidebar_spring.value.max(0.0);
        // 剪藏的信息栏与图库一样是并排分栏：展开时挤压阅读区，而不是悬浮遮挡。
        let insp = self.chrome.inspector_spring.value.max(0.0);
        let content_w = if is_clips {
            if self.clip_focus_mode {
                0.0
            } else {
                // macOS 收起侧栏时，红绿灯 + 展开钮 + 标题 + 按钮组需要至少 300px 防裁切
                let min_feed = if cfg!(target_os = "macos") && self.chrome.sidebar_collapsed {
                    300.0
                } else {
                    CLIP_FEED_MIN_W
                };
                // 信息栏展开时先压缩列表、再压缩阅读区，避免阅读区跌破可读宽度。
                let max_feed = (window_width - sb - insp - 380.0).max(min_feed);
                self.chrome.clip_feed_w
                    .clamp(min_feed, CLIP_FEED_MAX_W.min(max_feed))
            }
        } else {
            (window_width - sb - insp).max(240.0)
        };
        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };
        let edge = if is_clips { CLIP_CARD_EDGE_GUTTER } else { 0.0 };
        let avail = (content_w - pad_x * 2.0 - edge).max(160.0);
        let mode = if is_clips {
            3u8
        } else {
            match self.navigation.view_mode {
                ViewMode::Waterfall => 0u8,
                ViewMode::Rows => 1u8,
                ViewMode::List => 2u8,
            }
        };
        let gap = GRID_GAP;
        let target_w = self.navigation.tile_scale.clamp(140.0, 360.0);
        let cols = if mode >= 2 {
            1
        } else {
            let ideal = ((avail + gap) / (target_w + gap)).round() as usize;
            let max_by_min_w = ((avail + gap) / (135.0 + gap)).floor().max(1.0) as usize;
            ideal.min(max_by_min_w).clamp(2, 9)
        };
        self.collection.content_w = content_w;
        let banner = self.has_top_banner();
        let sig = (mode, cols, self.collection.items.len(), (avail * 2.0) as u32, banner);
        if sig != self.collection.layout_sig {
            self.collection.layout_sig = sig;
            self.collection.cols = cols;
            self.collection.avail_w = avail;
            self.collection.tile_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(110.0);
            self.rebuild_rows();
            if self.collection.reset_scroll_pending {
                // 直接归零，绝不走 `scroll_to_item(Top)`：首帧 0×0 视口会把
                // Top 算成 Nearest 并留下 -800 的永久偏移（网页 iframe 尤甚）。
                let offset = reset_offset(self.collection.pending_scroll_restore.take());
                self.collection.list_handle.set_offset(offset);
                self.collection.reset_scroll_pending = false;
            }
        }
    }

    pub fn tile_h(&self, s: &ItemSummary) -> f32 {
        let aspect = s.width.max(1) as f32 / s.height.max(1) as f32;
        (self.collection.tile_w / aspect.max(0.06)).round().clamp(84.0, 1200.0)
    }

    pub(crate) fn rebuild_rows(&mut self) {
        let n = self.collection.items.len();
        let gap = GRID_GAP;
        let top_h = TOP_SAFE_H + self.top_banner_extra();
        let mut rows = Vec::new();
        if self.space == AppSpace::Clips {
            rows.push(size(px(self.collection.avail_w), px(self.clips_top_h())));
            for item in self.collection.items.iter() {
                let h = Self::clip_card_height(item, self.collection.avail_w) + CLIP_CARD_GAP;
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
                let row_tile_h = (self.navigation.tile_scale * 0.84).clamp(130.0, 260.0).round();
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
                let mut heights = vec![top_h; cols];
                let mut cards: Vec<CardPos> = Vec::with_capacity(n);
                for (ix, item) in self.collection.items.iter().enumerate() {
                    let mut c = 0usize;
                    for k in 1..cols {
                        if heights[k] < heights[c] {
                            c = k;
                        }
                    }
                    let h = self.tile_h(item);
                    cards.push(CardPos {
                        ix,
                        x: c as f32 * (self.collection.tile_w + gap),
                        y: heights[c],
                        h,
                    });
                    heights[c] += h + gap;
                }
                let total = heights.iter().cloned().fold(top_h, f32::max) + BOTTOM_SAFE_H;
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
    /// 绝不把无选区点击产生的 `sel_popover_pos` 误判为遮挡而秒杀原位视频。
    pub(crate) fn selection_popover_occludes(
        view_mode: ui::reader_pane::ReaderViewMode,
        has_pending_sel: bool,
    ) -> bool {
        view_mode == ui::reader_pane::ReaderViewMode::Clean && has_pending_sel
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
            quiet_dialog: self.quiet_integration.quiet_dialog.is_some(),
            dialog: self.modal.dialog.is_some() || self.video.close_guard_open,
            overlay: self.modal.overlay.is_some(),
            reader: self.reader.is_some(),
            drag: self.interaction.drag_count > 0,
            context_menu: self.navigation.context_menu.is_some(),
            popup: self.navigation.popup.is_some(),
            typography,
            bottom_folder: clip.map(|c| c.bottom_folder_open).unwrap_or(false),
            notices: !self.notices.cards.is_empty(),
            hover_tip,
            selection_popover: clip
                .map(|c| {
                    Self::selection_popover_occludes(c.view_mode, c.pending_sel.is_some())
                        || (c.view_mode == ui::reader_pane::ReaderViewMode::Clean
                            && (c.active_hl_pill_open
                                || c.editing_hl.is_some()
                                || c.peek_hl_id.is_some()))
                })
                .unwrap_or(false),
            image_preview: self.modal.image_preview.is_some(),
            search_panel: self.navigation.search_panel.is_some(),
            archive_confirm: clip.map(|c| c.archive_confirm_open).unwrap_or(false),
            quiet_versions: self.quiet_integration.quiet_versions.is_some(),
            find_bar: clip.is_some_and(|c| c.find.open),
            toc_open: clip.is_some_and(|c| c.toc_open()),
            anno_overlay: clip.is_some_and(|c| {
                c.annotations_open && c.anno_mode == Some(ui::reader_pane::AnnoDrawerMode::Overlay)
            }),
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

        // 单例原位视频裁决：切文章 / 切空间 / 切快照 / 触发遮挡 / 滚出可视区任一成立，
        // 立即卸载原生 WebView 退回 GPUI 高清封面（已缓存 resume_sec 供再次点击续播）。
        let mut video_page = None;
        let mut active_bounds: Option<(f32, f32, f32, f32, f32)> = None;
        let mut video_waiting_paint = false;
        let in_lightbox = self.video.lightbox.is_some();
        if let Some((active_item_id, active_vid)) = self.video.active_video.clone() {
            let still_same_item = self.space == AppSpace::Clips
                && !mode_snapshot
                && item.as_ref().is_some_and(|i| i.id == active_item_id);
            if !still_same_item
                || occluded
                || !crate::snapshot_webview::video_webview_supported()
            {
                self.video.deactivate_video();
                self.video.lightbox = None;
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
                match guard {
                    crate::snapshot_webview::InlineVideoGuard::UnloadOutOfBounds => {
                        if self.video.active_video_autoscroll_pending
                            && let Some(dy) =
                                crate::snapshot_webview::inline_video_reveal_scroll_delta(
                                    v_probe,
                                    s_probe,
                                )
                            && let Some(tv) =
                                self.clip_reader.as_ref().and_then(|c| c.tv_state.clone())
                        {
                            self.video.active_video_autoscroll_pending = false;
                            self.video.active_video_activated_gen = self.video.paint_gen;
                            self.video
                                .video_rect_probe
                                .set(crate::platform::webview::VideoViewportProbe::default());
                            tv.read(cx).list_state().scroll_by(px(dy));
                            tv.update(cx, |_, cx| cx.notify());
                            video_waiting_paint = true;
                            cx.notify();
                        } else {
                            self.video.deactivate_video();
                            self.notify_reader_text_view(cx);
                            cx.notify();
                        }
                    }
                    crate::snapshot_webview::InlineVideoGuard::WaitingFirstPaint => {
                        if self.snapshot_webview.has_video(&active_item_id, &active_vid) {
                            // Zoom only moves the existing player. Keep its document alive
                            // while the destination waits for its first usable bounds.
                            return true;
                        }
                        video_waiting_paint = true;
                    }
                    crate::snapshot_webview::InlineVideoGuard::Visible => {
                        self.video.active_video_autoscroll_pending = false;
                        let autoplay = self.video.active_should_autoplay();
                        let mut fail_reason: Option<String> = None;
                        if let Some(item) = item.as_ref()
                            && let Some(video) = item
                                .effective_videos()
                                .into_iter()
                                .find(|v| v.id == active_vid)
                        {
                            let local_file = crate::ui::reader_video::resolve_playable_video_file(
                                item_dir.as_deref(),
                                item,
                                &video,
                                clip_video.as_ref(),
                            );
                            if let Some(abs_file) = local_file {
                                if background.as_os_str().is_empty()
                                    && let Some(files_root) =
                                        crate::ui::reader_video::files_root_for_video_file(
                                            item_dir.as_deref(),
                                            &abs_file,
                                        )
                                {
                                    background = files_root;
                                }
                                let page = crate::snapshot_webview::video_page_for(
                                    &video.id,
                                    &item.title,
                                    video.poster.as_deref(),
                                    &abs_file,
                                    &background,
                                    autoplay,
                                    self.video.active_video_resume_sec,
                                    video.is_gif,
                                );
                                if page.is_none() {
                                    fail_reason = Some(
                                        crate::i18n::t("本地视频路径不在条目目录内，无法内嵌加载").to_string(),
                                    );
                                }
                                video_page = page;
                            } else if let Some(url) =
                                crate::snapshot_webview::remote_media::online_media_url(&video)
                            {
                                // 在线播放仅中继当前视频直链：挂载点无需本地视频文件，
                                // 但仍以条目目录为协议根，确保封面与路径隔离语义不变。
                                if background.as_os_str().is_empty()
                                    && let Some(dir) = item_dir.as_deref()
                                {
                                    background = dir.join("files");
                                }
                                video_page =
                                    crate::snapshot_webview::remote_media::video_page_for_remote(
                                        &video.id,
                                        &item.title,
                                        video.poster.as_deref(),
                                        &url,
                                        &background,
                                        autoplay,
                                        self.video.active_video_resume_sec,
                                        video.is_gif,
                                    );
                                if video_page.is_none() {
                                    fail_reason = Some(
                                        crate::i18n::t("在线视频直链不可用，请打开原网页或下载到本地").to_string(),
                                    );
                                }
                            }
                        }
                        if let Some(page) = video_page.as_mut() {
                            page.attempt = self.video.active_video_attempt;
                            active_bounds = Some((
                                v_probe.origin.0,
                                v_probe.origin.1,
                                v_probe.size.0,
                                v_probe.size.1,
                                v_probe.scale,
                            ));
                        } else {
                            let reason = fail_reason.unwrap_or_else(|| {
                                crate::i18n::t("未找到本地视频文件，可能已被移动或删除").to_string()
                            });
                            self.video.set_inline_play_error(
                                active_item_id,
                                active_vid,
                                reason,
                            );
                            self.notify_reader_text_view(cx);
                            cx.notify();
                        }
                    }
                }
            }
        }

        let (x, y, w, h, scale) = active_bounds
            .unwrap_or_else(|| self.snapshot_webview.viewport_sink().get());

        // 没有快照且无活跃原位视频 / 未打开阅读器 / 离开剪藏空间：立即销毁子进程。
        let destroy = !(self.space == AppSpace::Clips
            && self.clip_reader.is_some()
            && ((item_article && has_snapshot) || video_page.is_some()));
        let remote_only = video_page.as_ref().is_some_and(|page| page.remote_url.is_some());
        let frame = crate::snapshot_webview::SnapshotFrame {
            mode_snapshot,
            video: video_page,
            occluded,
            release_focus: self.modal.image_preview.is_some(),
            destroy: destroy || (!remote_only && background.as_os_str().is_empty()),
            // 与 files_root 同源：都以正在展示的条目为准，切条目过渡期不会拿
            // 新 item_id 配旧 files_root。
            item_id: item.as_ref().map(|i| i.id.clone()).unwrap_or_default(),
            files_root: background,
            source_url: item.as_ref().and_then(|i| i.source_url.clone()),
            allowed_file: None,
            origin: (x as f64, y as f64),
            size: (w as f64, h as f64),
            scale: if scale > 0.0 { scale } else { 1.0 },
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
            let payload =
                crate::snapshot_webview::annotations_sync_payload(&highlights, is_dark);
            self.snapshot_webview.sync_annotations(&payload);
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
