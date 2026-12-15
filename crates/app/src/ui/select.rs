//! Shared single-line select control and dropdown menu primitives.
//!
//! Used by the Settings language picker (oil-ui-pro tokens) so the trigger and
//! floating popover match the unified export dialog's floating layer language.

use crate::palette::{alpha_mul, mix, RADIUS_CONTROL};
use crate::ui::settings_modal::SettingsStyle;
use gpui_kit::component::scroll::{Scrollable, ScrollableElement};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 单行下拉选择框外壳：高 31 / 8px 圆角 / 白底（暗色控制灰底）+ 轻描边。
///
/// 调用方按需追加图标、文字、尾部标记与箭头，并自行挂载悬停与点击事件。
pub(crate) fn select_box(
    s: &SettingsStyle,
    id: &str,
    enabled: bool,
    hover: f32,
) -> Stateful<Div> {
    let h = if enabled { hover.clamp(0., 1.) } else { 0. };
    h_flex()
        .id(id.to_string())
        .flex_1()
        .min_w(px(0.))
        .h(px(31.))
        .px(px(10.))
        .gap(px(8.))
        .rounded(px(RADIUS_CONTROL))
        .bg(s.control_bg)
        .border_1()
        .border_color(mix(s.border_soft, s.border_focus, h))
        .items_center()
        .when(enabled, |d| d.cursor_pointer())
}

/// 下拉选项面板：浮起底色 + 柔和投影 + 极紧凑行距，最大高度 150 内滚动。
pub(crate) fn select_menu_panel(s: &SettingsStyle) -> Scrollable<Div> {
    v_flex()
        .w_full()
        .p(px(4.))
        .gap(px(2.))
        .max_h(px(150.))
        .overflow_y_scrollbar()
        .rounded(px(10.))
        .bg(s.modal_bg)
}

/// 悬浮下拉浮层：绝对定位在触发框正下方，脱离文档流（展开不再顶开下方布局）。
///
/// 由调用方用 `deferred` 顶层渲染，越过设置页滚动容器的裁切；柔和投影与弹窗
/// 浮层同一套语言。`occlude` 保证点击浮层内部不会穿透到下层设置行。
pub(crate) fn select_menu_overlay(s: &SettingsStyle, panel: impl IntoElement) -> Div {
    div()
        .absolute()
        .top(px(36.))
        .left(px(0.))
        .right(px(0.))
        .occlude()
        .shadow(s.popover_shadow.clone())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(panel)
}

/// 下拉选项行：高 30 / 6.5px 圆角；选中淡灰底加深文字，其余按悬停淡入。
///
/// 调用方追加图标、文字与勾选标记，并按可用态挂载指针与点击事件。
pub(crate) fn select_menu_row(
    s: &SettingsStyle,
    key: &str,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    let h = hover.clamp(0., 1.);
    h_flex()
        .id(key.to_string())
        .h(px(30.))
        .px(px(9.))
        .gap(px(6.))
        .rounded(px(6.5))
        .bg(if active {
            s.hover
        } else {
            alpha_mul(s.hover, h)
        })
        .items_center()
}
