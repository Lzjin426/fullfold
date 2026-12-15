//! Shared oil-ui-pro primitives for the unified Quiet / Obsidian export dialog.
//!
//! Layout, surfaces, dropdown triggers, popovers, switches and footer actions all
//! come from this module so both tabs stay visually identical and 0px-jump on swap.

use super::*;
use crate::palette::{mix, transparent, RADIUS_PILL};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::{Scrollable, ScrollableElement};

pub(super) const FORM_KEY_W: f32 = 74.0;
pub(super) const FORM_KEY_FONT: f32 = 12.5;
pub(super) const TRIGGER_H: f32 = 36.0;

/// Blueprint icon brand helper (Quiet hippo line-art / Simple Icons Obsidian).
pub(super) fn brand_icon(target: ExportTarget, color: Hsla) -> AnyElement {
    match target {
        ExportTarget::Quiet => quiet_hippo_icon(14., color, 1.0).into_any_element(),
        ExportTarget::Obsidian => obsidian_icon(13.5, color).into_any_element(),
    }
}

pub(super) fn export_divider(s: &ExportStyle, mt: f32, mb: f32) -> Div {
    div()
        .flex_shrink_0()
        .w_full()
        .h(px(1.))
        .mt(px(mt))
        .mb(px(mb))
        .bg(s.divider)
}

/// Field meta line: left label + right muted summary.
pub(super) fn field_meta(s: &ExportStyle, label: &str, sub: String) -> Div {
    h_flex()
        .w_full()
        .justify_between()
        .items_baseline()
        .gap(px(10.))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text2)
                .child(label.to_string()),
        )
        .child(
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(11.5))
                .text_color(s.text3)
                .child(sub),
        )
}

/// Flat title input shell: subtle fill, soft focus ring, no heavy border at rest.
pub(super) fn title_input_shell(s: &ExportStyle, focused: bool, hover: f32) -> Stateful<Div> {
    h_flex()
        .id("qd:title-input")
        .w_full()
        .h(px(38.))
        .px(px(12.))
        .gap(px(8.))
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(if focused {
            s.border_focus
        } else {
            transparent()
        })
        .bg(if focused {
            s.modal_bg
        } else {
            mix(s.surface, s.surface_hover, hover)
        })
}

/// Flat batch summary bar used in multi-item export mode.
pub(super) fn batch_bar(s: &ExportStyle) -> Div {
    h_flex()
        .w_full()
        .h(px(38.))
        .px(px(12.))
        .gap(px(10.))
        .items_center()
        .justify_between()
        .rounded(px(9.))
        .bg(s.surface)
}

/// Horizontal form row: 74px fixed key column (ellipsis fallback) + control.
pub(super) fn form_row(s: &ExportStyle, label: &str, control: impl IntoElement) -> Div {
    h_flex()
        .relative()
        .w_full()
        .flex_shrink_0()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex_shrink_0()
                .w(px(FORM_KEY_W))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(FORM_KEY_FONT))
                .text_color(s.text2)
                .child(label.to_string()),
        )
        .child(control)
}

/// Flat select trigger (36px): surface fill, hover tint, open = modal fill + focus border.
pub(super) fn trigger_shell(
    s: &ExportStyle,
    id: &str,
    open: bool,
    enabled: bool,
    hover: f32,
) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(px(TRIGGER_H))
        .pl(px(11.))
        .pr(px(10.))
        .gap(px(8.))
        .justify_between()
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(if open {
            s.border_focus
        } else {
            transparent()
        })
        .bg(if open {
            s.modal_bg
        } else if hover > 0.01 && enabled {
            mix(s.surface, s.surface_hover, hover)
        } else {
            s.surface
        })
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        })
}

pub(super) fn trigger_main(
    s: &ExportStyle,
    icon: impl IntoElement,
    label: String,
    muted: bool,
) -> Div {
    h_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(8.))
        .items_center()
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if muted { s.text3 } else { s.text })
                .child(label),
        )
}

pub(super) fn trigger_side() -> Div {
    h_flex().flex_shrink_0().gap(px(6.)).items_center()
}

/// Light gray badge used for "Default" / count chips.
pub(super) fn tag_muted(s: &ExportStyle, label: &str) -> Div {
    div()
        .flex_shrink_0()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .bg(s.badge_bg)
        .text_size(px(11.))
        .text_color(s.text3)
        .child(label.to_string())
}

pub(super) fn trigger_chevron(s: &ExportStyle, open: bool) -> impl IntoElement {
    icon_el(
        if open {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        },
        14.,
        s.text3,
    )
}

/// Floating dropdown popover anchored to the control column of a form row.
pub(super) fn popover_shell(s: &ExportStyle) -> Div {
    v_flex()
        .absolute()
        .top(px(42.))
        .left(px(84.))
        .right(px(0.))
        .p(px(6.))
        .rounded(px(11.))
        .bg(s.modal_bg)
        .shadow(s.popover_shadow.clone())
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub(super) fn popover_list() -> Scrollable<Div> {
    v_flex()
        .w_full()
        .max_h(px(168.))
        .gap(px(1.))
        .overflow_y_scrollbar()
}

pub(super) fn popover_row(
    s: &ExportStyle,
    key: &str,
    active: bool,
    hover: f32,
    locked: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .relative()
        .w_full()
        .flex_shrink_0()
        .h(px(32.))
        .px(px(9.))
        .gap(px(8.))
        .rounded(px(7.))
        .justify_between()
        .items_center()
        .bg(if active {
            s.selected
        } else {
            alpha_mul(s.hover, hover)
        })
        .when(!locked, |d| d.cursor_pointer())
}

pub(super) fn popover_item_left(
    s: &ExportStyle,
    icon: impl IntoElement,
    label: String,
    active: bool,
) -> Div {
    popover_item_left_with_sub(s, icon, label, None, active)
}

/// 浮层选项左区：主标签 + 可选极淡次级小字（如重名仓库的父目录名）。
pub(super) fn popover_item_left_with_sub(
    s: &ExportStyle,
    icon: impl IntoElement,
    label: String,
    sub: Option<String>,
    active: bool,
) -> Div {
    let mut name = h_flex().flex_1().min_w(px(0.)).gap(px(6.)).items_center().child(
        div()
            .flex_1()
            .min_w(px(0.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(12.5))
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(s.text)
            .child(label),
    );
    if let Some(sub) = sub {
        name = name.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .text_color(s.text3)
                .child(sub),
        );
    }
    h_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(7.))
        .items_center()
        .child(icon)
        .child(name)
}

pub(super) fn popover_check(s: &ExportStyle) -> impl IntoElement {
    icon_el(IconName::Check, 13., s.text)
}

pub(super) fn folder_icon(s: &ExportStyle) -> impl IntoElement {
    icon_el(IconName::Folder, 13., s.text2)
}

pub(super) fn pop_search_wrap(s: &ExportStyle, input: &Entity<InputState>) -> Div {
    h_flex()
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px(px(9.))
        .gap(px(6.))
        .rounded(px(7.))
        .bg(s.surface)
        .items_center()
        .child(icon_el(IconName::Search, 13., s.text3))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.))
                .text_color(s.text)
                .child(Input::new(input).appearance(false)),
        )
}

pub(super) fn pop_new_button(
    s: &ExportStyle,
    key: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .relative()
        .flex_shrink_0()
        .h(px(30.))
        .px(px(9.))
        .rounded(px(7.))
        .justify_center()
        .items_center()
        .bg(if hover > 0.01 && enabled {
            mix(s.surface, s.surface_hover, hover)
        } else {
            s.surface
        })
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if enabled {
            mix(s.text2, s.text, hover)
        } else {
            s.text3
        })
        .when(enabled, |d| d.cursor_pointer())
        .child(crate::i18n::t("+ 新建"))
}

pub(super) fn pop_new_input_shell(s: &ExportStyle, input: &Entity<InputState>) -> Div {
    h_flex()
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px(px(9.))
        .rounded(px(7.))
        .bg(s.modal_bg)
        .border_1()
        .border_color(s.border_focus)
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.))
                .text_color(s.text)
                .child(Input::new(input).appearance(false)),
        )
}

pub(super) fn pop_create_button(
    s: &ExportStyle,
    key: &str,
    label: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .relative()
        .flex_shrink_0()
        .h(px(30.))
        .px(px(10.))
        .rounded(px(7.))
        .items_center()
        .justify_center()
        .bg(if enabled {
            mix(s.ink, s.ink_hover, hover)
        } else {
            alpha_mul(s.ink, 0.55)
        })
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if enabled {
            s.ink_fg
        } else {
            alpha_mul(s.ink_fg, 0.8)
        })
        .when(enabled, |d| d.cursor_pointer())
        .child(label.to_string())
}

/// Folder picker row (root or subfolder) with optional tree indentation.
#[allow(clippy::too_many_arguments)]
pub(super) fn folder_row(
    s: &ExportStyle,
    key: &str,
    label: &str,
    indent: f32,
    active: bool,
    hover: f32,
    locked: bool,
) -> Stateful<Div> {
    folder_tree_row(s, key, label, indent, active, hover, locked, None, None, false)
}

/// 目录树行：固定宽度折叠槽 + 目录图标 + 仅当前目录名（绝不平摊斜杠路径）。
#[allow(clippy::too_many_arguments)]
pub(super) fn folder_tree_row(
    s: &ExportStyle,
    key: &str,
    label: &str,
    indent: f32,
    active: bool,
    hover: f32,
    locked: bool,
    chevron: Option<bool>,
    on_toggle: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    muted: bool,
) -> Stateful<Div> {
    let mut leading = h_flex()
        .flex_shrink_0()
        .w(px(16.))
        .h(px(20.))
        .items_center()
        .justify_center();
    if let Some(expanded) = chevron {
        let chevron_hover_bg = s.hover;
        let mut btn = div()
            .id(format!("{key}:toggle"))
            .w(px(16.))
            .h(px(20.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |st| st.bg(chevron_hover_bg))
            .child(icon_el(
                if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                11.,
                s.text3,
            ));
        if let Some(listener) = on_toggle {
            btn = btn.on_click(listener);
        }
        leading = leading.child(btn);
    }
    h_flex()
        .id(key.to_string())
        .relative()
        .w_full()
        .flex_shrink_0()
        .h(px(32.))
        .pl(px(indent))
        .pr(px(9.))
        .gap(px(5.))
        .rounded(px(7.))
        .justify_between()
        .items_center()
        .bg(if active {
            s.selected
        } else {
            alpha_mul(s.hover, hover)
        })
        .when(!locked, |d| d.cursor_pointer())
        .child(
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(5.))
                .items_center()
                .child(leading)
                .child(folder_icon(s))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.5))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if muted { s.text3 } else { s.text })
                        .child(label.to_string()),
                ),
        )
        .when(active, |d| d.child(icon_el(IconName::Check, 13., s.text)))
}

pub(super) fn pop_loading(s: &ExportStyle, text: &str) -> Div {
    h_flex()
        .w_full()
        .h(px(72.))
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(icon_el(IconName::LoaderCircle, 13., s.text3))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(s.text3)
                .child(text.to_string()),
        )
}

pub(super) fn pop_empty(s: &ExportStyle, text: &str) -> Div {
    div()
        .w_full()
        .py(px(14.))
        .px(px(8.))
        .text_center()
        .text_size(px(12.))
        .text_color(s.text3)
        .child(text.to_string())
}

/// Monochrome ink switch matching the primary CTA (export dialog only).
pub(super) fn mono_switch(s: &ExportStyle, on: bool) -> Div {
    div()
        .w(px(34.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded(px(RADIUS_PILL))
        .p(px(2.))
        .bg(if on { s.switch_on } else { s.switch_off })
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded(px(RADIUS_PILL))
                .bg(s.switch_knob)
                .shadow(s.knob_shadow.clone()),
        )
}

/// Light outlined secondary button shell (footer cancel / empty-state actions).
pub(super) fn secondary_button(
    s: &ExportStyle,
    key: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .relative()
        .h(px(33.))
        .px(px(14.))
        .rounded(px(8.))
        .border_1()
        .border_color(s.border_soft)
        .bg(alpha_mul(s.hover, if enabled { hover } else { 0. }))
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if enabled {
            mix(s.text2, s.text, hover)
        } else {
            s.text3
        })
        .when(enabled, |d| d.cursor_pointer())
}

/// Monochrome ink primary button shell (footer export).
pub(super) fn primary_button(
    s: &ExportStyle,
    key: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .relative()
        .h(px(33.))
        .px(px(18.))
        .rounded(px(8.))
        .bg(if enabled {
            mix(s.ink, s.ink_hover, hover)
        } else {
            alpha_mul(s.ink, 0.25)
        })
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if enabled { s.ink_fg } else { s.text3 })
        .when(enabled, |d| d.cursor_pointer())
}

/// Quiet footer aux text link ("Save as import file…").
pub(super) fn aux_link(
    s: &ExportStyle,
    key: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .relative()
        .py(px(4.))
        .items_center()
        .text_size(px(12.))
        .text_color(if enabled {
            mix(s.text3, s.text, hover)
        } else {
            s.text3
        })
        .when(enabled, |d| d.cursor_pointer())
}

pub(super) fn aux_text(s: &ExportStyle, text: String) -> Div {
    div()
        .min_w(px(0.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .py(px(4.))
        .text_size(px(12.))
        .text_color(s.text3)
        .child(text)
}
