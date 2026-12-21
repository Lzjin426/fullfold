//! 统一实况照片（Live Photo）预览协调：主图库本地「静态图 + 伴生 MOV」与
//! iCloud 外部库共用同一状态机、Live 按钮 / 提示层与几何矩形。
//!
//! - macOS：主图库本地实况走原生 AVPlayer 层原位播放，iCloud 外部库沿用 PhotoKit；
//! - Windows / Linux：只保留静态主图 + Live 角标，点击不播放、不崩溃。

use std::path::PathBuf;

use fullfold_core::ItemSummary;
use gpui_kit::Window;

use crate::platform::apple_photos::AppleLiveLoadOutcome;
use crate::platform::live_photo::{self, LocalLiveViewEvent};
use crate::state::apple_live::{
    AppleLiveClick, AppleLivePhase, AppleLiveReply, live_photo_audio, shows_library_live_control,
    shows_preview_live_control,
};
use crate::*;

/// 当前预览项对应的实况播放目标。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LivePreviewTarget {
    /// iCloud 外部库实况（PhotoKit 原生 `PHLivePhotoView`）。
    Apple { local_id: String, max_dim: f64 },
    /// 主图库本地实况（静态图 + 伴生短视频）。
    Library { key: String, video_path: Option<PathBuf> },
}

impl LivePreviewTarget {
    /// 状态机使用的稳定目标键（Apple 保持原始 localIdentifier；本地图库用 `item:<id>`）。
    pub(crate) fn key(&self) -> &str {
        match self {
            LivePreviewTarget::Apple { local_id, .. } => local_id.as_str(),
            LivePreviewTarget::Library { key, .. } => key.as_str(),
        }
    }

    pub(crate) fn is_local(&self) -> bool {
        matches!(self, LivePreviewTarget::Library { .. })
    }
}

impl AppView {
    /// 当前预览下标对应的实况目标（外部库 Apple 实况或主图库本地实况）。
    pub(crate) fn live_preview_target(&self, index: usize) -> Option<LivePreviewTarget> {
        if self.preview_source() == PreviewSource::Quiet {
            let image = self.quiet.flat.get(index)?;
            if !shows_preview_live_control(image) {
                return None;
            }
            let max_dim = image.width.max(image.height).clamp(1024, 4096) as f64;
            return Some(LivePreviewTarget::Apple {
                local_id: image.source_id.clone(),
                max_dim,
            });
        }
        let item = self.collection.items.get(index)?;
        if !shows_library_live_control(item) {
            return None;
        }
        Some(LivePreviewTarget::Library {
            key: format!("item:{}", item.id),
            video_path: Some(self.live_photo_video_path(item)?),
        })
    }

    /// 主图库实况伴生视频绝对路径（相对条目目录的 `live_photo_video`）。
    pub(crate) fn live_photo_video_path(&self, item: &ItemSummary) -> Option<PathBuf> {
        let rel = item
            .live_photo_video
            .as_deref()
            .map(str::trim)
            .filter(|rel| !rel.is_empty())?;
        let dir = self.library_item_dir(item)?;
        Some(dir.join(rel))
    }

    /// 当前覆盖层 preview 的实况目标（关闭动画中返回 None）。
    pub(crate) fn current_live_preview_target(&self) -> Option<LivePreviewTarget> {
        let overlay = self.modal.overlay.as_ref()?;
        if overlay.closing {
            return None;
        }
        self.live_preview_target(overlay.index)
    }

    /// 当前平台是否支持播放实况（非 macOS 仅静态主图 + Live 角标，点击不播放）。
    pub(crate) fn live_photo_supported(&self) -> bool {
        live_photo::supported()
    }

    fn live_photo_gate_open(&self, target: &LivePreviewTarget) -> bool {
        match target {
            LivePreviewTarget::Apple { .. } => self.apple_requests_allowed(),
            LivePreviewTarget::Library { .. } => true,
        }
    }

    pub(crate) fn live_photo_image_radius(&self) -> f32 {
        match self.modal.overlay.as_ref().map(|overlay| overlay.mode) {
            Some(PreviewMode::QuickLook) => crate::ui::overlay::QUICKLOOK_IMAGE_RADIUS,
            _ => crate::ui::overlay::DETAIL_IMAGE_RADIUS,
        }
    }

    /// 点击 Live 标识（所有入口统一入口）：加载中/播放中再点停止；否则按平台能力发起播放。
    pub(crate) fn click_live_photo(&mut self, index: usize, cx: &mut Context<Self>) {
        if self
            .modal
            .overlay
            .as_ref()
            .is_none_or(|overlay| overlay.closing)
        {
            return;
        }
        let Some(target) = self.live_preview_target(index) else {
            return;
        };
        let key = target.key().to_string();
        let phase = self.quiet.apple.live.phase().clone();
        if self.quiet.apple.live.local_id() != Some(key.as_str())
            && matches!(phase, AppleLivePhase::Preparing | AppleLivePhase::Playing)
        {
            self.reset_apple_live_playback();
        }
        // 非 macOS：保留静态主图与 Live 角标，点击不播放、不崩溃，但给出明确提示。
        if !self.live_photo_supported() {
            if let AppleLiveClick::Request { generation } =
                self.quiet.apple.live.click(&key, true)
            {
                let message = crate::i18n::t("当前平台不支持实况照片播放").to_string();
                let _ = self.quiet.apple.live.apply_result(
                    &key,
                    generation,
                    crate::state::apple_live::AppleLiveOutcome::Failed(message),
                    true,
                );
            }
            cx.notify();
            return;
        }
        let gate_open = self.live_photo_gate_open(&target);
        match self.quiet.apple.live.click(&key, gate_open) {
            AppleLiveClick::Blocked => {}
            AppleLiveClick::Stopped => {
                if target.is_local() {
                    self.apple_live_view.local_stop();
                } else {
                    self.apple_live_view.stop();
                }
                cx.notify();
            }
            AppleLiveClick::Request { generation } => match &target {
                LivePreviewTarget::Apple { local_id, max_dim } => {
                    // 从任意缩放/平移态点击 Live 都先回到适应窗口，加载期间保持与静态图同源。
                    self.overlay_reset_fit();
                    let _ = self
                        .apple_live_view
                        .request(local_id, generation, *max_dim);
                    self.arm_apple_live_prepare_timeout(local_id.clone(), generation, cx);
                    cx.notify();
                }
                LivePreviewTarget::Library { key, video_path } => {
                    self.overlay_reset_fit();
                    let available = video_path.as_deref().is_some_and(|path| path.is_file());
                    if !available {
                        let message = crate::i18n::t("实况伴生视频缺失").to_string();
                        let _ = self.quiet.apple.live.apply_result(
                            key,
                            generation,
                            crate::state::apple_live::AppleLiveOutcome::Failed(message),
                            true,
                        );
                        self.apple_live_view.local_stop();
                    }
                    cx.notify();
                }
            },
        }
    }

    /// 准备阶段进入本地实况播放：在静态图真实显示矩形上挂载原生 AVPlayer 层。
    pub(crate) fn start_local_live_playback(
        &mut self,
        key: &str,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 防御性不变量：只允许由用户点击进入的同目标、同代次 Preparing 态起播；
        // 任何非点击路径（重开 / 切图残留 / 迟到的同代回调）一律不碰原生播放器。
        if !self.quiet.apple.live.is_preparing_for(key, generation) {
            return;
        }
        self.overlay_reset_fit();
        let Some(target) = self.current_live_preview_target() else {
            let _ = self.quiet.apple.live.apply_result(
                key,
                generation,
                crate::state::apple_live::AppleLiveOutcome::Failed(
                    crate::i18n::t("无法定位实况照片").to_string(),
                ),
                true,
            );
            self.apple_live_view.local_stop();
            cx.notify();
            return;
        };
        let LivePreviewTarget::Library { key: target_key, video_path } = target else {
            return;
        };
        if target_key != key {
            return;
        }
        let Some(path) = video_path.filter(|path| path.is_file()) else {
            let message = crate::i18n::t("实况伴生视频缺失").to_string();
            let _ = self.quiet.apple.live.apply_result(
                key,
                generation,
                crate::state::apple_live::AppleLiveOutcome::Failed(message),
                true,
            );
            self.apple_live_view.local_stop();
            cx.notify();
            return;
        };
        let Some(rect) = self.preview_shown_image_rect() else {
            let _ = self.quiet.apple.live.apply_result(
                key,
                generation,
                crate::state::apple_live::AppleLiveOutcome::Failed(
                    crate::i18n::t("无法定位实况照片").to_string(),
                ),
                true,
            );
            self.apple_live_view.local_stop();
            cx.notify();
            return;
        };
        let radius = self.live_photo_image_radius();
        let (muted, volume) = live_photo_audio(self.settings.video_muted, self.settings.video_volume);
        let outcome = self.apple_live_view.local_play(
            key,
            generation,
            &path,
            (rect.x, rect.y, rect.w, rect.h),
            radius,
            muted,
            volume,
            window,
        );
        match outcome {
            Ok(()) => {
                let reply = self.quiet.apple.live.apply_result(
                    key,
                    generation,
                    crate::state::apple_live::AppleLiveOutcome::Ready,
                    true,
                );
                if reply != AppleLiveReply::Playing {
                    self.apple_live_view.local_stop();
                } else {
                    self.arm_apple_live_playback_timeout(key.to_string(), generation, cx);
                }
            }
            Err(message) => {
                crate::logging::line("WARN", "local live play failed (native view mount)");
                let _ = self.quiet.apple.live.apply_result(
                    key,
                    generation,
                    crate::state::apple_live::AppleLiveOutcome::Failed(message),
                    true,
                );
                self.apple_live_view.local_stop();
            }
        }
        cx.notify();
    }

    /// 注册本地实况原生宿主事件循环（与 PhotoKit 事件并列常驻）。
    pub(crate) fn spawn_local_live_view_events(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events = self.apple_live_view.local_events();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this.update_in(cx, |this, _window, cx| {
                    this.handle_local_live_view_event(event, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_local_live_view_event(
        &mut self,
        event: LocalLiveViewEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            LocalLiveViewEvent::Ended { key, generation } => {
                if self.quiet.apple.live.finish_playback(&key, generation) {
                    self.apple_live_view.local_stop();
                    cx.notify();
                }
            }
        }
    }

    /// 本地实况与 Apple 实况统一事件回传：保持 PhotoKit 既有行为不变。
    pub(crate) fn handle_apple_live_payload(
        &mut self,
        event: crate::platform::apple_photos::AppleLiveViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_apple_live_view_event(event, window, cx);
    }
}
