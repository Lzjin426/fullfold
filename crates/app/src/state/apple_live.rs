//! iCloud 照片实况（Live Photo）预览状态机与纯判定。
//!
//! 预览默认展示静态主图；只有用户点击 Live 标识才进入加载与原位播放。切图、关窗、
//! 失焦或联网闸门关闭时立即回退并作废旧请求。本模块不触盘、不联网，便于跨端单测。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::quiet_gallery::QuietImage;

/// 实况伴生视频缓存子目录（位于 `<library>/.fullfold/cache/apple-photos/live/`），
/// 与高清预览 / 视频共用 512 MB 可删缓存预算。
pub(crate) const APPLE_LIVE_CACHE_DIR: &str = "live";
/// 实况原位播放的独立视频键前缀（与普通 Gallery / Apple 视频互斥）。
pub(crate) const APPLE_LIVE_KEY_PREFIX: &str = "apple-live:";

/// 稳定视频键：同一 localIdentifier 的实况原位播放。
pub(crate) fn apple_live_video_key(local_id: &str) -> String {
    format!("{APPLE_LIVE_KEY_PREFIX}{local_id}")
}

/// 是否属于实况原位播放的独立视频键。
pub(crate) fn is_apple_live_video_key(key: &str) -> bool {
    key.starts_with(APPLE_LIVE_KEY_PREFIX)
}

/// 是否为实况照片图像（视频恒不按实况照片处理）。
pub(crate) fn is_live_photo_image(image: &QuietImage) -> bool {
    image.is_live_photo && !image.is_video
}

/// 网格卡片是否显示左上角 Live 角标：实况照片且未选中（选中时左上角让位勾选圆点）。
pub(crate) fn shows_card_live_badge(image: &QuietImage, selected: bool) -> bool {
    is_live_photo_image(image) && !selected
}

/// 大图预览是否显示 Live 播放入口（仅 Apple 实况照片可导出伴生视频）。
pub(crate) fn shows_preview_live_control(image: &QuietImage) -> bool {
    is_live_photo_image(image) && image.is_apple_photo()
}

/// 大图预览实况播放阶段。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppleLivePhase {
    /// 仅展示静态主图（可缩放），等待点击 Live 图标。
    #[default]
    Idle,
    /// 正在后台导出/下载伴生视频；静态主图继续展示，不阻塞看图。
    Preparing,
    /// 伴生视频已就绪，正在原位播放。
    Playing,
    /// 伴生视频只在 iCloud 云端，当前离线。
    CloudOnly,
    /// 其它导出失败原因。
    Failed(String),
}

/// 后台导出回传的结果（与 bg 通道解耦，便于纯状态机单测）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveOutcome {
    Ready(PathBuf),
    CloudOnly,
    Canceled,
    Failed(String),
}

/// 点击 Live 图标后的动作决策。
#[derive(Clone, Debug)]
pub(crate) enum AppleLiveClick {
    /// 闸门关闭 / 失焦复核中：拦截发起，不改状态、不发联网请求。
    Blocked,
    /// 正在加载或播放：点击即停止并回静态主图（在途请求已置取消）。
    Stopped,
    /// 本地已有缓存：立刻原位播放，不重下。
    PlayCached(PathBuf),
    /// 需要后台导出伴生视频（已进入 `Preparing`）。
    Export {
        generation: u64,
        cancel: Arc<AtomicBool>,
    },
}

/// 后台回包落地结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveReply {
    /// 过期代次 / 资产不匹配 / 非加载态：静默丢弃。
    Ignored,
    /// 闸门关闭或系统取消：已清理加载态，回静态主图。
    Idle,
    /// 视频就绪：进入原位播放。
    Playing(PathBuf),
    CloudOnly,
    Failed(String),
}

/// 实况预览播放状态（随预览当前资产隔离，切图 / 关窗即重置）。
#[derive(Clone, Debug, Default)]
pub(crate) struct AppleLiveState {
    local_id: Option<String>,
    phase: AppleLivePhase,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    playing_path: Option<PathBuf>,
}

impl AppleLiveState {
    pub(crate) fn phase(&self) -> &AppleLivePhase {
        &self.phase
    }

    pub(crate) fn local_id(&self) -> Option<&str> {
        self.local_id.as_deref()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn playing_path(&self) -> Option<&std::path::Path> {
        self.playing_path.as_deref()
    }

    pub(crate) fn is_preparing(&self) -> bool {
        matches!(self.phase, AppleLivePhase::Preparing)
    }

    pub(crate) fn is_playing(&self) -> bool {
        matches!(self.phase, AppleLivePhase::Playing)
    }

    pub(crate) fn is_playing_for(&self, local_id: &str) -> bool {
        self.is_playing() && self.local_id.as_deref() == Some(local_id)
    }

    fn cancel_in_flight(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn advance_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// 点击 Live 图标：按当前阶段、缓存命中与联网闸门推进状态机。
    ///
    /// - 加载中 / 播放中再点：取消并回 `Idle`（调用方同时卸载播放器）；
    /// - 闸门关闭：不发起请求、不改状态；
    /// - 本地缓存存在：直接进入 `Playing`（秒播、不重下）；
    /// - 否则生成新代次与取消开关进入 `Preparing`。
    pub(crate) fn click(
        &mut self,
        local_id: &str,
        cached: Option<PathBuf>,
        gate_open: bool,
    ) -> AppleLiveClick {
        if self
            .local_id
            .as_deref()
            .is_some_and(|active| active != local_id)
        {
            self.reset();
        }
        if self.local_id.as_deref() == Some(local_id)
            && matches!(self.phase, AppleLivePhase::Preparing | AppleLivePhase::Playing)
        {
            self.cancel_in_flight();
            self.advance_generation();
            self.local_id = None;
            self.phase = AppleLivePhase::Idle;
            self.playing_path = None;
            return AppleLiveClick::Stopped;
        }
        if !gate_open {
            return AppleLiveClick::Blocked;
        }
        self.cancel_in_flight();
        let generation = self.advance_generation();
        self.local_id = Some(local_id.to_string());
        if let Some(path) = cached {
            self.phase = AppleLivePhase::Playing;
            self.playing_path = Some(path.clone());
            self.cancel = None;
            return AppleLiveClick::PlayCached(path);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.phase = AppleLivePhase::Preparing;
        self.playing_path = None;
        self.cancel = Some(cancel.clone());
        AppleLiveClick::Export {
            generation,
            cancel,
        }
    }

    /// 落地后台导出结果；仅在代次、资产都匹配且仍处于 `Preparing` 时生效。
    ///
    /// 回包时闸门已关闭（失焦 / 静默复核在途 / 撤回授权）：即使拿到文件也不开播，
    /// 立刻清掉 `Preparing` 回到 `Idle`，绝不卡死转圈。
    pub(crate) fn apply_result(
        &mut self,
        local_id: &str,
        generation: u64,
        outcome: AppleLiveOutcome,
        gate_open: bool,
    ) -> AppleLiveReply {
        if generation != self.generation
            || self.local_id.as_deref() != Some(local_id)
            || !self.is_preparing()
        {
            return AppleLiveReply::Ignored;
        }
        self.cancel = None;
        if !gate_open {
            self.cancel_in_flight();
            self.phase = AppleLivePhase::Idle;
            self.playing_path = None;
            self.local_id = None;
            self.advance_generation();
            return AppleLiveReply::Idle;
        }
        match outcome {
            AppleLiveOutcome::Ready(path) => {
                self.phase = AppleLivePhase::Playing;
                self.playing_path = Some(path.clone());
                AppleLiveReply::Playing(path)
            }
            AppleLiveOutcome::CloudOnly => {
                self.phase = AppleLivePhase::CloudOnly;
                self.playing_path = None;
                AppleLiveReply::CloudOnly
            }
            AppleLiveOutcome::Canceled => {
                self.phase = AppleLivePhase::Idle;
                self.playing_path = None;
                self.local_id = None;
                AppleLiveReply::Idle
            }
            AppleLiveOutcome::Failed(message) => {
                self.phase = AppleLivePhase::Failed(message.clone());
                self.playing_path = None;
                AppleLiveReply::Failed(message)
            }
        }
    }

    /// 闸门关闭 / 已切图 / 关窗时安全丢弃同代加载态，避免界面永久停在转圈。
    pub(crate) fn drop_preparing(&mut self, local_id: &str, generation: u64) -> bool {
        if generation != self.generation
            || self.local_id.as_deref() != Some(local_id)
            || !self.is_preparing()
        {
            return false;
        }
        self.cancel_in_flight();
        self.phase = AppleLivePhase::Idle;
        self.playing_path = None;
        self.local_id = None;
        self.advance_generation();
        true
    }

    /// 原位播放自然结束：回到静态主图，保留缓存供再次点击秒播。
    pub(crate) fn finish_playback(&mut self, local_id: &str) -> bool {
        if !self.is_playing_for(local_id) {
            return false;
        }
        self.cancel_in_flight();
        self.advance_generation();
        self.phase = AppleLivePhase::Idle;
        self.playing_path = None;
        self.local_id = None;
        true
    }

    /// 切图 / 关窗 / 失焦 / 切库：取消在途请求、停止播放并推进代次，迟到回包全部作废。
    pub(crate) fn reset(&mut self) {
        self.cancel_in_flight();
        self.advance_generation();
        self.local_id = None;
        self.phase = AppleLivePhase::Idle;
        self.playing_path = None;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/apple_live_photo_tests.rs"]
mod tests;
