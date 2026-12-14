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

/// 缩放药丸文案：适应模式不再把「相对适配比例的倍率」冒充像素百分比——
/// 基准倍率显示「适应」，手动缩放后显示相对原图的真实像素比；
/// 只有 1:1 模式才显示真实倍率（zoom = 1.0 → 100%）。
pub(crate) fn zoom_label(actual: bool, zoom: f32, fit: f32) -> String {
    if actual {
        format!("{}%", (zoom * 100.0).round().max(1.0) as u32)
    } else if (zoom - 1.0).abs() <= 0.005 {
        "适应".to_string()
    } else {
        format!("{}%", (fit * zoom * 100.0).round().max(1.0) as u32)
    }
}
