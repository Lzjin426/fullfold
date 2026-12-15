//! Shared target-card primitives for the unified Quiet / Obsidian export dialog.
//!
//! Both tabs build their vault row, folder row, dropdown panels, search rows and
//! folder lists from these helpers, keeping structure, heights and spacing identical.

use super::*;
use crate::ui::select::{select_box, select_menu_panel, select_menu_row};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::Scrollable;

/// Card surface shared by Quiet / Obsidian target cards.
pub(super) fn target_card(p: &Palette) -> Div {
    v_flex()
        .flex_shrink_0()
        .rounded(px(RADIUS_CARD))
        .bg(p.subtle)
        .border_1()
        .border_color(p.divider)
        .p(px(11.))
        .gap(px(8.))
}

/// [62px label] + control row shared by both field rows.
pub(super) fn field_row(p: &Palette, label: &str, control: impl IntoElement) -> Div {
    h_flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex_shrink_0()
                .w(px(62.))
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child(label.to_string()),
        )
        .child(control)
}

/// Single-line select row used for both target vault and destination folder.
pub(super) fn target_select_box(p: &Palette, id: &str, enabled: bool, hover: f32) -> Stateful<Div> {
    select_box(p, id, enabled, hover)
}

/// Dropdown menu panel (vault switcher / Quiet library switcher).
pub(super) fn menu_panel(p: &Palette) -> Scrollable<Div> {
    select_menu_panel(p)
}

/// Dropdown menu row (vault switcher / Quiet library switcher).
pub(super) fn menu_row(p: &Palette, key: &str, active: bool, hover: f32) -> Stateful<Div> {
    select_menu_row(p, key, active, hover)
}

/// Expanded folder picker panel inside the target card.
pub(super) fn picker_panel(p: &Palette) -> Div {
    v_flex()
        .w_full()
        .gap(px(6.))
        .p(px(8.))
        .rounded(px(RADIUS_CONTROL))
        .bg(p.canvas)
        .border_1()
        .border_color(p.border)
}

/// Folder picker search input row.
pub(super) fn picker_search_row(p: &Palette, input: &Entity<InputState>) -> Div {
    h_flex()
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(RADIUS_CONTROL))
        .bg(p.subtle)
        .border_1()
        .border_color(p.divider)
        .items_center()
        .child(icon_el(IconName::Search, 12., p.text_tertiary))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(Input::new(input).appearance(false)),
        )
}

/// Inline circular clear button shown inside the folder search row.
pub(super) fn search_clear_button(
    p: &Palette,
    key: &str,
    hover: f32,
) -> Stateful<Div> {
    div()
        .id(key.to_string())
        .w(px(18.))
        .h(px(18.))
        .rounded(px(RADIUS_CHIP))
        .bg(alpha_mul(p.hover, hover))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon_el(IconName::X, 10., p.text_tertiary))
}

/// Compact "new subfolder" trigger shown beside the folder search input.
pub(super) fn new_folder_button(
    p: &Palette,
    key: &str,
    hover: f32,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(key.to_string())
        .relative()
        .flex_shrink_0()
        .h(px(30.))
        .px(px(9.))
        .gap(px(4.))
        .rounded(px(RADIUS_CONTROL))
        .bg(alpha_mul(p.hover, hover))
        .flex()
        .items_center()
        .text_size(px(11.5))
        .text_color(if enabled {
            p.text_secondary
        } else {
            p.text_tertiary
        })
        .when(enabled, |d| d.cursor_pointer())
        .child(icon_el(
            IconName::FolderPlus,
            12.,
            if enabled { p.text_secondary } else { p.text_tertiary },
        ))
        .child(crate::i18n::t("新建子文件夹"))
}

/// Shell of the inline "new subfolder" form (parent context + input/buttons row).
pub(super) fn new_folder_form(p: &Palette, parent_ctx: String) -> Div {
    v_flex()
        .w_full()
        .gap(px(6.))
        .p(px(8.))
        .rounded(px(RADIUS_CONTROL))
        .bg(p.subtle)
        .border_1()
        .border_color(p.divider)
        .child(
            div()
                .text_size(px(11.))
                .text_color(p.text_tertiary)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(parent_ctx),
        )
}

/// Folder picker row (root or subfolder); tree indentation and status stay shared.
#[allow(clippy::too_many_arguments)]
pub(super) fn picker_row(
    p: &Palette,
    key: &str,
    label: &str,
    indent: f32,
    active: bool,
    hover: f32,
    root: bool,
    locked: bool,
) -> Stateful<Div> {
    h_flex()
        .id(key.to_string())
        .h(px(28.))
        .flex_shrink_0()
        .pl(px(indent))
        .pr(px(8.))
        .gap(px(6.))
        .rounded(px(RADIUS_CHIP))
        .bg(if active {
            p.accent_soft
        } else {
            alpha_mul(p.hover, hover)
        })
        .items_center()
        .when(!locked, |d| d.cursor_pointer())
        .child(icon_el(
            if root { IconName::Folders } else { IconName::Folder },
            12.,
            if active { p.accent } else { p.text_secondary },
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(p.text)
                .child(label.to_string()),
        )
        .when(active, |d| d.child(icon_el(IconName::Check, 12., p.accent)))
}

/// Folder picker loading state.
pub(super) fn picker_loading(p: &Palette, text: &str) -> Div {
    h_flex()
        .h(px(84.))
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(icon_el(IconName::LoaderCircle, 13., p.text_tertiary))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(p.text_tertiary)
                .child(text.to_string()),
        )
}

/// Folder picker empty state (single centred line, matching Obsidian).
pub(super) fn picker_empty(p: &Palette, text: &str) -> Div {
    div()
        .h(px(56.))
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .text_color(p.text_tertiary)
        .child(text.to_string())
}

/// Single-line card hint shared by both target cards.
pub(super) fn card_hint(p: &Palette, text: String) -> Div {
    div()
        .h(px(16.))
        .w_full()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(11.))
        .line_height(relative(1.45))
        .text_color(p.text_tertiary)
        .child(text)
}
