//! Shared single-line select control and dropdown menu primitives.
//!
//! Used by the unified export target cards (Quiet / Obsidian) and the Settings
//! language picker so every dropdown shares one visual and interaction language.

use crate::palette::{alpha_mul, Palette, RADIUS_CHIP, RADIUS_CONTROL};
use gpui_kit::component::scroll::{Scrollable, ScrollableElement};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 单行下拉选择框外壳：高 30 / 控件圆角 / 画布底 + 细描边。
///
/// 调用方按需追加图标、文字、尾部标记与箭头，并自行挂载悬停与点击事件。
pub(crate) fn select_box(
    p: &Palette,
    id: &str,
    enabled: bool,
    hover: f32,
) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px(px(9.))
        .gap(px(6.))
        .rounded(px(RADIUS_CONTROL))
        .bg(if hover > 0.01 && enabled {
            alpha_mul(p.hover, hover)
        } else {
            p.canvas
        })
        .border_1()
        .border_color(p.border)
        .items_center()
        .when(enabled, |d| d.cursor_pointer())
}

/// 下拉选项面板：浮起底色 + 细描边 + 极紧凑行距，最大高度 150 内滚动。
pub(crate) fn select_menu_panel(p: &Palette) -> Scrollable<Div> {
    v_flex()
        .w_full()
        .p(px(4.))
        .gap(px(2.))
        .max_h(px(150.))
        .overflow_y_scrollbar()
        .rounded(px(RADIUS_CONTROL))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
}

/// 悬浮下拉浮层：绝对定位在触发框正下方，脱离文档流（展开不再顶开下方布局）。
///
/// 由调用方用 `deferred` 顶层渲染，越过设置页滚动容器的裁切；柔和投影与弹窗
/// 浮层同一套语言。`occlude` 保证点击浮层内部不会穿透到下层设置行。
pub(crate) fn select_menu_overlay(p: &Palette, panel: impl IntoElement) -> Div {
    div()
        .absolute()
        .top(px(36.))
        .left(px(0.))
        .right(px(0.))
        .occlude()
        .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(panel)
}

/// 下拉选项行：高 30 / 胶囊圆角；选中淡 accent 底，其余按悬停淡入。
///
/// 调用方追加图标、文字与勾选标记，并按可用态挂载指针与点击事件。
pub(crate) fn select_menu_row(
    p: &Palette,
    key: &str,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .h(px(30.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(RADIUS_CHIP))
        .bg(if active {
            p.accent_soft
        } else {
            alpha_mul(p.hover, hover)
        })
        .items_center()
}
