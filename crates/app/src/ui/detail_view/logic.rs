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
    detail_toolbar_pads_with(
        is_mac,
        controls_on_right,
        sidebar_w,
        inspector_open,
        14.0,
    )
}

/// 同 `detail_toolbar_pads`，但正常留白由调用方按容器宽度传入（iCloud 顶栏宽/窄窗 16/10）。
pub(crate) fn detail_toolbar_pads_with(
    is_mac: bool,
    controls_on_right: bool,
    sidebar_w: f32,
    inspector_open: bool,
    base_pad: f32,
) -> (f32, f32) {
    let left = if is_mac {
        (crate::MAC_TRAFFIC_LIGHT_SAFE_W - sidebar_w.max(0.0)).max(base_pad)
    } else {
        base_pad
    };
    let right = if controls_on_right && !inspector_open {
        crate::WINDOW_CONTROLS_W.max(base_pad)
    } else {
        base_pad
    };
    (left, right)
}

// ---------- iCloud 照片详情顶栏（改后方案 1:1 规约） ----------

/// 顶栏高度（原型 `.bar.new { height: 52px }`，含底部分隔线）。
pub(crate) const ICLOUD_DETAIL_BAR_H: f32 = 52.0;
/// 宽窗左右留白与窄窗留白（原型 `padding: 0 16px` / `@container(max-width:430px) 10px`）。
pub(crate) const ICLOUD_DETAIL_PAD_X: f32 = 16.0;
pub(crate) const ICLOUD_DETAIL_PAD_X_COMPACT: f32 = 10.0;
/// 倍率按钮宽度（原型 70 / 58）。
pub(crate) const ICLOUD_DETAIL_RATIO_W: f32 = 70.0;
pub(crate) const ICLOUD_DETAIL_RATIO_W_COMPACT: f32 = 58.0;
/// 容器宽度收纳断点（与原型 `@container` 600 / 430 / 340 一一对应）。
pub(crate) const ICLOUD_DETAIL_TOOLS_BREAKPOINT: f32 = 600.0;
pub(crate) const ICLOUD_DETAIL_COMPACT_BREAKPOINT: f32 = 430.0;
pub(crate) const ICLOUD_DETAIL_HIDE_TITLE_BREAKPOINT: f32 = 340.0;
/// 下拉菜单宽度（原型 `.pop { width: 182px }`）。
pub(crate) const ICLOUD_DETAIL_MENU_W: f32 = 182.0;
/// 标题与计数排印（对齐原型 13.5 / 11.5 与 3A 前详情标题口径）。
pub(crate) const ICLOUD_DETAIL_TITLE_FONT: f32 = 13.5;
pub(crate) const ICLOUD_DETAIL_COUNT_FONT: f32 = 11.5;
/// 分组与标题间距（原型 6 / 4，左侧 12 / 6 / 0，标题与计数 8）。
pub(crate) const ICLOUD_DETAIL_GAP: f32 = 6.0;
pub(crate) const ICLOUD_DETAIL_GAP_TIGHT: f32 = 4.0;
pub(crate) const ICLOUD_DETAIL_LEFT_GAP: f32 = 12.0;
pub(crate) const ICLOUD_DETAIL_LEFT_GAP_MID: f32 = 6.0;
pub(crate) const ICLOUD_DETAIL_TITLE_GAP: f32 = 8.0;
/// 实况加载中按钮透明度（与快看实况按钮同口径）。
pub(crate) const ICLOUD_LIVE_PREPARING_OPACITY: f32 = 0.78;

/// 顶栏容器宽度规划结果：纯函数，渲染与回归共用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct IcloudDetailHeaderLayout {
    pub pad_x: f32,
    /// 左/中/右三组之间的间距。
    pub gap: f32,
    /// 返回钮与标题区之间的间距。
    pub left_gap: f32,
    /// 标题与计数之间的间距。
    pub title_gap: f32,
    pub ratio_w: f32,
    /// 隐藏工具组并把工具收进「更多」菜单。
    pub collapse_tools: bool,
    /// 隐藏计数（可为标题让出宽度）。
    pub hide_count: bool,
    /// 连标题也隐藏，只保留返回/缩放/质量与信息栏。
    pub hide_title: bool,
}

/// 按中栏净宽规划 iCloud 详情顶栏（等价原型 container query 600 / 430 / 340）。
pub(crate) fn plan_icloud_detail_header(usable_w: f32) -> IcloudDetailHeaderLayout {
    let collapse_tools = usable_w <= ICLOUD_DETAIL_TOOLS_BREAKPOINT;
    let compact = usable_w <= ICLOUD_DETAIL_COMPACT_BREAKPOINT;
    let hide_title = usable_w <= ICLOUD_DETAIL_HIDE_TITLE_BREAKPOINT;
    IcloudDetailHeaderLayout {
        pad_x: if compact {
            ICLOUD_DETAIL_PAD_X_COMPACT
        } else {
            ICLOUD_DETAIL_PAD_X
        },
        gap: if hide_title {
            ICLOUD_DETAIL_GAP_TIGHT
        } else {
            ICLOUD_DETAIL_GAP
        },
        left_gap: if hide_title {
            0.0
        } else if collapse_tools {
            ICLOUD_DETAIL_LEFT_GAP_MID
        } else {
            ICLOUD_DETAIL_LEFT_GAP
        },
        title_gap: ICLOUD_DETAIL_TITLE_GAP,
        ratio_w: if compact {
            ICLOUD_DETAIL_RATIO_W_COMPACT
        } else {
            ICLOUD_DETAIL_RATIO_W
        },
        collapse_tools,
        hide_count: compact,
        hide_title,
    }
}

/// 详情顶栏工具项：宽窗直接出现在胶囊组，窄窗整体收进「更多」菜单，信息栏始终可见。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IcloudDetailTool {
    Live,
    Compare,
    Reveal,
    Info,
}

/// 按可用能力与是否窄窗计算工具落位（`(inline_group, more_menu)`），保证每项恰好出现一次。
pub(crate) fn icloud_detail_tool_placement(
    collapse_tools: bool,
    has_live: bool,
    has_reveal: bool,
) -> (Vec<IcloudDetailTool>, Vec<IcloudDetailTool>) {
    let mut tools = Vec::with_capacity(3);
    if has_live {
        tools.push(IcloudDetailTool::Live);
    }
    tools.push(IcloudDetailTool::Compare);
    if has_reveal {
        tools.push(IcloudDetailTool::Reveal);
    }
    if collapse_tools {
        (vec![IcloudDetailTool::Info], tools)
    } else {
        tools.push(IcloudDetailTool::Info);
        (tools, Vec::new())
    }
}

/// 详情顶栏下拉菜单的按键裁决（纯函数，真实分发与回归共用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailMenuKeyAction {
    /// Esc：只收菜单并还焦触发钮，绝不关闭详情。
    CloseMenu,
    PrevRow,
    NextRow,
    /// Enter / Space：激活当前聚焦菜单行。
    Activate,
    /// 命中预览缩放快捷键（0 / 1 等）：关闭菜单还焦后交回全局预览快捷键。
    PassThroughShortcut,
    Swallow,
}

pub(crate) fn detail_menu_key_action(
    key: &str,
    mods: crate::keymap::KeyMods,
    held: bool,
    composing: bool,
    matches_preview_zoom_shortcut: bool,
) -> DetailMenuKeyAction {
    if composing {
        return DetailMenuKeyAction::Swallow;
    }
    if key == "tab" && !mods.control && !mods.platform && !mods.alt {
        return if mods.shift {
            DetailMenuKeyAction::PrevRow
        } else {
            DetailMenuKeyAction::NextRow
        };
    }
    let modified = mods.control || mods.platform || mods.alt || mods.shift;
    if modified {
        return DetailMenuKeyAction::Swallow;
    }
    match key {
        "escape" if !held => DetailMenuKeyAction::CloseMenu,
        "up" | "left" => DetailMenuKeyAction::PrevRow,
        "down" | "right" => DetailMenuKeyAction::NextRow,
        "enter" | "return" | "space" => {
            if held {
                DetailMenuKeyAction::Swallow
            } else {
                DetailMenuKeyAction::Activate
            }
        }
        _ if !held && matches_preview_zoom_shortcut => DetailMenuKeyAction::PassThroughShortcut,
        _ => DetailMenuKeyAction::Swallow,
    }
}

/// 缩放减/加按钮启用态：减在「适应」基准态禁用；加到达查看器上限时禁用。
pub(crate) fn icloud_zoom_controls_state(
    is_fit: bool,
    scale: f32,
    max_scale: f32,
) -> (bool, bool) {
    let can_zoom_out = !is_fit;
    let can_zoom_in = scale.is_finite() && scale + 1e-4 < max_scale;
    (can_zoom_out, can_zoom_in)
}

/// 焦点在倍率/更多触发钮上时，Enter / Space 打开菜单（未带修饰键、未按住）。
pub(crate) fn detail_trigger_opens_menu(
    key: &str,
    mods: crate::keymap::KeyMods,
    held: bool,
    composing: bool,
) -> bool {
    if composing || held {
        return false;
    }
    let modified = mods.control || mods.platform || mods.alt || mods.shift;
    !modified && matches!(key, "enter" | "return" | "space")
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
        ScrollDelta::Pages(d) => {
            let delta = if d.x.abs() >= d.y.abs() { d.x } else { d.y };
            (delta.abs() > 0.01).then_some(if delta > 0.0 { 1 } else { -1 })
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_icloud_header_logic_tests.rs"]
mod icloud_header_logic_tests;
