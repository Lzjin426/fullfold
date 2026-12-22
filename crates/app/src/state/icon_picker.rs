//! 侧栏文件夹 / 标签图标浮层状态与纯几何（方案 A 紧凑锚定浮层）。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;

use crate::api::{FolderId, IconKind, IconSpec, is_valid_emoji};
use crate::overlay_pos::{Placed, Rect, Side, SAFE_MARGIN, TRIGGER_GAP};
use crate::palette::{DEFAULT_FOLDER_COLOR, FOLDER_COLORS};
use crate::ui::metrics;

/// 图标浮层作用对象。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IconPickerTarget {
    Folder(FolderId),
    Tag(String),
}

impl IconPickerTarget {
    /// 锚定到侧栏真实行矩形的探针键（由 `tile_rect_probe` 每帧写入真实行框）。
    pub(crate) fn anchor_key(&self) -> String {
        match self {
            Self::Folder(id) => format!("nav:folder-row:{id}"),
            Self::Tag(name) => format!("nav:tag-row:{name}"),
        }
    }
}

/// 浮层页签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconPickerTab {
    Line,
    Emoji,
}

impl IconPickerTab {
    pub(crate) fn is_emoji(self) -> bool {
        matches!(self, Self::Emoji)
    }
}

pub(crate) struct IconPickerState {
    pub(crate) target: IconPickerTarget,
    pub(crate) tab: IconPickerTab,
    pub(crate) search: Entity<InputState>,
    pub(crate) custom: Entity<InputState>,
    pub(crate) panel_focus: FocusHandle,
    pub(crate) anim: crate::motion::Tween,
    /// 顶部 `[ 图标 | Emoji ]` 分段滑块相位（0 = 图标，1 = Emoji）。
    pub(crate) tab_anim: crate::motion::Tween,
    /// 组字态 Esc 已由输入法/InputState 消费：keydown 只清标记、不关闭浮层。
    pub(crate) ime_esc_consumed: Rc<Cell<bool>>,
    /// 组字态 Enter 已由输入法消费：keydown 不提交自定义 Emoji。
    pub(crate) ime_enter_consumed: Rc<Cell<bool>>,
    pub(crate) _observe_search: Subscription,
    pub(crate) _observe_custom: Subscription,
}

/// 浮层宽度：标准 288px，窄窗按视口安全宽收缩。
pub(crate) fn picker_panel_width(viewport_w: f32) -> f32 {
    metrics::icon_picker::WIDTH.min((viewport_w - 2.0 * SAFE_MARGIN).max(1.0))
}

/// 锚定所选文件夹/标签行原地弹出：优先贴在行右侧，放不下翻到左侧，
/// 两侧都放不下则收进安全区；高度超出视口时由 `max_height` 交浮层内部滚动。
pub(crate) fn place_icon_picker(anchor: Rect, panel: (f32, f32), view: Rect) -> Placed {
    let safe = view.inset(SAFE_MARGIN);
    let w = panel.0.clamp(0.0, safe.w.max(0.0));
    let h = panel.1.max(0.0);
    let gap = TRIGGER_GAP;
    let right_x = anchor.right() + gap;
    let left_x = anchor.x - gap - w;
    let (x, side, flipped) = if right_x + w <= safe.right() + 0.01 {
        (right_x, Side::Right, false)
    } else if left_x >= safe.x - 0.01 {
        (left_x, Side::Left, true)
    } else {
        let clamped = right_x.clamp(safe.x, (safe.right() - w).max(safe.x));
        (clamped, Side::Right, false)
    };
    let max_height = (h > safe.h + 0.01).then_some(safe.h);
    let desired_y = anchor.y - metrics::SPACE_8;
    let y = if h > safe.h {
        safe.y
    } else {
        desired_y.clamp(safe.y, (safe.bottom() - h).max(safe.y))
    };
    Placed {
        x,
        y,
        side,
        flipped,
        max_height,
    }
}

/// 浮层内容预估高度：与渲染布局同源，供定位与内部滚动判定使用。
pub(crate) fn estimate_panel_height(tab: IconPickerTab, query: &str, panel_w: f32) -> f32 {
    use metrics::icon_picker as m;
    let content_w = (panel_w - m::PAD * 2.0).max(0.0);
    let cols = crate::icon_catalog::grid_columns(content_w).max(1);
    let groups = crate::icon_catalog::grouped_entries(query);
    let mut inner = m::TOP_ROW_H + m::SEARCH_MT + m::SEARCH_H;
    if !tab.is_emoji() {
        inner += m::COLOR_ROW_MT + m::COLOR_ROW_H;
    }
    if groups.is_empty() {
        inner += 44.0;
    } else {
        for (_, entries) in groups {
            let rows = entries.len().div_ceil(cols).max(1) as f32;
            inner += m::GROUP_TOP_GAP + m::GROUP_LABEL_H + m::GROUP_BOTTOM_GAP;
            inner += rows * m::PICK_H + (rows - 1.0) * m::PICK_ROW_GAP;
        }
    }
    if tab.is_emoji() {
        inner += m::CUSTOM_TOP_GAP + 1.0 + m::CUSTOM_TOP_GAP + m::CUSTOM_ROW_H + m::CUSTOM_ERROR_H;
    }
    inner + m::PAD * 2.0
}

/// 当前颜色对应的色点下标：`None` 命中最后一颗默认中性灰，未知色同样回退默认。
pub(crate) fn folder_color_index(color: Option<&str>) -> usize {
    let default_ix = FOLDER_COLORS.len() - 1;
    match color {
        None => default_ix,
        Some(current) => FOLDER_COLORS
            .iter()
            .position(|hex| format!("#{hex:06X}").eq_ignore_ascii_case(current.trim()))
            .unwrap_or(default_ix),
    }
}

/// 点击色点后写回的颜色值：默认中性灰存 `None`，其余存大写 `#RRGGBB`。
pub(crate) fn color_value_for_index(index: usize) -> Option<String> {
    FOLDER_COLORS
        .get(index)
        .filter(|hex| **hex != DEFAULT_FOLDER_COLOR)
        .map(|hex| format!("#{hex:06X}"))
}

/// 点击色点后的图标变化：Emoji 页签下点色点会回到默认线性图标（与原型一致），
/// 线性图标/默认态保持当前图标。
pub(crate) fn icon_after_color_click(current: Option<&IconSpec>) -> Option<IconSpec> {
    match current {
        Some(spec) if spec.kind == IconKind::Emoji => None,
        _ => current.cloned(),
    }
}

/// 自定义 Emoji 输入实时校验：返回 `(可提交的规范值, 是否显示错误提示)`。
/// 空输入不报错；非空但不是单个合法 Emoji 时报错。
pub(crate) fn custom_emoji_feedback(raw: &str) -> (Option<String>, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, false);
    }
    if is_valid_emoji(trimmed) {
        (Some(trimmed.to_string()), false)
    } else {
        (None, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn placement_prefers_row_right_then_flips_and_clamps() {
        let view = Rect::new(0.0, 0.0, 1040.0, 660.0);
        let anchor = Rect::new(10.0, 200.0, 204.0, 31.0);
        let placed = place_icon_picker(anchor, (288.0, 400.0), view);
        assert_eq!(placed.side, Side::Right);
        assert!(!placed.flipped);
        assert_eq!(placed.x, 10.0 + 204.0 + TRIGGER_GAP);
        assert_eq!(placed.y, 200.0 - 8.0);
        assert_eq!(placed.max_height, None);

        // 靠右放不下时翻到行左侧。
        let right_anchor = Rect::new(700.0, 200.0, 240.0, 31.0);
        let flipped = place_icon_picker(right_anchor, (288.0, 400.0), view);
        assert_eq!(flipped.side, Side::Left);
        assert!(flipped.flipped);
        assert_eq!(flipped.x, 700.0 - TRIGGER_GAP - 288.0);

        // 极窄视口：两侧都放不下时收进安全区，不越界。
        let narrow = Rect::new(0.0, 0.0, 320.0, 260.0);
        let anchor = Rect::new(0.0, 100.0, 300.0, 31.0);
        let placed = place_icon_picker(anchor, (picker_panel_width(320.0), 420.0), narrow);
        assert!(placed.x >= SAFE_MARGIN);
        assert!(placed.x + picker_panel_width(320.0) <= 320.0 - SAFE_MARGIN + 0.01);
        assert_eq!(placed.max_height, Some(228.0), "超高浮层由内部滚动");
        assert_eq!(placed.y, SAFE_MARGIN);
    }

    #[::core::prelude::v1::test]
    fn color_dots_map_to_folder_colors_and_default_gray() {
        assert_eq!(folder_color_index(None), 7);
        assert_eq!(folder_color_index(Some("#3b82f6")), 1);
        assert_eq!(folder_color_index(Some("not-a-color")), 7);
        assert_eq!(color_value_for_index(7), None);
        assert_eq!(color_value_for_index(0).as_deref(), Some("#F59E0B"));
        assert_eq!(color_value_for_index(99), None);
    }

    #[::core::prelude::v1::test]
    fn color_click_keeps_line_icon_and_resets_emoji_to_default_line() {
        let line = IconSpec {
            kind: IconKind::Line,
            value: "star".into(),
        };
        let emoji = IconSpec {
            kind: IconKind::Emoji,
            value: "🎬".into(),
        };
        assert_eq!(icon_after_color_click(Some(&line)), Some(line));
        assert_eq!(icon_after_color_click(Some(&emoji)), None);
        assert_eq!(icon_after_color_click(None), None);
    }

    #[::core::prelude::v1::test]
    fn estimate_height_grows_with_groups_and_emoji_form() {
        let line = estimate_panel_height(IconPickerTab::Line, "", 288.0);
        let emoji = estimate_panel_height(IconPickerTab::Emoji, "", 288.0);
        let searched = estimate_panel_height(IconPickerTab::Line, "zzzz-none", 288.0);
        assert!(line > 300.0 && emoji > 300.0);
        assert!(emoji > line, "Emoji 页签隐藏色点但多出自定义输入区");
        assert!(searched < line, "无结果时不渲染四组图标");
        let narrow = estimate_panel_height(IconPickerTab::Line, "", 220.0);
        assert!(narrow > line, "更窄浮层列数更少、行数更多");
    }
}
