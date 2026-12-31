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
                let header = crate::ui::content::list_header_visible(
                    n,
                    ViewMode::List,
                    self.space,
                );
                rows.push(size(
                    px(self.collection.avail_w),
                    px(crate::ui::content::list_header_row_height(top_h, header)),
                ));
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

    /// 原位视频是否必须卸载：切条目 / 原生不支持。浮层/菜单/弹窗由 overlay 层
    /// 覆盖原生表面，不再通过销毁播放器来避让。
    pub(crate) fn inline_video_should_teardown(
        still_same_item: bool,
        webview_supported: bool,
    ) -> bool {
        !still_same_item || !webview_supported
    }

    /// 当前纯净阅读区是否允许立刻自动开播原位视频：只被真正的全窗模态挡住，
    /// 普通浮层/菜单/toast 都在 overlay 表面之上，不阻断自动播放。
    pub(crate) fn can_auto_play_inline_video(&self) -> bool {
        self.space == AppSpace::Clips
            && self.welcome.is_none()
            && self.window_controls.settings_tab.is_none()
            && !self.migration.open
            && self.quiet_integration.quiet_dialog.is_none()
            && self.modal.dialog.is_none()
            && !self.video.close_guard_open
            && self.modal.overlay.is_none()
            && self.reader.is_none()
            && self.interaction.drag_count == 0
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

    /// 把阅读区当前状态推给内嵌快照/原位视频宿主：懒创建、跟随 native surface bounds、
    /// 可见交集裁剪与滚动页面几何下发。所有 GPUI 前景由 overlay 表面绘制，不再
    /// 通过隐藏原生层/矩形挖洞避让浮层。
    pub(crate) fn sync_snapshot_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // 网页演示/Linux 没有内嵌 WebView：不尝试挂载原生表面，阅读器改用
        // 「在浏览器打开离线快照」的温和降级（快照文件仍然被消费，不是死文件）。
        if !crate::snapshot_webview::supported() {
            self.snapshot_webview.destroy();
            return false;
        }
        if self.video.standalone.is_some() {
            let (find_open, find_query) = self
                .clip_reader
                .as_ref()
                .map(|c| (c.find.open, c.find.run.query.clone()))
                .unwrap_or((false, String::new()));
            self.snapshot_webview.sync_find(find_open, &find_query);
            if let Some(clip) = self.clip_reader.as_ref() {
                if let Some(item) = clip.item.as_ref().filter(|item| item.kind == ItemKind::Article) {
                    let is_dark = self.palette.is_dark;
                    let adopt_payload = crate::snapshot_webview::adopt_sync_payload(
                        &item.id,
                        &clip.image_adopt.dests,
                        &clip.image_adopt.statuses,
                        is_dark,
                    );
                    self.snapshot_webview.sync_adopt(&adopt_payload);
                }
            }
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
            .map(|c| {
                c.view_mode == ui::reader_pane::ReaderViewMode::Snapshot && c.snapshot.is_some()
            })
            .unwrap_or(false);
        // 按需校验尚未完成时只保留已有 WebView 实例（clean 态会挂起隐藏），
        // 不加载未验证快照；进入快照后再复用实例加载已校验路径。
        let has_snapshot = clip
            .map(|c| c.snapshot.is_some() || c.snapshot_available)
            .unwrap_or(false);

        // 单例原位视频裁决：切文章 / 切空间 / 切快照 / 平台不支持才卸载；
        // 正文滚动只收敛 native bounds / 隐藏表面，不暂停、不重置、不重载播放器。
        let mut video_page = None;
        let mut bounds: Option<(f32, f32, f32, f32, f32)> = None;
        let mut page_geometry: Option<crate::snapshot_webview::PageGeometry> = None;
        let mut frame_visible = true;
        let mut video_waiting_paint = false;
        let in_lightbox = self.video.lightbox.is_some();
        if let Some((active_item_id, active_vid)) = self.video.active_video.clone() {
            let still_same_item = self.space == AppSpace::Clips
                && !mode_snapshot
                && item.as_ref().is_some_and(|i| i.id == active_item_id);
            if Self::inline_video_should_teardown(
                still_same_item,
                crate::snapshot_webview::video_webview_supported(),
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
                    let visible_rect = match guard {
                        crate::snapshot_webview::InlineVideoGuard::Visible => {
                            self.video.active_video_offscreen = false;
                            if in_lightbox {
                                Some(video_rect)
                            } else {
                                crate::snapshot_webview::inline_video_visible_rect(v_probe, s_probe)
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
                            match visible_rect {
                                Some(vis) => {
                                    bounds = Some((
                                        vis.x,
                                        vis.y,
                                        vis.w,
                                        vis.h,
                                        v_probe.scale,
                                    ));
                                    let hidden_top = if in_lightbox {
                                        0.0
                                    } else {
                                        (vis.y - video_rect.y).max(0.0) as f64
                                    };
                                    page_geometry = Some(crate::snapshot_webview::PageGeometry {
                                        full_w: v_probe.size.0 as f64,
                                        full_h: v_probe.size.1 as f64,
                                        hidden_top,
                                        scale: v_probe.scale,
                                    });
                                    frame_visible = true;
                                }
                                None => {
                                    // 滚出视口：保留播放器与进度，只隐藏 native surface。
                                    bounds = Some((
                                        video_rect.x,
                                        video_rect.y,
                                        video_rect.w,
                                        video_rect.h,
                                        v_probe.scale,
                                    ));
                                    page_geometry = Some(crate::snapshot_webview::PageGeometry {
                                        full_w: v_probe.size.0 as f64,
                                        full_h: v_probe.size.1 as f64,
                                        hidden_top: 0.0,
                                        scale: v_probe.scale,
                                    });
                                    frame_visible = false;
                                }
                            }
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

        let (x, y, w, h, scale) = bounds.unwrap_or_else(|| self.snapshot_webview.viewport_sink().get());

        // 没有快照且无活跃原位视频 / 未打开阅读器 / 离开剪藏空间：立即销毁原生层。
        let destroy = !(self.space == AppSpace::Clips
            && self.clip_reader.is_some()
            && ((item_article && has_snapshot) || video_page.is_some()));
        let frame = crate::snapshot_webview::SnapshotFrame {
            mode_snapshot,
            video: video_page,
            visible: frame_visible,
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
            page: page_geometry,
        };
        // 视频页用恒定暗色舞台底防白块；其余页面跟随应用画布，暗色主题空文档不闪白。
        self.snapshot_webview
            .set_backdrop_color(crate::snapshot_webview::webview_backdrop_rgb(
                frame.video.is_some(),
                self.palette.canvas,
            ));
        self.snapshot_webview
            .set_video_options(self.video_player_options());
        let actions = self.snapshot_webview.sync(&frame);
        if let Some(job) = actions.create {
            let generation = job.generation;
            // 关键：WebView2 创建会泵送消息，必须在 update 之外执行。
            cx.spawn_in(
                window,
                async move |this: gpui_kit::WeakEntity<AppView>,
                            cx: &mut gpui_kit::AsyncWindowContext| {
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
                    let built = crate::snapshot_webview::create(raw, &job);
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
        // 切回「纯净阅读」后界面静止就不再出帧，这里补一次 30 秒后的回收唤醒，
        // 保证隐藏的空闲 WebView 一定会被释放，而不是等下一次交互。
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
        video_waiting_paint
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
