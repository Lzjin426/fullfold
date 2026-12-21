//! iCloud 照片实况（Live Photo）大图预览协调：点击 Live 标识后向 PhotoKit 请求系统
//! `PHLivePhoto`，由原生 `PHLivePhotoView` 在静态图真实显示矩形上原位播放；播完 / 停止 /
//! 切图 / 失焦立即收起视图回到静态主图。

use std::time::Duration;

use fullfold_core::quiet_gallery::QuietImage;

use crate::platform::apple_photos::{AppleLiveLoadOutcome, AppleLiveViewEvent};
use crate::state::apple_live::{
    AppleLiveOutcome, AppleLivePhase, AppleLiveReply, LIVE_PLAYBACK_TIMEOUT,
    live_photo_audio, media_notes_occlude_live, shows_preview_live_control,
};
use crate::*;

/// PhotoKit 系统实况请求超时（含 iCloud 下载）：迟迟不回调时清掉加载态并允许重试。
const APPLE_LIVE_PREPARE_TIMEOUT: Duration = Duration::from_secs(30);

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

    /// 兼容旧调用：统一走实况预览点击入口（外部库 PhotoKit + 主图库本地实况）。
    pub(crate) fn click_apple_live(&mut self, index: usize, cx: &mut Context<Self>) {
        self.click_live_photo(index, cx);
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
    pub(crate) fn arm_apple_live_prepare_timeout(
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

    /// 播放兜底超时：系统/本地 AVPlayer 未回传 Ended 或起播未成功时收起视图，
    /// 转入失败可重试态，避免永久停在 Playing。
    pub(crate) fn arm_apple_live_playback_timeout(
        &self,
        local_id: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(LIVE_PLAYBACK_TIMEOUT)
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
                    this.apple_live_view.local_stop_if_current(&local_id, generation);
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
        // 防御性不变量：本入口只能接续「当前目标、当前代次」已就绪的 Playing 态；
        // 切图 / 关窗 / 重开 / 迟到回包留下的同代残留不得挂载原生视图。
        if !self.quiet.apple.live.is_playing_for_generation(local_id, generation)
            || self.apple_live_current_local_id().as_deref() != Some(local_id)
        {
            self.apple_live_view.stop_if_current(local_id, generation);
            cx.notify();
            return;
        }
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
        let (muted, volume) = live_photo_audio(self.settings.video_muted, self.settings.video_volume);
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
        self.spawn_local_live_view_events(window, cx);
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
            || media_notes_occlude_live(
                self.media_notes.panel_target.is_some(),
                self.media_notes.editor.is_some(),
            )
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

    /// 每帧同步原生实况视图（外部库 PhotoKit + 主图库本地 AVPlayer 共用）：
    /// 仅在播放阶段显示并贴住静态图真实矩形；缩放 / 切图 / 遮挡立即停播。
    /// 加载阶段同样检查遮挡、切图、闸门与适应态，条件不满足时立刻取消请求。
    pub(crate) fn sync_apple_live_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let phase = self.quiet.apple.live.phase().clone();
        match phase {
            AppleLivePhase::Preparing => {
                let Some(overlay) = self.modal.overlay.as_ref() else {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                };
                let index = overlay.index;
                let closing = overlay.closing;
                let target = self.live_preview_target(index);
                let current_key = target.as_ref().map(|target| target.key().to_string());
                let gate_open = target
                    .as_ref()
                    .is_some_and(|target| match target {
                        crate::app::live_photo::LivePreviewTarget::Apple { .. } => {
                            self.apple_requests_allowed()
                        }
                        crate::app::live_photo::LivePreviewTarget::Library { .. } => true,
                    });
                let keep = !closing
                    && current_key.as_deref() == self.quiet.apple.live.local_id()
                    && gate_open
                    && !self.apple_live_occluded()
                    && self.apple_live_viewer_at_fit();
                if !keep {
                    self.reset_apple_live_playback();
                    cx.notify();
                    return true;
                }
                let generation = self.quiet.apple.live.generation();
                match target {
                    Some(crate::app::live_photo::LivePreviewTarget::Library { key, .. }) => {
                        self.start_local_live_playback(&key, generation, window, cx);
                    }
                    _ => {
                        self.apple_live_view.sync(false, None, 0.0, window);
                        self.apple_live_view.local_sync(false, None, 0.0, window);
                    }
                }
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
                let target = self.live_preview_target(index);
                let current_key = target.as_ref().map(|target| target.key().to_string());
                if closing
                    || current_key.as_deref() != self.quiet.apple.live.local_id()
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
                let radius = self.live_photo_image_radius();
                let shape = (rect.x, rect.y, rect.w, rect.h);
                match target {
                    Some(crate::app::live_photo::LivePreviewTarget::Library { key, .. }) => {
                        if !self.apple_live_view.local_is_active() {
                            let generation = self.quiet.apple.live.generation();
                            if self.quiet.apple.live.finish_playback(&key, generation) {
                                self.apple_live_view.local_stop();
                                cx.notify();
                            }
                            return false;
                        }
                        self.apple_live_view.sync(false, None, 0.0, window);
                        self.apple_live_view
                            .local_sync(true, Some(shape), radius, window);
                    }
                    Some(crate::app::live_photo::LivePreviewTarget::Apple { .. }) => {
                        self.apple_live_view.local_sync(false, None, 0.0, window);
                        self.apple_live_view
                            .sync(true, Some(shape), radius, window);
                    }
                    None => {
                        self.reset_apple_live_playback();
                        cx.notify();
                        return true;
                    }
                }
                false
            }
            AppleLivePhase::Idle | AppleLivePhase::CloudOnly | AppleLivePhase::Failed(_) => {
                self.apple_live_view.sync(false, None, 0.0, window);
                self.apple_live_view.local_sync(false, None, 0.0, window);
                false
            }
        }
    }
}
