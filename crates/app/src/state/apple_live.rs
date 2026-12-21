//! iCloud 照片实况（Live Photo）预览状态机与纯判定。
//!
//! 预览默认展示静态主图；只有用户点击 Live 标识才进入加载并由系统原生
//! `PHLivePhotoView` 原位播放。切图、关窗、失焦或联网闸门关闭时立即回退并作废旧请求。
//! 本模块不触盘、不联网，便于跨端单测。

use std::time::Duration;

use fullfold_core::{ItemKind, ItemSummary};
use fullfold_core::quiet_gallery::QuietImage;

/// 本地/系统实况播放兜底超时：系统未回调结束或起播失败时避免永久卡在 Playing。
pub(crate) const LIVE_PLAYBACK_TIMEOUT: Duration = Duration::from_secs(15);

/// 实况播放音频参数：与普通视频共用全局静音/音量设置，音量钳制在 0..=1。
pub(crate) fn live_photo_audio(muted: bool, volume_pct: u8) -> (bool, f32) {
    (muted, (volume_pct.min(100) as f32) / 100.0)
}

/// 是否为实况照片图像（视频恒不按实况照片处理）。
pub(crate) fn is_live_photo_image(image: &QuietImage) -> bool {
    image.is_live_photo && !image.is_video
}

/// 网格卡片是否显示左上角 Live 角标：实况照片且未选中（选中时左上角让位勾选圆点）。
pub(crate) fn shows_card_live_badge(image: &QuietImage, selected: bool) -> bool {
    is_live_photo_image(image) && !selected
}

/// 大图预览是否显示 Live 播放入口（仅 Apple 实况照片可请求系统实况播放）。
pub(crate) fn shows_preview_live_control(image: &QuietImage) -> bool {
    is_live_photo_image(image) && image.is_apple_photo()
}

/// 主图库条目是否为实况照片（静态主图 + 伴生短视频，视频条目不参与）。
pub(crate) fn is_library_live_photo(item: &ItemSummary) -> bool {
    item.kind == ItemKind::Image && item.is_live_photo
}

/// 主图库网格卡片是否显示 Live 角标（仅多选态左上角让位勾选圆点，单选仍显示角标）。
pub(crate) fn shows_library_card_live_badge(item: &ItemSummary, multi_selected: bool) -> bool {
    is_library_live_photo(item) && !multi_selected
}

/// 主图库大图预览是否显示 Live 播放入口（非 macOS 仍显示角标，点击不播放）。
pub(crate) fn shows_library_live_control(item: &ItemSummary) -> bool {
    is_library_live_photo(item) && item.live_photo_video.as_deref().is_some_and(|s| !s.trim().is_empty())
}

/// 媒体标注面板或编辑浮卡打开时，原生实况层（PhotoKit / AVPlayerLayer）必须让位。
pub(crate) fn media_notes_occlude_live(panel_open: bool, editor_open: bool) -> bool {
    panel_open || editor_open
}

/// 大图预览实况播放阶段（Apple 外部库与主图库本地实况共用同一状态机）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppleLivePhase {
    /// 仅展示静态主图（可缩放），等待点击 Live 图标。
    #[default]
    Idle,
    /// 正在向 PhotoKit 请求系统实况（含 iCloud 下载）；静态主图继续展示，不阻塞看图。
    Preparing,
    /// 系统实况对象已挂到原生视图，正在原位播放。
    Playing,
    /// 实况资源只在 iCloud 云端，当前离线。
    CloudOnly,
    /// 其它读取/播放失败原因。
    Failed(String),
}

/// PhotoKit 实况请求回传的结果（与平台通道解耦，便于纯状态机单测）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveOutcome {
    Ready,
    CloudOnly,
    Canceled,
    Failed(String),
}

/// 点击 Live 图标后的动作决策。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveClick {
    /// 闸门关闭 / 失焦复核中：拦截发起，不改状态、不发联网请求。
    Blocked,
    /// 正在加载或播放：点击即停止并回静态主图。
    Stopped,
    /// 需要向 PhotoKit 发起系统实况请求（已进入 `Preparing`）。
    Request { generation: u64 },
}

/// PhotoKit 回包落地结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveReply {
    /// 过期代次 / 资产不匹配 / 非加载态：静默丢弃。
    Ignored,
    /// 闸门关闭或系统取消：已清理加载态，回静态主图。
    Idle,
    /// 系统实况已就绪：进入原位播放。
    Playing,
    CloudOnly,
    Failed(String),
}

/// 实况预览播放状态（随预览当前资产隔离，切图 / 关窗即重置）。
#[derive(Clone, Debug, Default)]
pub(crate) struct AppleLiveState {
    local_id: Option<String>,
    phase: AppleLivePhase,
    generation: u64,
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

    pub(crate) fn is_preparing(&self) -> bool {
        matches!(self.phase, AppleLivePhase::Preparing)
    }

    pub(crate) fn is_playing(&self) -> bool {
        matches!(self.phase, AppleLivePhase::Playing)
    }

    pub(crate) fn is_playing_for(&self, local_id: &str) -> bool {
        self.is_playing() && self.local_id.as_deref() == Some(local_id)
    }

    /// 防御性不变量：只有「用户点击产生的同一目标 + 同一代次」的加载态才允许挂载播放。
    pub(crate) fn is_preparing_for(&self, local_id: &str, generation: u64) -> bool {
        self.generation == generation
            && self.local_id.as_deref() == Some(local_id)
            && self.is_preparing()
    }

    /// 防御性不变量：只有「同一目标 + 同一代次」的播放态才允许继续同步原生视图。
    pub(crate) fn is_playing_for_generation(&self, local_id: &str, generation: u64) -> bool {
        self.generation == generation && self.is_playing_for(local_id)
    }

    /// 是否处于加载 / 播放阶段（静态主图阶段恒为 false）。
    pub(crate) fn is_active_phase(&self) -> bool {
        matches!(self.phase, AppleLivePhase::Preparing | AppleLivePhase::Playing)
    }

    fn advance_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// 点击 Live 图标：按当前阶段、联网闸门推进状态机。
    ///
    /// - 加载中 / 播放中再点：回 `Idle`（调用方同时停止原生播放）；
    /// - 闸门关闭：不发起请求、不改状态；
    /// - 否则生成新代次进入 `Preparing`，由宿主向 PhotoKit 请求系统实况。
    pub(crate) fn click(&mut self, local_id: &str, gate_open: bool) -> AppleLiveClick {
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
            self.advance_generation();
            self.local_id = None;
            self.phase = AppleLivePhase::Idle;
            return AppleLiveClick::Stopped;
        }
        if !gate_open {
            return AppleLiveClick::Blocked;
        }
        let generation = self.advance_generation();
        self.local_id = Some(local_id.to_string());
        self.phase = AppleLivePhase::Preparing;
        AppleLiveClick::Request { generation }
    }

    /// 落地 PhotoKit 实况请求结果；仅在代次、资产都匹配且仍处于 `Preparing` 时生效。
    ///
    /// 回包时闸门已关闭（失焦 / 静默复核在途 / 撤回授权）：即使拿到实况也不开播，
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
        if !gate_open {
            self.phase = AppleLivePhase::Idle;
            self.local_id = None;
            self.advance_generation();
            return AppleLiveReply::Idle;
        }
        match outcome {
            AppleLiveOutcome::Ready => {
                self.phase = AppleLivePhase::Playing;
                AppleLiveReply::Playing
            }
            AppleLiveOutcome::CloudOnly => {
                self.phase = AppleLivePhase::CloudOnly;
                AppleLiveReply::CloudOnly
            }
            AppleLiveOutcome::Canceled => {
                self.phase = AppleLivePhase::Idle;
                self.local_id = None;
                AppleLiveReply::Idle
            }
            AppleLiveOutcome::Failed(message) => {
                self.phase = AppleLivePhase::Failed(message.clone());
                AppleLiveReply::Failed(message)
            }
        }
    }

    /// 加载超时（PhotoKit 迟迟不回调）：转失败提示并保留重试入口。
    pub(crate) fn fail_preparing(&mut self, local_id: &str, generation: u64, message: String) -> bool {
        if generation != self.generation
            || self.local_id.as_deref() != Some(local_id)
            || !self.is_preparing()
        {
            return false;
        }
        self.phase = AppleLivePhase::Failed(message);
        true
    }

    /// 原位播放启动失败（原生视图挂载/启动失败/播放超时）：转失败提示，保留重试入口。
    pub(crate) fn fail_playing(&mut self, local_id: &str, generation: u64, message: String) -> bool {
        if generation != self.generation
            || self.local_id.as_deref() != Some(local_id)
            || !self.is_playing()
        {
            return false;
        }
        self.phase = AppleLivePhase::Failed(message);
        true
    }

    /// 闸门关闭 / 已切图 / 关窗时安全丢弃同代加载态，避免界面永久停在转圈。
    pub(crate) fn drop_preparing(&mut self, local_id: &str, generation: u64) -> bool {
        if generation != self.generation
            || self.local_id.as_deref() != Some(local_id)
            || !self.is_preparing()
        {
            return false;
        }
        self.phase = AppleLivePhase::Idle;
        self.local_id = None;
        self.advance_generation();
        true
    }

    /// 原位播放自然结束：回到静态主图，允许再次点击重播。
    pub(crate) fn finish_playback(&mut self, local_id: &str, generation: u64) -> bool {
        if generation != self.generation || !self.is_playing_for(local_id) {
            return false;
        }
        self.advance_generation();
        self.phase = AppleLivePhase::Idle;
        self.local_id = None;
        true
    }

    /// 切图 / 关窗 / 失焦 / 切库 / 取消：推进代次，迟到回包全部作废。
    pub(crate) fn reset(&mut self) {
        self.advance_generation();
        self.local_id = None;
        self.phase = AppleLivePhase::Idle;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/apple_live_photo_tests.rs"]
mod tests;

/// 统一实况预览状态机别名：所有入口（外部库 / 主图库 / 对照窗）共用。
pub(crate) type LivePhotoState = AppleLiveState;
/// 统一实况预览阶段别名。
pub(crate) type LivePhotoPhase = AppleLivePhase;
/// 统一实况回包结果别名。
pub(crate) type LivePhotoOutcome = AppleLiveOutcome;
/// 统一实况点击决策别名。
pub(crate) type LivePhotoClick = AppleLiveClick;
/// 统一实况回包落地结论别名。
pub(crate) type LivePhotoReply = AppleLiveReply;
