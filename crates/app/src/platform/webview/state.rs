//! 原生 WebView 宿主状态：几何探针、滚动可见区、代际裁决与空闲回收（纯平台无关逻辑）。

use std::time::Duration;
use web_time::Instant;

use super::protocol::{trace, VideoPage};

/// 切回「纯净阅读」后，空闲多久彻底释放 WebView。
pub(crate) const IDLE_REAP_AFTER: Duration = Duration::from_secs(30);

/// 活跃原位视频块的每帧几何探针（带渲染帧号 `paint_gen`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct VideoViewportProbe {
    pub origin: (f32, f32),
    pub size: (f32, f32),
    pub scale: f32,
    pub paint_gen: u64,
}

/// 阅读正文滚动容器的每帧几何探针（带渲染帧号 `paint_gen`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct ScrollViewportProbe {
    pub origin: (f32, f32),
    pub size: (f32, f32),
    pub scale: f32,
    pub paint_gen: u64,
}

/// 逻辑像素矩形（窗口绝对坐标）。
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LogicalRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn is_valid(self) -> bool {
        self.w > 0.5 && self.h > 0.5 && self.x.is_finite() && self.y.is_finite()
    }
}

/// 两个矩形交集；无正面积交集返回 `None`。
#[doc(hidden)]
pub fn intersect_logical_rects(a: LogicalRect, b: LogicalRect) -> Option<LogicalRect> {
    if !a.is_valid() || !b.is_valid() {
        return None;
    }
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    (right - left > 0.01 && bottom - top > 0.01).then(|| LogicalRect::new(left, top, right - left, bottom - top))
}

/// 原位视频块的视口裁决：保留播放状态，只在需要时隐藏原生层（不改窗口裁剪区）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum InlineVideoGuard {
    /// 刚刚激活，等待首帧 canvas 探针上报真实位置。
    WaitingFirstPaint,
    /// 视频块与滚动视口有正面积交集：允许显示（部分露出由 native surface bounds 收敛）。
    Visible,
    /// 未绘制（已滚出虚拟列表）或完全离开滚动视口：隐藏 native surface 但保留播放器实例与进度。
    Offscreen,
}

/// 原位视频块与阅读滚动视口的交集矩形（绝对逻辑坐标）；即 native surface 的可见 bounds。
#[doc(hidden)]
pub fn inline_video_visible_rect(
    video: VideoViewportProbe,
    scroll: ScrollViewportProbe,
) -> Option<LogicalRect> {
    if video.size.0 < 2.0
        || video.size.1 < 2.0
        || scroll.size.0 < 2.0
        || scroll.size.1 < 2.0
    {
        return None;
    }
    intersect_logical_rects(
        LogicalRect::new(video.origin.0, video.origin.1, video.size.0, video.size.1),
        LogicalRect::new(scroll.origin.0, scroll.origin.1, scroll.size.0, scroll.size.1),
    )
}

/// 纯函数裁决原位视频块是否可继续显示原生 WebView。
///
/// 滚动导致部分越界不再卸载播放器：只要与滚动视口仍有交集就保持 Visible，由宿主把
/// native surface bounds 收敛到交集；完全滚出视口 / 本帧未绘制则进入 Offscreen。
#[doc(hidden)]
pub fn evaluate_inline_video_guard(
    video: VideoViewportProbe,
    scroll: ScrollViewportProbe,
    activated_gen: u64,
    current_gen: u64,
) -> InlineVideoGuard {
    if video.paint_gen <= activated_gen {
        if current_gen >= activated_gen.saturating_add(3) {
            return InlineVideoGuard::Offscreen;
        }
        return InlineVideoGuard::WaitingFirstPaint;
    }
    if scroll.paint_gen > video.paint_gen {
        return InlineVideoGuard::Offscreen;
    }
    if inline_video_visible_rect(video, scroll).is_some() {
        InlineVideoGuard::Visible
    } else {
        InlineVideoGuard::Offscreen
    }
}

/// 本帧 `paint` 阶段判断是否必须补一帧，让下一次 `sync_snapshot_webview` 落位最新 native bounds。
#[doc(hidden)]
pub fn inline_video_needs_followup_frame(
    prev_scroll: ScrollViewportProbe,
    next_scroll: ScrollViewportProbe,
    video: VideoViewportProbe,
    synced_video: VideoViewportProbe,
    video_offscreen: bool,
    current_gen: u64,
) -> bool {
    if prev_scroll.origin != next_scroll.origin
        || prev_scroll.size != next_scroll.size
        || prev_scroll.scale != next_scroll.scale
        || prev_scroll.paint_gen == 0
    {
        return true;
    }
    let geometry_changed = video.origin != synced_video.origin
        || video.size != synced_video.size
        || video.scale != synced_video.scale;
    if geometry_changed {
        return true;
    }
    if video_offscreen {
        return video.paint_gen != synced_video.paint_gen
            && inline_video_visible_rect(video, next_scroll).is_some();
    }
    video.paint_gen < current_gen
}

/// 顶栏纯图标按钮的悬停气泡是否应当渲染。
#[doc(hidden)]
pub fn should_render_reader_hover_tip(
    _mode_snapshot: bool,
    typography_open: bool,
    popup_open: bool,
) -> bool {
    !typography_open && !popup_open
}

/// 空闲回收：隐藏满 `IDLE_REAP_AFTER` 就释放。
#[doc(hidden)]
pub fn idle_expired(idle_since: Instant, now: Instant) -> bool {
    now.duration_since(idle_since) >= IDLE_REAP_AFTER
}

/// `SnapshotHost::sync` 返回给 `AppView` 的同步动作。
#[derive(Default)]
#[doc(hidden)]
pub struct SyncActions {
    /// 需要异步创建 WebView。
    pub create: Option<super::CreateJob>,
}

/// `install` 的代际裁决结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum InstallVerdict {
    /// 代际一致、文章一致：可以挂回。
    Accept,
    /// 旧任务晚到（期间已挂起/换文章/销毁）：丢弃，不改当前状态。
    Stale,
    /// 当前代际但这篇文章已经不在：丢弃并把状态复位。
    Abandoned,
}

/// 纯函数裁决：避免为过期任务破坏更新一轮的状态。
#[doc(hidden)]
pub fn install_verdict(
    generation: u64,
    current: u64,
    mounted_item: Option<&str>,
    item_id: &str,
) -> InstallVerdict {
    if generation != current {
        InstallVerdict::Stale
    } else if mounted_item != Some(item_id) {
        InstallVerdict::Abandoned
    } else {
        InstallVerdict::Accept
    }
}

/// 仅当条目/挂载视频身份真的变化时才需要 `live.load` 整页重载。
///
/// `resume_ms` 只在首次加载页面时用于定位；播放中进度回传更新 `resume_sec` 不应触发重载。
#[doc(hidden)]
pub fn video_mount_changed(
    mounted_item: Option<&str>,
    mounted_video: Option<&VideoPage>,
    mounted_source_url: Option<&str>,
    frame_item: &str,
    frame_video: Option<&VideoPage>,
    frame_source_url: Option<&str>,
) -> bool {
    if mounted_item != Some(frame_item) || mounted_source_url != frame_source_url {
        return true;
    }
    match (mounted_video, frame_video) {
        (None, None) => false,
        (Some(a), Some(b)) => !(a == b
            || (a.video_id == b.video_id
                && a.file == b.file
                && a.poster == b.poster
                && a.title == b.title
                && a.autoplay == b.autoplay
                && a.is_gif == b.is_gif
                && a.native_controls == b.native_controls)),
        _ => true,
    }
}

/// 绝对逻辑 `(origin, size)` → 物理像素 `(x, y, w, h)`；四边各自吸附避免 1px 错位。
pub fn physical_rect(rect: (f64, f64, f64, f64), scale: f32) -> (i32, i32, u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    let left = (rect.0 * scale).round() as i32;
    let top = (rect.1 * scale).round() as i32;
    let right = ((rect.0 + rect.2.max(0.0)) * scale).round() as i32;
    let bottom = ((rect.1 + rect.3.max(0.0)) * scale).round() as i32;
    (
        left,
        top,
        (right - left).max(0) as u32,
        (bottom - top).max(0) as u32,
    )
}

/// 原生层失败时记录诊断。
pub(crate) fn note_apply_failure(message: impl AsRef<str>) {
    trace(message);
}

/// 原生窗口层指针事件种类（用于越界/捕获路由裁决）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum PointerKind {
    Move,
    Down,
    Up,
    Scroll,
    Exit,
}

/// 一次指针事件是否转发给原生 WebView，以及是否按边界夹紧坐标/更新本地捕获。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct PointerDecision {
    pub forward: bool,
    pub clamp: bool,
    /// `Some(true)` 进入拖拽捕获，`Some(false)` 释放捕获。
    pub set_capture: Option<bool>,
}

/// 纯函数指针路由保护：
/// - 可见性/尺寸无效、点在 native bounds 外时绝不把事件夹紧投给 WebView；
/// - 仅有已建立的本地捕获才允许拖拽过程（Move/Up）越界并夹紧；
/// - 越界 MouseDown/Scroll（包括 stale capture 遗留）一律忽略并释放捕获。
#[doc(hidden)]
pub fn native_pointer_decision(
    point: (f32, f32),
    bounds: LogicalRect,
    visible: bool,
    local_capture: bool,
    kind: PointerKind,
) -> PointerDecision {
    if !visible || !bounds.is_valid() || !point.0.is_finite() || !point.1.is_finite() {
        return PointerDecision {
            forward: false,
            clamp: false,
            set_capture: (kind == PointerKind::Up || kind == PointerKind::Down)
                .then_some(false),
        };
    }
    let inside = point.0 >= bounds.x
        && point.0 < bounds.x + bounds.w
        && point.1 >= bounds.y
        && point.1 < bounds.y + bounds.h;
    if inside {
        let set_capture = match kind {
            PointerKind::Down => Some(true),
            PointerKind::Up => Some(false),
            _ => None,
        };
        return PointerDecision {
            forward: kind != PointerKind::Exit,
            clamp: false,
            set_capture,
        };
    }
    let allow_drag = local_capture && matches!(kind, PointerKind::Move | PointerKind::Up);
    if allow_drag {
        return PointerDecision {
            forward: true,
            clamp: true,
            set_capture: (kind == PointerKind::Up).then_some(false),
        };
    }
    PointerDecision {
        forward: false,
        clamp: false,
        set_capture: (local_capture
            && matches!(kind, PointerKind::Down | PointerKind::Up | PointerKind::Scroll))
            .then_some(false),
    }
}
