//! Main-window coordination.

use crate::*;

impl AppView {
    pub(crate) fn tick_animations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 官网 iframe 离屏休眠：暂停整个动画帧回路（不 pump、不跑弹簧、不再要帧）。
        // 回屏由可见性消息唤醒并补一帧，画面保持最后一帧，不会黑屏。
        #[cfg(target_family = "wasm")]
        if !self.web_demo_visible {
            // 清掉休眠前的补帧标记，避免渲染结束处循环请求帧。
            self.library.thumbs.gate.reset();
            return;
        }
        // 每个渲染帧重置缩略图配额：本帧最多发起 3 张新缩略图，超出记 deferred，
        // 由渲染结束处再要一帧继续按可见顺序加载。
        self.library.thumbs.gate.reset();
        #[cfg(not(target_family = "wasm"))]
        if !self.popout_windows.entries.is_empty() {
            // 用户关掉独立阅读窗后清理登记并释放去重键，允许再次打开同一篇。
            self.prune_reader_popouts(cx);
        }
        self.pump_bg(window, cx);
        self.flush_pending_gallery_locate(window, cx);
        // 从后台切回：轻量核对当前关联文章是否有新版本（不做全库扫描）。
        // 双向同步关闭时不再触发任何 Quiet 核对。
        if crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED {
            self.check_quiet_on_focus(window, cx);
        }

        let now = Instant::now();
        // 弹簧动画用夹紧后的 dt，避免后台恢复时一次跳太远；性能打点记录未夹紧的真实帧间隔。
        let raw_dt = (now - self.presentation.last_frame).as_secs_f32();
        let dt = raw_dt.clamp(0.0, 0.05);
        self.presentation.last_frame = now;
        let mut active = false;

        // 窗口尺寸变化后冻结帧会拉伸错位：立即退役，改用单层降级遮罩。
        if let Some(backdrop) = &self.quicklook_backdrop {
            let stale = (backdrop.viewport_w - self.viewport_w).abs() >= 1.0
                || (backdrop.viewport_h - self.viewport_h).abs() >= 1.0;
            if stale {
                self.clear_quicklook_backdrop();
                active = true;
            }
        }

        if !cx.has_active_drag() {
            self.interaction.drag_count = 0;
            // 鼠标抬起事件丢失（如切窗/系统吞事件）时兜底清掉越界拖出状态。
            if self.interaction.drag_out.take().is_some() {
                self.interaction.compare_drag_preview = Default::default();
            }
        }

        active |= self.advance_compare_drag(now, window, cx);
        let desired = self
            .chrome
            .inspector_state
            .target_width()
            .min(self.inspector_limit());
        self.chrome.inspector_spring.set(desired);
        if cx.reduce_motion() || !crate::motion::ui_motion_enabled() {
            self.chrome
                .sidebar_spring
                .snap(self.chrome.sidebar_spring.target);
            self.chrome.inspector_spring.snap(desired);
        }
        active |= self.chrome.inspector_spring.step(dt);
        if !self.chrome.sidebar_collapsed && !self.clip_focus_mode {
            let width = self.presented_sidebar_width();
            self.chrome.sidebar_spring.set(width);
            if self.chrome.sidebar_spring.value > width || cx.reduce_motion() || !crate::motion::ui_motion_enabled() {
                self.chrome.sidebar_spring.snap(width);
            }
        }
        active |= self.chrome.sidebar_spring.step(dt);
        active |= self.presentation.roll_total.step(dt);

        // 025：悬停意图帧时钟。等待 500ms 期间保持帧推进，到点自动弹出；
        // 相邻切换/关闭由指针事件即时完成，不阻塞主线程。
        self.hover_intent.tick(now);
        if self.hover_intent.pending() {
            active = true;
        }
        // 016：Toast 倒计时与通知卡入场淡入需要帧；静止后自动停帧。
        if self.notices.tick(now) {
            active = true;
        }
        // 剪贴板图片轻浮条：入场淡入/到期收起需要帧；收起后自动停帧。
        if self.clipboard_prompt.tick(now) {
            active = true;
        }
        // 右下角 38px 视频下载小球（离开防抖 / 全部完成 3.2s 淡出 / 跨页轻提示倒计时）。
        if self.video.orb.tick(now) {
            active = true;
        }
        // 更新安装 / 重启中：20px 圆徽的白色旋转弧需要持续动画帧。
        if matches!(
            self.updates.status,
            update::State::Installing { .. } | update::State::Restarting { .. }
        ) {
            active = true;
        }
        // 正文图片宽度松手后百分比轻提示淡出：到期回收，未到期维持帧回路。
        if let Some(clip) = &mut self.clip_reader {
            if let Some(hint) = &clip.image_width_hint {
                if now >= hint.until {
                    clip.image_width_hint = None;
                } else {
                    active = true;
                }
            }
            if !clip.toc_anim.done(now) {
                active = true;
            }
            if !clip.anno_drawer_anim.done(now) {
                active = true;
            }
        }

        if !self.translation.sel.anim.done(now) {
            active = true;
        }
        // 搜索输入去抖（~160ms）：连续击键只在停顿时发一次查询。
        if let Some(at) = self.navigation.search_debounce_at {
            if at.elapsed() >= Duration::from_millis(SEARCH_DEBOUNCE_MS) {
                self.navigation.search_debounce_at = None;
                if self.navigation.search_text != self.navigation.last_query_text {
                    self.request_query(true);
                }
            } else {
                active = true;
            }
        }
        // Ctrl+K 面板：入场/收场弹簧与输入去抖。
        if self.tick_search_panel(dt, cx) {
            active = true;
        }

        // 搜索历史防抖（停顿 450ms 记录一次历史，避免击键污染）
        if let Some(dirty_at) = self.navigation.search_dirty_at {
            if dirty_at.elapsed() >= Duration::from_millis(450) {
                self.navigation.search_dirty_at = None;
                self.hist_push();
            } else {
                active = true;
            }
        }

        let mut dialog_closed = false;
        if let Some(d) = &mut self.modal.dialog {
            active |= d.anim.step(dt);
            if d.closing && d.anim.value < 0.02 {
                self.modal.dialog = None;
                dialog_closed = true;
            }
        }
        // 确认弹窗的焦点在弹窗壳上；关掉后把键盘焦点还给网格，避免后续快捷键失灵。
        if dialog_closed {
            self.modal.return_focus.take().unwrap_or_else(|| self.grid_focus.clone()).focus(window, cx);
        }
        let mut welcome_closed = false;
        if let Some(w) = &mut self.welcome {
            active |= w.anim.step(dt);
            if w.closing && w.anim.value < 0.02 {
                self.welcome = None;
                welcome_closed = true;
            }
        }
        if welcome_closed {
            self.grid_focus.focus(window, cx);
        }

        let mut done = Vec::new();
        for (k, (v, t)) in self.presentation.hover.iter_mut() {
            *v = approach(*v, *t, dt, HOVER_MS);
            if (*v - *t).abs() > 0.002 {
                active = true;
            } else if *t == 0.0 {
                done.push(k.clone());
            }
        }
        for k in done {
            self.presentation.hover.remove(&k);
        }

        // Quiet 仓库行微动效：逐行悬停补间与一次性入场都以当前时间为唯一来源，
        // 未播完持续要帧；悬停回落到 0 的行当场回收，入场播完即清。
        if self.presentation.quiet_motion_hold.hover.is_none()
            && !self.presentation.quiet_hover_tweens.is_empty()
        {
            let mut idle_keys = Vec::new();
            for (k, tw) in self.presentation.quiet_hover_tweens.iter() {
                if !tw.done(now) {
                    active = true;
                } else if tw.value(now) <= 0.001 {
                    idle_keys.push(k.clone());
                }
            }
            for k in idle_keys {
                self.presentation.quiet_hover_tweens.remove(&k);
            }
        }
        if self.presentation.quiet_motion_hold.enter.is_none() {
            let mut enter_done = false;
            if let Some((_, tw)) = &self.presentation.quiet_enter {
                if tw.done(now) {
                    enter_done = true;
                } else {
                    active = true;
                }
            }
            if enter_done {
                self.presentation.quiet_enter = None;
            }
        }

        if !self.presentation.thumb_fade.is_empty() {
            let mut finished = Vec::new();
            for (id, p) in self.presentation.thumb_fade.iter_mut() {
                *p = (*p + dt / (FADE_IN_MS / 1000.0)).min(1.0);
                active = true;
                if *p >= 1.0 {
                    finished.push(id.clone());
                }
            }
            for id in finished {
                self.presentation.thumb_fade.remove(&id);
                self.presentation.thumb_faded.insert(id);
            }
        }

        // M3c 冲突卡差异展开/收起与解决后卡片退场补间：未播完持续要帧。
        #[cfg(not(target_family = "wasm"))]
        if self.cloud_sync.tick_cloud_conflict(now) {
            active = true;
        }
        if !self.presentation.view_fade.done(now) {
            active = true;
        }
        if !self.presentation.space_slide.done(now) {
            active = true;
        }
        if !self.presentation.reader_seg_slide.done(now) {
            active = true;
        }
        if !self.presentation.export_target_slide.done(now)
            || !self.presentation.filter_sort_slide.done(now)
        {
            active = true;
        }
        if !self.presentation.settings_theme_slide.done(now)
            || !self.presentation.settings_space_slide.done(now)
            || !self.presentation.settings_lh_slide.done(now)
            || !self.presentation.settings_rw_slide.done(now)
            || !self.presentation.settings_font_slide.done(now)
            || !self.presentation.settings_proxy_slide.done(now)
        {
            active = true;
        }
        if self.navigation.popup.is_some() {
            if !self.navigation.popup_anim.done(now) {
                active = true;
            } else if self.navigation.popup_anim.value(now) <= 0.001 {
                self.navigation.popup = None;
            }
        }
        if self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .is_some_and(|q| !q.target_ribbon_done(now))
        {
            active = true;
        }
        if self
            .navigation
            .inline_folder
            .as_ref()
            .is_some_and(|f| !f.anim.done(now))
        {
            active = true;
        }
        if self
            .navigation
            .inspector_popover
            .as_ref()
            .is_some_and(|p| !p.anim_done(now))
        {
            active = true;
        }
        if self
            .navigation
            .icon_picker
            .as_ref()
            .is_some_and(|p| !p.anim.done(now) || !p.tab_anim.done(now))
        {
            active = true;
        }
        let mut overlay_closed_at = None;
        let mut retired_preview_paths: Vec<PathBuf> = Vec::new();
        let mut clear_prev_pin = false;
        let reduce_overlay_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        if let Some(ov) = &mut self.modal.overlay {
            // 旧图纹理严格保留到 97ms 淡出补间完成，随后才退役并发送释放。
            if ov.prev_asset.as_ref().is_some_and(|(_, tw)| tw.done(now)) {
                if let Some((path, _)) = ov.prev_asset.take() {
                    retired_preview_paths.push(path);
                }
                clear_prev_pin = true;
            }
            if ov.closing && reduce_overlay_motion {
                // 减弱动效：关闭不等待 137ms 不可见动画，立刻移除并安全释放预览资源。
                if let Some((path, _)) = ov.prev_asset.take() {
                    retired_preview_paths.push(path);
                }
                clear_prev_pin = true;
                active = true;
                overlay_closed_at = Some(ov.index);
            } else if !ov.anim.done(now)
                || !ov.switch_x.done(now)
                || !ov.switch_alpha.done(now)
                || ov.prev_asset.is_some()
            {
                active = true;
            } else if ov.closing {
                overlay_closed_at = Some(ov.index);
            }
        }
        if self.modal.overlay.is_none() {
            clear_prev_pin = true;
        }
        if clear_prev_pin {
            self.hold_preview_prev_texture(None, cx);
        }
        for path in retired_preview_paths {
            self.retire_preview_texture(path, cx);
        }
        if let Some(idx) = overlay_closed_at {
            let source = self.modal.overlay.as_ref().map(|ov| ov.source);
            self.modal.overlay = None;
            self.clear_quicklook_backdrop();
            self.hold_preview_prev_texture(None, cx);
            // 覆盖层彻底关闭：主图钉住必须归还普通 LRU，避免 Quiet 预览永久占坑。
            self.unpin_preview_visible(cx);
            // Quiet 预览资源属于只读仓库缓存，不按主图库 item 下标释放。
            if source != Some(PreviewSource::Quiet) {
                self.release_preview_image(idx);
            }
        }
        // 图片灯箱：宿主失效（切文章/切模式/离开 Quiet 图库）后立即作废；关闭走淡出收尾。
        if let Some(st) = &self.modal.image_preview {
            let still_valid = match &st.anchor {
                ImagePreviewAnchor::Reader { item_id, mode } => {
                    self.space == AppSpace::Clips
                        && self
                            .clip_reader
                            .as_ref()
                            .map(|c| {
                                c.view_mode == *mode
                                    && c.item.as_ref().map(|i| &i.id == item_id).unwrap_or(false)
                            })
                            .unwrap_or(false)
                }
                ImagePreviewAnchor::ReaderOverlay { item_id } => {
                    self.reader.as_ref().is_some_and(|rd| &rd.id == item_id)
                }
            };
            if !still_valid {
                self.modal.image_preview = None;
                active = true;
            }
        }
        if let Some(st) = &mut self.modal.image_preview {
            if !st.anim.done(now) {
                active = true;
            } else if st.closing {
                self.modal.image_preview = None;
                #[cfg(feature = "devtools")]
                {
                    self.dev_dirty = true;
                }
            }
        }
        if self.snapshot_preview_focus_pending {
            self.snapshot_preview_focus_pending = false;
            if self.modal.image_preview.is_some() {
                self.grid_focus.focus(window, cx);
            }
        }
        if let Some(rd) = &mut self.reader {
            if !rd.anim.done(now) {
                active = true;
            } else if rd.closing {
                self.reader = None;
            }
        }
        if let Some(im) = &mut self.interaction.import {
            active = true;
            im.progress = approach(im.progress, im.target, dt, 240.0);
        }
        if let Some((_, at)) = &self.interaction.clipboard_hint {
            if at.elapsed() > Duration::from_millis(1600) {
                self.interaction.clipboard_hint = None;
            } else {
                active = true;
            }
        }
        if let Some((_, at)) = &self.interaction.import_hint {
            if at.elapsed() > Duration::from_millis(4500) {
                self.interaction.import_hint = None;
            } else {
                active = true;
            }
        }

        let can_show_skeleton = self.collection.items.is_empty()
            && self.presentation.load_error.is_none()
            && self.lib.is_some();
        active |= self.presentation.loading.tick(now, can_show_skeleton);
        active |= self.presentation.card_exit.step(now);
        active |= self.tick_video_manager_removals(now, cx);
        if let Some((due, clear, generation)) = self.presentation.deferred_query {
            if now >= due {
                self.presentation.deferred_query = None;
                if generation == self.presentation.view_gen {
                    self.request_query(clear);
                }
            }
            active = true;
        }

        // busy 只覆盖「Job 尚未跑完」；消息已到但还没被 pump_bg 消费的瞬间也要出帧，
        // 否则最后一帧 layout 发出的缩略图请求可能永远等不到下一次重绘。
        if self.bg.busy() || self.bg.has_pending_msgs() {
            active = true;
        }

        if self.perf_on {
            println!("FRAME_DT {:.3}", raw_dt * 1000.0);
            self.frame_dts
                .push_back(Duration::from_secs_f32(raw_dt.max(0.0)));
            if self.frame_dts.len() > 240 {
                self.frame_dts.pop_front();
            }
            self.frames_since_report += 1;
            if self.frames_since_report >= 120 {
                let mut ms: Vec<f32> = self
                    .frame_dts
                    .iter()
                    .map(|d| d.as_secs_f32() * 1000.0)
                    .collect();
                ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let avg = ms.iter().sum::<f32>() / ms.len() as f32;
                let p50 = ms[ms.len() / 2];
                let p95 = ms[(ms.len() * 95 / 100).min(ms.len() - 1)];
                let max = ms[ms.len() - 1];
                let over_8 = ms.iter().filter(|v| **v > 8.3).count();
                let over_16 = ms.iter().filter(|v| **v > 16.7).count();
                println!(
                    "FRAME n={} p50={p50:.2}ms p95={p95:.2}ms avg={avg:.2}ms max={max:.2}ms over8.3={over_8} over16.7={over_16}",
                    ms.len()
                );
                self.frame_dts.clear();
                self.frames_since_report = 0;
            }
        }

        // 切空间延迟释放：等新空间 Query 落地且首帧 rows 重建完成后再入队（仍共享的路径跳过）。
        if !self.library.deferred_image_releases.is_empty() {
            if self.collection.layout_sig == (255, 0, 0, 0, false) {
                active = true;
            } else {
                self.flush_deferred_image_releases();
            }
        }
        if !self.library.pending_image_releases.is_empty() {
            let paths = std::mem::take(&mut self.library.pending_image_releases);
            let thumbs_dir = self
                .lib
                .as_ref()
                .map(|lib| crate::state::thumb_cache::thumbs_cache_dir(&lib.root));
            let paths = crate::state::thumb_cache::filter_gallery_shared_release_paths(
                paths,
                &self.library.gallery_protected_paths,
                thumbs_dir.as_deref(),
            );
            let cache = self.library.reader_image_cache.clone();
            cache.update(cx, |cache, cx| {
                for path in paths {
                    cache.release(&Resource::Path(path.into()), window, cx);
                }
            });
        }
        if !self.library.pending_backdrop_releases.is_empty() {
            let retired = std::mem::take(&mut self.library.pending_backdrop_releases);
            let count = retired.len();
            for image in retired {
                cx.drop_image(image, Some(window));
            }
            logging::line(
                "INFO",
                &format!("quicklook backdrop retired {count} image(s)"),
            );
        }

        // 必须在所有浮层/弹窗/菜单/气泡/通知/拖拽状态更新与清零之后再同步内嵌快照：
        // 否则关闭动画最后一帧清零（如 popup/dialog/overlay/reader）且停帧时，
        // WebView 永远收不到 set_visible(true) 而永久白屏。
        active |= self.sync_snapshot_webview(window, cx);
        active |= self.sync_apple_live_view(window, cx);
        self.snapshot_webview.maybe_reap_idle(now);
        self.snapshot_webview.flush_retired_images(window, cx);

        if active {
            window.request_animation_frame();
        }
    }

    /// 窗口从后台回到前台：只核对当前阅读器里的关联文章，不做全库扫描。
    /// 双向同步关闭时 `quiet_focus_sync_due` 恒为 false，绝不发送 `QuietSyncDoc`。
    pub(crate) fn check_quiet_on_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        let was_active = self.quiet_integration.focus_was_active;
        self.quiet_integration.focus_was_active = active;
        let linked_id = self
            .clip_reader
            .as_ref()
            .filter(|clip| {
                clip.item
                    .as_ref()
                    .map(|item| item.quiet_doc.is_some())
                    .unwrap_or(false)
            })
            .map(|clip| clip.id.clone());
        let now = Instant::now();
        let since_last = self
            .quiet_integration
            .last_focus_check
            .map(|last| now.saturating_duration_since(last));
        if !crate::state::quiet_integration::quiet_focus_sync_due(
            crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED,
            active,
            was_active,
            self.quiet_integration.quiet_cli_missing,
            linked_id.is_some(),
            since_last,
        ) {
            return;
        }
        let Some(id) = linked_id else {
            return;
        };
        self.quiet_integration.last_focus_check = Some(now);
        let Some(sync_gen) = self.quiet_integration.begin_auto_sync() else {
            return;
        };
        self.bg.send(crate::bg::Job::QuietSyncDoc {
            id,
            manual: false,
            sync_gen,
        });
        cx.notify();
    }
}
