//! iCloud 照片实况（Live Photo）大图预览协调：点击 Live 标识后向 PhotoKit 请求系统
//! `PHLivePhoto`，由原生 `PHLivePhotoView` 在静态图真实显示矩形上原位播放；播完 / 停止 /
//! 切图 / 失焦立即收起视图回到静态主图。

use std::time::Duration;

use fullfold_core::quiet_gallery::QuietImage;

use crate::platform::apple_photos::{AppleLiveLoadOutcome, AppleLiveViewEvent};
use crate::state::apple_live::{
    AppleLiveClick, AppleLiveOutcome, AppleLivePhase, AppleLiveReply, shows_preview_live_control,
};
use crate::*;

/// PhotoKit 系统实况请求超时（含 iCloud 下载）：迟迟不回调时清掉加载态并允许重试。
const APPLE_LIVE_PREPARE_TIMEOUT: Duration = Duration::from_secs(30);
/// 原生实况播放兜底超时：系统未回调 didEnd 或起播失败时避免永久停在 Playing。
const APPLE_LIVE_PLAYBACK_TIMEOUT: Duration = Duration::from_secs(15);

impl AppView {
    /// 当前预览下标对应的 Apple 实况照片（仅 Quiet 来源、非视频、带 localIdentifier）。
    pub(crate) fn apple_live_preview_image(&self, index: usize) -> Option<QuietImage> {
        if self.preview_source() != PreviewSource::Quiet {
            return None;
        }
        let image = self.quiet.flat.get(index)?;
        shows_preview_live_control(image).then(|| image.clone())
    }

    /// 当前预览下标对应的 Apple 实况照片 localIdentifier。
    fn apple_live_current_local_id(&self) -> Option<String> {
        let overlay = self.modal.overlay.as_ref()?;
        if overlay.closing {
            return None;
        }
        self.apple_live_preview_image(overlay.index)
            .map(|image| image.source_id)
    }

    /// 切图 / 关窗 / 切库 / 取消 Apple 任务：取消在途请求、停止原生播放并清空状态。
    pub(crate) fn reset_apple_live_playback(&mut self) {
        self.quiet.apple.live.reset();
        self.apple_live_view.stop();
    }

    /// 窗口失焦 / 静默复核开始：不再继续实况加载或播放。
    pub(crate) fn cancel_apple_live_on_blur(&mut self, cx: &mut Context<Self>) {
        let active = matches!(
            self.quiet.apple.live.phase(),
            AppleLivePhase::Preparing | AppleLivePhase::Playing
        );
        if active {
            self.reset_apple_live_playback();
            cx.notify();
        }
    }

    /// 点击 Live 图标：加载态 / 播放态点击即停止；其余按联网闸门发起系统实况请求。
    pub(crate) fn click_apple_live(&mut self, index: usize, cx: &mut Context<Self>) {
        if self
            .modal
            .overlay
            .as_ref()
            .is_none_or(|overlay| overlay.closing)
        {
            return;
        }
        if !crate::platform::apple_photos::supported() {
            return;
        }
        let Some(image) = self.apple_live_preview_image(index) else {
            return;
        };
        let local_id = image.source_id.clone();
        if self.quiet.apple.live.local_id() != Some(local_id.as_str()) {
            self.reset_apple_live_playback();
        }
        let gate_open = self.apple_preview_allowed(&local_id);
        match self.quiet.apple.live.click(&local_id, gate_open) {
            AppleLiveClick::Blocked => {}
            AppleLiveClick::Stopped => {
                self.apple_live_view.stop();
                cx.notify();
            }
            AppleLiveClick::Request { generation } => {
                // 从任意缩放/平移态点击 Live 都先回到适应窗口，加载期间保持与静态图同源。
                self.overlay_reset_fit();
                let max_dim = image.width.max(image.height).clamp(1024, 4096) as f64;
                let _ = self
                    .apple_live_view
                    .request(&local_id, generation, max_dim);
                self.arm_apple_live_prepare_timeout(local_id, generation, cx);
                cx.notify();
            }
        }
    }

    /// 云端 / 失败提示条上的显式重试：复用同一套点击决策。
    pub(crate) fn retry_apple_live(&mut self, index: usize, cx: &mut Context<Self>) {
        self.click_apple_live(index, cx);
    }

    fn apple_live_image_radius(&self) -> f32 {
        match self.modal.overlay.as_ref().map(|overlay| overlay.mode) {
            Some(PreviewMode::QuickLook) => crate::ui::overlay::QUICKLOOK_IMAGE_RADIUS,
            _ => crate::ui::overlay::DETAIL_IMAGE_RADIUS,
        }
    }

    /// 加载超时兜底：只为发起时的同一代次生效，旧计时回调自动失效。
    fn arm_apple_live_prepare_timeout(
        &self,
        local_id: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(APPLE_LIVE_PREPARE_TIMEOUT)
                .await;
            let _ = this.update(cx, |this, cx| {
                let message = crate::i18n::t("实况加载超时，请重试").to_string();
                if this
                    .quiet
                    .apple
                    .live
                    .fail_preparing(&local_id, generation, message)
                {
                    this.apple_live_view.stop_if_current(&local_id, generation);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 播放兜底超时：系统未回传 didEnd / 起播未成功时收起视图，避免永久停在 Playing。
    fn arm_apple_live_playback_timeout(
        &self,
        local_id: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(APPLE_LIVE_PLAYBACK_TIMEOUT)
                .await;
            let _ = this.update(cx, |this, cx| {
                let message = crate::i18n::t("实况播放超时，请重试").to_string();
                if this
                    .quiet
                    .apple
                    .live
                    .fail_playing(&local_id, generation, message)
                {
                    this.apple_live_view.stop_if_current(&local_id, generation);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn start_apple_live_playback(
        &mut self,
        local_id: &str,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 原位播放入口统一回到适应窗口，保证原生视图与静态图矩形同源且不遮住控件。
        self.overlay_reset_fit();
        let Some(rect) = self.preview_shown_image_rect() else {
            self.quiet.apple.live.fail_playing(
                local_id,
                generation,
                crate::i18n::t("无法定位实况照片").to_string(),
            );
            self.apple_live_view.stop_if_current(local_id, generation);
            cx.notify();
            return;
        };
        let radius = self.apple_live_image_radius();
        let muted = self.settings.video_muted;
        let volume = (self.settings.video_volume.min(100) as f32) / 100.0;
        if !self.apple_live_view.play(
            local_id,
            generation,
            (rect.x, rect.y, rect.w, rect.h),
            radius,
            muted,
            volume,
            window,
        ) {
            crate::logging::line("WARN", "apple-live play failed (native view mount)");
            self.quiet.apple.live.fail_playing(
                local_id,
                generation,
                crate::i18n::t("无法播放实况照片").to_string(),
            );
            self.apple_live_view.stop_if_current(local_id, generation);
        } else {
            self.arm_apple_live_playback_timeout(local_id.to_string(), generation, cx);
        }
        cx.notify();
    }

    /// 注册实况原生宿主事件常驻循环（启动时调用一次）：PhotoKit 结果与播完回传主线程。
    pub(crate) fn spawn_apple_live_view_events(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events = self.apple_live_view.events();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.handle_apple_live_view_event(event, window, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 处理原生实况宿主回传的加载结果与播完事件（GPUI 主线程）。
    pub(crate) fn handle_apple_live_view_event(
        &mut self,
        event: AppleLiveViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AppleLiveViewEvent::Loaded {
                local_id,
                generation,
                outcome,
            } => {
                let allowed = self.apple_requests_allowed()
                    && !self.apple_live_occluded()
                    && self.apple_live_current_local_id().as_deref() == Some(local_id.as_str());
                if !allowed {
                    self.quiet.apple.live.drop_preparing(&local_id, generation);
                    self.apple_live_view.stop_if_current(&local_id, generation);
                    cx.notify();
                    return;
                }
                if matches!(&outcome, AppleLiveLoadOutcome::Ready)
                    && !self.apple_live_viewer_at_fit()
                {
                    self.quiet.apple.live.drop_preparing(&local_id, generation);
                    self.apple_live_view.stop_if_current(&local_id, generation);
                    cx.notify();
                    return;
                }
                let outcome = match outcome {
                    AppleLiveLoadOutcome::Ready => AppleLiveOutcome::Ready,
                    AppleLiveLoadOutcome::CloudOnly => AppleLiveOutcome::CloudOnly,
                    AppleLiveLoadOutcome::Canceled => AppleLiveOutcome::Canceled,
                    AppleLiveLoadOutcome::Failed(message) => AppleLiveOutcome::Failed(message),
                };
                match self
                    .quiet
                    .apple
                    .live
                    .apply_result(&local_id, generation, outcome, true)
                {
                    AppleLiveReply::Ignored => {
                        self.apple_live_view.stop_if_current(&local_id, generation);
                    }
                    AppleLiveReply::Idle
                    | AppleLiveReply::CloudOnly
                    | AppleLiveReply::Failed(_) => {
                        self.apple_live_view.stop_if_current(&local_id, generation);
                        cx.notify();
                    }
                    AppleLiveReply::Playing => {
                        self.start_apple_live_playback(&local_id, generation, window, cx);
                    }
                }
            }
            AppleLiveViewEvent::Ended {
                local_id,
                generation,
            } => {
                if self.quiet.apple.live.finish_playback(&local_id, generation) {
                    self.apple_live_view.stop();
                    cx.notify();
                }
            }
        }
    }

    fn apple_live_occluded(&self) -> bool {
        self.welcome.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.quiet_integration.quiet_dialog.is_some()
            || self.modal.dialog.is_some()
            || self.video.close_guard_open
            || self.navigation.context_menu.is_some()
            || self.navigation.popup.is_some()
            || self.navigation.inspector_popover.is_some()
            || !self.notices.cards.is_empty()
            || self.modal.image_preview.is_some()
            || self.navigation.search_panel.is_some()
            || self.quiet_integration.quiet_versions.is_some()
            || !self.modal.recapture_queue.is_empty()
            || self.interaction.drag_count > 0
            || self.interaction.compare_drag_preview.is_visible()
            || self.interaction.copy_drag_original.is_some()
            || self.interaction.editing.is_some()
            || self.reader.is_some()
    }

    fn apple_live_viewer_at_fit(&self) -> bool {
        let surface = crate::ui::image_viewer::ViewerSurface::Overlay;
        let Some(vp) = self.viewer_viewport(surface) else {
            return false;
        };
        let scale = self.viewer_scale(surface, &vp);
        let pan = self.viewer_pan(surface);
        vp.is_at_fit(scale) && pan.0.abs() < 0.5 && pan.1.abs() < 0.5
    }

    /// 每帧同步原生实况视图：仅在播放阶段显示并贴住静态图真实矩形；缩放 / 切图 / 遮挡立即停播。
    /// 加载阶段同样检查遮挡、切图、闸门与适应态，条件不满足时立刻取消 PhotoKit 请求。
    pub(crate) fn sync_apple_live_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.quiet.apple.live.phase().clone() {
            AppleLivePhase::Preparing => {
                let Some(overlay) = self.modal.overlay.as_ref() else {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                };
                let index = overlay.index;
                let closing = overlay.closing;
                let current_id = self
                    .apple_live_preview_image(index)
                    .map(|image| image.source_id);
                let keep = !closing
                    && current_id.as_deref() == self.quiet.apple.live.local_id()
                    && self.apple_requests_allowed()
                    && !self.apple_live_occluded()
                    && self.apple_live_viewer_at_fit();
                if !keep {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                }
                self.apple_live_view.sync(false, None, 0.0, window);
                false
            }
            AppleLivePhase::Playing => {
                let Some(overlay) = self.modal.overlay.as_ref() else {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                };
                let index = overlay.index;
                let closing = overlay.closing;
                let current_id = self
                    .apple_live_preview_image(index)
                    .map(|image| image.source_id);
                if closing
                    || current_id.as_deref() != self.quiet.apple.live.local_id()
                    || self.apple_live_occluded()
                    || !self.apple_live_viewer_at_fit()
                {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                }
                let Some(rect) = self.preview_shown_image_rect() else {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                };
                let radius = self.apple_live_image_radius();
                self.apple_live_view.sync(
                    true,
                    Some((rect.x, rect.y, rect.w, rect.h)),
                    radius,
                    window,
                );
                false
            }
            AppleLivePhase::Idle | AppleLivePhase::CloudOnly | AppleLivePhase::Failed(_) => {
                self.apple_live_view.sync(false, None, 0.0, window);
                false
            }
        }
    }
}
