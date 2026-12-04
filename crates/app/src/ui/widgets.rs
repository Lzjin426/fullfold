//! 通用小部件与苹果/Resurf 级微阴影、胶囊原语。

use crate::palette::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

pub(crate) fn icon_el(name: IconName, size: f32, color: Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size))
        .text_color(color)
        .child(name)
}

pub(crate) fn sep(p: &Palette) -> Div {
    div().h(px(1.)).w_full().bg(p.divider).flex_shrink_0()
}

pub(crate) fn section_label(text: &str, p: &Palette) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .child(text.to_string())
}

pub(crate) fn pill(label: impl Into<String>, p: &Palette) -> Div {
    div()
        .h(px(24.))
        .px(px(9.))
        .rounded(px(12.))
        .bg(p.subtle)
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(p.text_secondary)
        .child(label.into())
}

/// 轻量悬浮胶囊阴影（工具栏、底部浮岛用）。
pub(crate) fn pill_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (a1, a2) = if is_dark { (0.28, 0.36) } else { (0.04, 0.08) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a1),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a2),
            offset: point(px(0.), px(4.)),
            blur_radius: px(14.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 浮层 / 搜索框 / 对话框的大弥散阴影。
pub(crate) fn popup_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (a1, a2) = if is_dark { (0.35, 0.45) } else { (0.06, 0.14) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a1),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a2),
            offset: point(px(0.), px(12.)),
            blur_radius: px(36.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 统一的悬浮胶囊容器（外层 32px 高、圆角 16px、内边距 2px；内部按钮绝对无外边框）。
pub(crate) fn pill_group(p: &Palette) -> Div {
    h_flex()
        .h(px(32.))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(16.))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
        .items_center()
        .shadow(pill_shadow(p.is_dark))
}
