//! 图库迁移弹窗与设置页共享小控件（纯共享原语组合，不另造色彩 / 描边 / 阴影）。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{RADIUS_BUTTON, RADIUS_CARD, RADIUS_CONTROL, alpha_mul, mix};
use crate::ui::migration::style::MigrationStyle;
use crate::ui::widgets::{button_surface, ink_toggle};

const BUTTON_H: f32 = 31.0;
const BUTTON_FONT: f32 = 12.5;

pub(crate) fn primary_button(
    style: &MigrationStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
    enabled: bool,
    focused: bool,
) -> Stateful<Div> {
    let h = hover.clamp(0., 1.);
    let bg = if !enabled {
        alpha_mul(style.ink, 0.28)
    } else if focused {
        style.accent
    } else {
        mix(style.ink, style.ink_hover, h)
    };
    button_surface(id, style.is_dark, true, enabled)
        .h(px(BUTTON_H))
        .min_w(px(62.))
        .px(px(14.))
        .rounded(px(RADIUS_BUTTON))
        .bg(bg)
        .text_color(if enabled { style.ink_fg } else { style.text3 })
        .text_size(px(BUTTON_FONT))
        .font_weight(FontWeight::MEDIUM)
        .when(!enabled, |d| d.opacity(0.65))
        .child(label.into())
}

pub(crate) fn secondary_button(
    style: &MigrationStyle,
    id: &str,
    label: impl Into<String>,
    hover: f32,
    enabled: bool,
    focused: bool,
) -> Stateful<Div> {
    let h = hover.clamp(0., 1.);
    let bg = if focused {
        style.selected
    } else if enabled {
        mix(style.card_bg, style.track, h)
    } else {
        alpha_mul(style.card_bg, 0.55)
    };
    button_surface(id, style.is_dark, false, enabled)
        .h(px(BUTTON_H))
        .px(px(12.))
        .rounded(px(RADIUS_BUTTON))
        .bg(bg)
        .text_color(if enabled {
            mix(style.text2, style.text, h)
        } else {
            style.text3
        })
        .text_size(px(BUTTON_FONT))
        .font_weight(FontWeight::MEDIUM)
        .when(!enabled, |d| d.opacity(0.65))
        .child(label.into())
}

pub(crate) fn icon_button(
    style: &MigrationStyle,
    id: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id.to_string())
        .relative()
        .flex_shrink_0()
        .w(px(28.))
        .h(px(28.))
        .rounded(px(RADIUS_CONTROL))
        .bg(alpha_mul(style.hover, if enabled { hover.clamp(0., 1.) } else { 0. }))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.4))
}

pub(crate) fn card_surface(style: &MigrationStyle) -> Div {
    v_flex()
        .w_full()
        .rounded(px(RADIUS_CARD))
        .bg(style.card_bg)
        .p(px(10.))
}

pub(crate) fn section_label(style: &MigrationStyle, text: impl Into<String>) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(style.text2)
        .child(text.into())
}

pub(crate) fn toggle_row(
    style: &MigrationStyle,
    id: &str,
    label: impl Into<String>,
    desc: impl Into<String>,
    on: bool,
    hover: f32,
    focused: bool,
) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .relative()
        .w_full()
        .min_h(px(46.))
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(10.))
        .cursor_pointer()
        .bg(if focused {
            style.selected
        } else {
            alpha_mul(style.hover, hover.clamp(0., 1.))
        })
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(style.text)
                        .child(label.into()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(relative(1.35))
                        .text_color(style.text3)
                        .child(desc.into()),
                ),
        )
        .child(ink_toggle(style.is_dark, on))
}

pub(crate) fn kv_row(style: &MigrationStyle, label: impl Into<String>, value: impl Into<String>) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .py(px(4.))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(style.text2)
                .child(label.into()),
        )
        .child(
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(style.text)
                .child(value.into()),
        )
}

pub(crate) fn progress_bar(style: &MigrationStyle, fraction: f32) -> Div {
    let pct = (fraction.clamp(0., 1.) * 100.).round();
    div()
        .w_full()
        .h(px(6.))
        .rounded(px(3.))
        .bg(style.track)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(pct / 100.))
                .rounded(px(3.))
                .bg(style.accent),
        )
}

pub(crate) fn notice_box(style: &MigrationStyle, tone: Hsla, text: impl Into<String>) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(7.))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(9.))
        .bg(alpha_mul(tone, 0.12))
        .child(
            div().flex_shrink_0().mt(px(1.)).child(crate::ui::widgets::icon_el(
                IconName::TriangleAlert,
                13.,
                tone,
            )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(tone)
                .child(text.into()),
        )
}
