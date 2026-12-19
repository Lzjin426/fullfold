//! Shared oil-ui-pro primitives for the unified Quiet / Obsidian export dialog.
//!
//! Layout, surfaces, dropdown triggers, popovers, switches and footer actions all
//! come from this module so both tabs stay visually identical and 0px-jump on swap.

use super::*;
use crate::palette::{mix, transparent, RADIUS_PILL};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::{Scrollable, ScrollableElement};

pub(super) const FORM_KEY_W: f32 = 60.0;
pub(super) const FORM_KEY_FONT: f32 = 12.0;
pub(super) const FORM_KEY_GAP: f32 = 7.0;
pub(super) const FORM_ROW_H: f32 = 43.0;
pub(super) const TITLE_KEY_W: f32 = 66.0;
pub(super) const TRIGGER_H: f32 = 31.0;
pub(super) const TRIGGER_PAD_X: f32 = 6.0;

/// Blueprint icon brand helper (Quiet hippo line-art / Simple Icons Obsidian).
pub(super) fn brand_icon(target: ExportTarget, color: Hsla) -> AnyElement {
    match target {
        ExportTarget::Quiet => quiet_hippo_icon(15., color, 1.0).into_any_element(),
        ExportTarget::Obsidian => obsidian_icon(14.5, color).into_any_element(),
        ExportTarget::Folder => icon_el(IconName::Folder, 15., color).into_any_element(),
    }
}

/// 共用白色分组：导出标题 / 目标 / 目录同一容器，行间以细线分隔。
pub(super) fn export_group(s: &ExportStyle) -> Div {
    v_flex()
        .w_full()
        .flex_shrink_0()
        .rounded(px(12.))
        .bg(s.tile_bg)
        .border_1()
        .border_color(s.border_soft)
        .px(px(12.))
}

/// 固定宽度的字段名标签列。
pub(super) fn form_label(s: &ExportStyle, label: &str, width: f32) -> Div {
    div()
        .flex_shrink_0()
        .w(px(width))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(FORM_KEY_FONT))
        .text_color(s.text2)
        .child(label.to_string())
}

/// Horizontal form row: fixed key column + control, hairline separator on top.
pub(super) fn form_row(s: &ExportStyle, label: &str, control: impl IntoElement) -> Div {
    h_flex()
        .relative()
        .w_full()
        .flex_shrink_0()
        .min_h(px(FORM_ROW_H))
        .items_center()
        .gap(px(FORM_KEY_GAP))
        .border_t_1()
        .border_color(s.divider)
        .child(form_label(s, label, FORM_KEY_W))
        .child(control)
}

/// Flat select trigger (31px): transparent at rest, hover/open tint, aligned to the value column.
pub(super) fn trigger_shell(
    s: &ExportStyle,
    id: &str,
    _open: bool,
    enabled: bool,
    hover: f32,
) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(px(TRIGGER_H))
        .px(px(TRIGGER_PAD_X))
        .gap(px(FORM_KEY_GAP))
        .justify_between()
        .items_center()
        .rounded(px(6.))
        .bg(if hover > 0.01 && enabled {
            alpha_mul(s.hover, hover)
        } else {
            transparent()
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
        .gap(px(FORM_KEY_GAP))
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
        .left(px(FORM_KEY_W + FORM_KEY_GAP))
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

/// 行内目录选择面板的滚动容器（对齐主稿 `.nodes`：顶部细线外置，32vh 内滚动）。
pub(super) fn inline_folder_nodes(max_h: f32) -> Scrollable<Div> {
    v_flex()
        .w_full()
        .max_h(px(max_h))
        .py(px(9.))
        .overflow_y_scrollbar()
}

/// 行内目录面板顶部搜索框：32px 高、8px 圆角、聚焦蓝边与柔环。
pub(super) fn folder_search_field(
    s: &ExportStyle,
    input: &Entity<InputState>,
    focused: bool,
) -> Div {
    h_flex()
        .relative()
        .w_full()
        .h(px(32.))
        .px(px(10.))
        .gap(px(8.))
        .rounded(px(8.))
        .bg(if focused { s.modal_bg } else { s.key_bg })
        .border_1()
        .border_color(if focused { s.accent } else { transparent() })
        .when(focused, |d| {
            d.shadow(vec![BoxShadow {
                color: alpha_mul(s.accent, 0.12),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }])
        })
        .items_center()
        .child(icon_el(IconName::Search, 16., s.text3))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(13.))
                .text_color(s.text)
                .child(Input::new(input).appearance(false)),
        )
}

/// 行内目录面板顶部搜索行：搜索框占满剩余宽度，右侧保留「+ 新建」入口。
pub(super) fn folder_search_row(
    s: &ExportStyle,
    input: &Entity<InputState>,
    focused: bool,
    trailing: impl IntoElement,
) -> Div {
    h_flex()
        .w_full()
        .gap(px(6.))
        .items_center()
        .mb(px(6.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(folder_search_field(s, input, focused)),
        )
        .child(trailing)
}

/// 行内目录面板「+ 新建」按钮：沿用原软件入口能力，高度对齐新搜索框。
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
        .h(px(32.))
        .px(px(10.))
        .rounded(px(8.))
        .justify_center()
        .items_center()
        .bg(if enabled {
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
    let mut left = h_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(7.))
        .items_center();
    if let Some(expanded) = chevron {
        let chevron_hover_bg = s.hover;
        let mut btn = div()
            .id(format!("{key}:toggle"))
            .flex_shrink_0()
            .w(px(13.))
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
                12.,
                s.text3,
            ));
        if let Some(listener) = on_toggle {
            btn = btn.on_click(listener);
        }
        left = left.child(btn);
    }
    // 折叠箭头占用目录左侧缩进槽，保持同层目录图标对齐。
    let pad_left = if chevron.is_some() {
        (indent - 20.0).max(0.0)
    } else {
        indent
    };
    let text_color = if active {
        s.accent
    } else if muted {
        s.text3
    } else {
        s.text
    };
    let icon_color = if active { s.accent } else { s.text2 };
    h_flex()
        .id(key.to_string())
        .relative()
        .w_full()
        .flex_shrink_0()
        .h(px(27.))
        .pl(px(pad_left))
        .pr(px(7.))
        .rounded(px(6.))
        .justify_between()
        .items_center()
        .bg(if active {
            s.sel_bg
        } else {
            alpha_mul(s.hover, hover)
        })
        .when(!locked, |d| d.cursor_pointer())
        .child(
            left.child(icon_el(IconName::Folder, 15., icon_color))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(text_color)
                        .child(label.to_string()),
                ),
        )
        .when(active, |d| d.child(icon_el(IconName::Check, 15., s.accent)))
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
        .p(px(10.))
        .text_center()
        .text_size(px(11.5))
        .text_color(s.text3)
        .child(text.to_string())
}

/// Monochrome ink switch matching the primary CTA (export dialog only).
pub(super) fn mono_switch(s: &ExportStyle, on: bool) -> Div {
    div()
        .w(px(32.))
        .h(px(19.))
        .flex_shrink_0()
        .rounded(px(12.))
        .p(px(2.))
        .bg(if on { s.switch_on } else { s.switch_off })
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .child(
            div()
                .w(px(15.))
                .h(px(15.))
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
        .h(px(29.))
        .min_w(px(62.))
        .px(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(s.border_soft)
        .bg(mix(s.modal_bg, s.surface_hover, if enabled { hover } else { 0. }))
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if enabled {
            mix(s.text, s.ink, hover)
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
        .h(px(29.))
        .min_w(px(62.))
        .px(px(12.))
        .rounded(px(10.))
        .bg(if enabled {
            mix(s.ink, s.ink_hover, hover)
        } else {
            alpha_mul(s.ink, 0.25)
        })
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(12.5))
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
        .py(px(1.))
        .items_center()
        .text_size(px(11.5))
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
        .text_size(px(11.5))
        .text_color(s.text3)
        .child(text)
}
