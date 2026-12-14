//! Detail-view navigation and presentation calculations.

use super::*;

/// 详情顶栏左右安全区：macOS 红绿灯随侧栏收起侵入左侧；Windows 收起检查器后
/// 右上角窗口控制区会盖住详情按钮。macOS 与网页演示的窗口控制在左上角
/// （`controls_on_right == false`），右侧不需要额外避让。返回 `(left_pad, right_pad)`。
pub(crate) fn detail_toolbar_pads(
    is_mac: bool,
    controls_on_right: bool,
    sidebar_w: f32,
    inspector_open: bool,
) -> (f32, f32) {
    let left = if is_mac {
        (crate::MAC_TRAFFIC_LIGHT_SAFE_W - sidebar_w.max(0.0)).max(14.0)
    } else {
        14.0
    };
    let right = if controls_on_right && !inspector_open {
        crate::WINDOW_CONTROLS_W
    } else {
        14.0
    };
    (left, right)
}

/// 空格按下时的目标动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpacePress {
    Ignore,
    CloseQuickLook,
    Open(usize),
}

/// 空格松开后的动作：短按保留快看，长按回图库。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceRelease {
    Ignore,
    Keep,
    Close,
}

/// 空格按下状态机：长按连发/按住期间一律吞掉；快看图片再按关闭、详情图片不响应；
/// 无浮层时优先已选，其次悬停。
pub(crate) fn space_press_action(
    mode: Option<PreviewMode>,
    selected: Option<usize>,
    hovered: Option<usize>,
    len: usize,
    is_held: bool,
    hold_pending: bool,
) -> SpacePress {
    if is_held || hold_pending {
        return SpacePress::Ignore;
    }
    match mode {
        Some(PreviewMode::QuickLook) => SpacePress::CloseQuickLook,
        Some(PreviewMode::Detail) => SpacePress::Ignore,
        None => selected
            .filter(|ix| *ix < len)
            .or_else(|| hovered.filter(|ix| *ix < len))
            .map(SpacePress::Open)
            .unwrap_or(SpacePress::Ignore),
    }
}

/// 空格松开状态机：本次按下打开快看且持续 >=300ms 才关闭。
pub(crate) fn space_release_action(opened_at: Option<Instant>, now: Instant) -> SpaceRelease {
    let Some(started) = opened_at else {
        return SpaceRelease::Ignore;
    };
    if now.saturating_duration_since(started) >= std::time::Duration::from_millis(300) {
        SpaceRelease::Close
    } else {
        SpaceRelease::Keep
    }
}

/// 胶片条窗口：当前项前后各 `radius` 张，当前项始终在窗口内。
pub(crate) fn filmstrip_window(len: usize, current: usize, radius: usize) -> Range<usize> {
    if len == 0 || current >= len {
        return 0..0;
    }
    // 固定窗口张数：靠近首尾时向另一侧补满，切换时胶片条宽度不跳。
    let count = (radius.saturating_mul(2).saturating_add(1)).min(len);
    let start = current.saturating_sub(radius).min(len - count);
    start..start + count
}

/// 胶片条滚轮/触控板累积节流状态：防止触控板轻扫单次翻过数十张。
#[derive(Clone, Debug, Default)]
pub(crate) struct FilmstripScrollState {
    accum: f32,
    latched: bool,
    last_at: Option<web_time::Instant>,
    started: bool,
}

/// 胶片条像素累积阈值与手势冷却（与图片横滑切图同一套惯性防护口径）。
pub(crate) const FILMSTRIP_PIXEL_STEP: f32 = 48.0;
const FILMSTRIP_SILENCE_MS: u64 = 220;

/// 纯函数：把一次 `ScrollEvent` 换算成胶片条切图步进（-1 / +1 / 不切）。
///
/// - 鼠标滚轮 `Lines`：每个离散档位切一张；
/// - 触控板 `Pixels`：按主轴累积到位移阈值，单手势只触发一次，静默 220ms
///   或新的 `Started` 才解锁，惯性尾流不会连续穿透。
pub(crate) fn filmstrip_scroll_step(
    ev: &gpui_kit::ScrollEvent,
    state: &mut FilmstripScrollState,
    now: web_time::Instant,
) -> Option<isize> {
    use gpui_kit::{ScrollDelta, TouchPhase};
    let silent = state.last_at.is_none_or(|last| {
        now.saturating_duration_since(last)
            >= std::time::Duration::from_millis(FILMSTRIP_SILENCE_MS)
    });
    if silent {
        state.accum = 0.0;
        state.latched = false;
        state.started = false;
    }
    state.last_at = Some(now);
    match ev.delta {
        ScrollDelta::Lines(d) => {
            let delta = if d.x.abs() >= d.y.abs() { d.x } else { d.y };
            (delta.abs() > 0.01).then_some(if delta > 0.0 { 1 } else { -1 })
        }
        ScrollDelta::Pixels(d) => {
            let (dx, dy) = (d.x.as_f32(), d.y.as_f32());
            let delta = if dx.abs() >= dy.abs() { dx } else { dy };
            if ev.touch_phase == TouchPhase::Started {
                state.started = true;
                state.accum = 0.0;
                state.latched = false;
            }
            if state.latched || delta.abs() < 0.001 {
                return None;
            }
            state.accum += delta;
            if state.accum.abs() < FILMSTRIP_PIXEL_STEP {
                return None;
            }
            let direction = if state.accum > 0.0 { 1 } else { -1 };
            state.accum = 0.0;
            state.latched = true;
            Some(direction)
        }
    }
}
