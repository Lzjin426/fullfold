//! 统一悬停提示气泡。
//!
//! 全软件所有轻量悬停说明（顶栏、侧栏顶/底、阅读器顶栏、底部浮岛、查找条）
//! 都经本模块构造：几何锚定在这里收口，绘制统一提升到 GPUI 的 deferred 根层。
//!
//! 显隐只认 [`ActiveHoverTip`]（由 `HoverIntent` 的唯一 active_hover_id 派生），
//! 绝不接受渐变动画浮点：同一时刻全窗口严格最多一个气泡。
//! 提示气泡是纯展示层，不加 `.occlude()`，不吞鼠标事件、不阻断开/离事件。

use super::widgets::popup_shadow;
use crate::hover_intent::ActiveHoverTip;
use crate::palette::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 悬停提示气泡统一走 GPUI 的 deferred 绘制层：延迟到整棵窗口树（侧栏 / 中栏 /
/// 阅读区 / 信息栏 / 各类横幅）全部绘制完之后再画，并且不受祖先 `overflow_hidden`
/// 裁切，因此不会再被任何相邻、下方或兄弟控件盖住。优先级高于 anchored 弹层
/// （priority 1/2），确保提示永远浮在最上层。
pub(crate) const HOVER_TIP_PRIORITY: usize = 100;

/// 悬停提示气泡排版与实测参数（与渲染共用同一真相源）。
pub(crate) const TIP_FONT_SIZE: f32 = 11.5;
pub(crate) const TIP_LINE_HEIGHT: f32 = 1.25;
const TIP_PAD_X: f32 = 8.0;
const TIP_PAD_Y: f32 = 4.0;
const TIP_MAX_TEXT_W: f32 = 360.0;

/// 共享提示气泡定位结果：支持视口限宽、换行、翻侧与超高限高滚动。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TipBubbleLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub max_height: Option<f32>,
    pub flipped: bool,
    pub text_width: f32,
    pub wrapped: bool,
}

/// 按真实锚点矩形、实测文字宽度与可用视口计算提示气泡布局（纯函数，便于单测）。
pub(crate) fn layout_tip_bubble(
    anchor: crate::overlay_pos::Rect,
    measured_text_width: f32,
    viewport: crate::overlay_pos::Rect,
    preferred: crate::overlay_pos::Side,
) -> TipBubbleLayout {
    use crate::overlay_pos::{SAFE_MARGIN, place};
    let usable_w = (viewport.w - 2.0 * SAFE_MARGIN).max(24.0);
    let max_text_w = (usable_w - 2.0 * TIP_PAD_X).max(24.0).min(TIP_MAX_TEXT_W);
    let measured = measured_text_width.max(0.0);
    let text_width = measured.min(max_text_w);
    let width = (text_width + 2.0 * TIP_PAD_X).clamp(24.0, usable_w.max(24.0));
    let lines = if text_width > 0.01 {
        (measured / text_width).ceil().max(1.0)
    } else {
        1.0
    };
    let line_h = TIP_FONT_SIZE * TIP_LINE_HEIGHT;
    let height = lines * line_h + 2.0 * TIP_PAD_Y;
    let placed = place(anchor, (width, height), viewport, preferred);
    TipBubbleLayout {
        x: placed.x,
        y: placed.y,
        width,
        max_height: placed.max_height,
        flipped: placed.flipped,
        text_width,
        wrapped: measured > text_width + 0.5,
    }
}

/// 用 GPUI 真实排版测量单行文字像素宽度（与渲染同字体、同字号，不猜字符宽度）。
pub(crate) fn measure_tip_text_width(window: &Window, text: &str) -> f32 {
    let single: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    if single.is_empty() {
        return 0.0;
    }
    let mut style = TextStyle::default();
    style.font_size = px(TIP_FONT_SIZE).into();
    style.line_height = relative(TIP_LINE_HEIGHT);
    style.font_weight = FontWeight::NORMAL;
    let len = single.len();
    window
        .text_system()
        .shape_line(
            SharedString::from(single),
            px(TIP_FONT_SIZE),
            &[style.to_run(len)],
            None,
        )
        .width
        .as_f32()
}

/// 共享悬停气泡：按真实按钮矩形锚定、实测文字宽度排版，并在可用视口内自动翻侧/限宽换行/限高。
pub(crate) fn tip_bubble_at(
    p: &Palette,
    window: &Window,
    text: &str,
    anchor: crate::overlay_pos::Rect,
    viewport: crate::overlay_pos::Rect,
    preferred: crate::overlay_pos::Side,
) -> Deferred {
    let measured = measure_tip_text_width(window, text);
    let layout = layout_tip_bubble(anchor, measured, viewport, preferred);
    let mut bubble = div()
        .id("shared:hover-tip")
        .absolute()
        .left(px(layout.x))
        .top(px(layout.y))
        .w(px(layout.width))
        .px(px(TIP_PAD_X))
        .py(px(TIP_PAD_Y))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
        .text_size(px(TIP_FONT_SIZE))
        .line_height(relative(TIP_LINE_HEIGHT))
        .text_color(p.text_secondary)
        .whitespace_normal()
        .child(text.to_string());
    if let Some(max_h) = layout.max_height {
        bubble = bubble.max_h(px(max_h)).overflow_y_scroll();
    }
    hover_tip_layer(bubble)
}

/// 悬停提示气泡相对按钮的锚定方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TipPlacement {
    /// 按钮下方、左缘对齐（顶栏左侧 / 侧栏顶部按钮）。
    BelowLeft,
    /// 按钮下方、右缘对齐（顶栏右侧按钮）。
    BelowRight,
    /// 按钮上方、左缘对齐（底栏左侧按钮，避免向下伸出窗口/被底边裁切）。
    AboveLeft,
    /// 按钮上方、右缘对齐（底栏右侧按钮）。
    AboveRight,
}

/// 锚定方向的两个正交维度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TipAnchor {
    pub above: bool,
    pub right_aligned: bool,
}

impl TipPlacement {
    pub(crate) fn anchor(self) -> TipAnchor {
        TipAnchor {
            above: matches!(self, Self::AboveLeft | Self::AboveRight),
            right_aligned: matches!(self, Self::BelowRight | Self::AboveRight),
        }
    }
}

/// 把提示气泡提升到 deferred 根绘制层（带最高优先级）。
pub(crate) fn hover_tip_layer(child: impl IntoElement) -> Deferred {
    deferred(child).with_priority(HOVER_TIP_PRIORITY)
}

/// 纯图标按钮的悬停提示气泡（图标按钮自身必须 `relative`）。
/// 只做「是什么 + 快捷键」，不承载动作；`shortcut` 为平台化组合键文案。
///
/// 气泡本体是 `deferred` 绘制：即便向下伸出顶栏带、落进横幅 / 搜索条 / 分段
/// 胶囊区域，也永远画在它们之上，且不被父容器 `overflow_hidden` 裁切。
/// 纯展示层绝不 `.occlude()`：鼠标事件必须穿透，避免吞掉源按钮的 leave。
fn icon_hover_tip_at(
    p: &Palette,
    label: &str,
    shortcut: Option<&str>,
    placement: TipPlacement,
) -> Deferred {
    let anchor = placement.anchor();
    let mut tip = div()
        .absolute()
        .when(anchor.above, |d| d.bottom(relative(1.)).mb(px(crate::ui::metrics::SPACE_4)))
        .when(!anchor.above, |d| d.top(relative(1.)).mt(px(crate::ui::metrics::SPACE_4)))
        .when(anchor.right_aligned, |d| d.right(px(0.)))
        .when(!anchor.right_aligned, |d| d.left(px(-4.)))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
        .whitespace_nowrap()
        .text_size(px(11.))
        .text_color(p.text_secondary)
        .child(label.to_string());
    if let Some(shortcut) = shortcut.filter(|s| !s.is_empty()) {
        tip = tip.child(
            div()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(shortcut.to_string()),
        );
    }
    hover_tip_layer(tip)
}

/// 仅当 `key` 是全窗口唯一激活悬停源时，给图标按钮补一个提示气泡。
///
/// 显隐状态只接受 [`ActiveHoverTip`]（来自 `HoverIntent`），任何 `hover: f32`
/// 渐变动画都不再能参与气泡显隐。
pub(crate) fn with_icon_tip(
    btn: Stateful<Div>,
    p: &Palette,
    active: ActiveHoverTip<'_>,
    key: &str,
    placement: TipPlacement,
    label: &str,
    shortcut: Option<&str>,
) -> Stateful<Div> {
    if active.is(key) {
        btn.child(icon_hover_tip_at(p, label, shortcut, placement))
    } else {
        btn
    }
}

/// 由调用方自行维护显隐状态的纯图标提示气泡（独立对照窗等无全局 HoverIntent 的宿主）。
/// 气泡绘制仍复用同一 `icon_hover_tip_at`，不在业务页另造气泡。
pub(crate) fn with_icon_tip_visible(
    btn: Stateful<Div>,
    p: &Palette,
    visible: bool,
    label: &str,
    placement: TipPlacement,
) -> Stateful<Div> {
    if visible {
        btn.child(icon_hover_tip_at(p, label, None, placement))
    } else {
        btn
    }
}

#[cfg(test)]
mod tests {
    use super::{HOVER_TIP_PRIORITY, TipAnchor, TipPlacement};

    #[test]
    fn hover_tip_deferred_layer_outranks_popup_layers() {
        // anchored 弹层使用 priority 1/2；提示气泡必须更高，才能盖在任意浮层之上。
        assert!(
            HOVER_TIP_PRIORITY > 2,
            "悬停提示 deferred 优先级必须高于 anchored 弹层（当前 {HOVER_TIP_PRIORITY}）"
        );
    }

    #[test]
    fn tip_bubble_limits_width_wraps_and_flips_inside_viewport() {
        use super::layout_tip_bubble;
        use crate::overlay_pos::{Rect, Side};
        let view = Rect::new(0.0, 0.0, 360.0, 240.0);
        // 偏好下方但底部放不下：按真实高度翻到锚点上方，不越出视口。
        let anchor = Rect::new(260.0, 190.0, 28.0, 24.0);
        let layout = layout_tip_bubble(anchor, 140.0, view, Side::Bottom);
        assert!(layout.flipped);
        assert!(layout.x >= 16.0 && layout.x + layout.width <= view.w - 16.0 + 0.01);
        assert!(layout.y >= 16.0 && layout.y < anchor.y);
        // 超长文案受可用视口限宽并换行（多行高度 > 单行），绝不贴边裁字。
        let narrow = Rect::new(0.0, 0.0, 220.0, 600.0);
        let long = layout_tip_bubble(
            Rect::new(80.0, 40.0, 32.0, 24.0),
            520.0,
            narrow,
            Side::Bottom,
        );
        assert!(long.wrapped);
        assert!(long.width <= narrow.w - 32.0 + 0.01);
        assert!(long.y > 64.0);
        // 视口很矮时明确给出 max_height 供内部滚动。
        let short = Rect::new(0.0, 0.0, 300.0, 70.0);
        let clipped = layout_tip_bubble(
            Rect::new(100.0, 20.0, 32.0, 24.0),
            520.0,
            short,
            Side::Top,
        );
        let max_h = clipped.max_height.expect("超高提示必须限高供内部滚动");
        assert!(max_h <= 38.01, "限高不能超过视口安全高度: {max_h}");
        assert!(clipped.wrapped);
    }

    #[test]
    fn tip_placement_anchors_cover_all_four_corners() {
        assert_eq!(
            TipPlacement::BelowLeft.anchor(),
            TipAnchor { above: false, right_aligned: false }
        );
        assert_eq!(
            TipPlacement::BelowRight.anchor(),
            TipAnchor { above: false, right_aligned: true }
        );
        assert_eq!(
            TipPlacement::AboveLeft.anchor(),
            TipAnchor { above: true, right_aligned: false }
        );
        assert_eq!(
            TipPlacement::AboveRight.anchor(),
            TipAnchor { above: true, right_aligned: true }
        );
    }
}
