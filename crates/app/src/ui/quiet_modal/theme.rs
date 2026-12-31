//! Oil-UI-Pro export dialog visual tokens (light / dark), 1:1 with
//! `fullfold-export-oil-pro-v1.html`. Scoped to the unified export dialog so the
//! rest of the app keeps its existing palette untouched.

use crate::palette::with_alpha;
use gpui_kit::*;

fn hex(v: u32) -> Hsla {
    gpui_kit::rgb(v).into()
}

fn shadow(color: Hsla, x: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

#[derive(Clone)]
pub(crate) struct ExportStyle {
    pub is_dark: bool,
    pub modal_bg: Hsla,
    pub tile_bg: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub divider: Hsla,
    pub border_soft: Hsla,
    pub border_focus: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub key_bg: Hsla,
    pub accent: Hsla,
    pub sel_bg: Hsla,
    pub ink: Hsla,
    pub ink_hover: Hsla,
    pub ink_fg: Hsla,
    pub badge_bg: Hsla,
    pub quiet: Hsla,
    pub obsidian: Hsla,
    pub folder: Hsla,
    pub pdf: Hsla,
    pub scrim: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
    pub popover_shadow: Vec<BoxShadow>,
}

pub(crate) fn note_brand_colors(dark: bool) -> (Hsla, Hsla) {
    if dark {
        (hex(0x60A5FA), hex(0xA78BFA))
    } else {
        (hex(0x2679FF), hex(0x8957EE))
    }
}

impl ExportStyle {
    pub(crate) fn for_palette(is_dark: bool) -> Self {
        let (quiet, obsidian) = note_brand_colors(is_dark);
        let style = crate::ui::settings_modal::SettingsStyle::for_palette(is_dark);
        if is_dark {
            Self {
                is_dark,
                modal_bg: style.modal_bg,
                tile_bg: style.group_bg,
                surface: style.modal_bg,
                surface_hover: hex(0x34383F),
                divider: with_alpha(0xFFFFFF, 0.07),
                border_soft: style.border_soft,
                border_focus: style.border_focus,
                text: hex(0xEEF0F4),
                text2: hex(0xB7B8BE),
                text3: hex(0xA4A7AE),
                hover: with_alpha(0xFFFFFF, 0.055),
                selected: with_alpha(0xFFFFFF, 0.09),
                key_bg: hex(0x34383F),
                accent: hex(0x82B8FF),
                sel_bg: hex(0x2C405A),
                ink: hex(0xF1F3F7),
                ink_hover: hex(0xFFFFFF),
                ink_fg: hex(0x141518),
                badge_bg: with_alpha(0xFFFFFF, 0.08),
                quiet,
                obsidian,
                folder: hex(0x38BDF8),
                pdf: crate::palette::Palette::dark().danger,
                scrim: hsla(0., 0., 0., crate::ui::shared::modal_shell::scrim_alpha(is_dark)),
                dialog_shadow: style.dialog_shadow,
                popover_shadow: style.popover_shadow,
            }
        } else {
            Self {
                is_dark,
                modal_bg: style.modal_bg,
                tile_bg: style.group_bg,
                surface: style.modal_bg,
                surface_hover: hex(0xECEEF2),
                divider: with_alpha(0x253650, 0.07),
                border_soft: style.border_soft,
                border_focus: style.border_focus,
                text: hex(0x18191C),
                text2: hex(0x555B66),
                text3: hex(0x737986),
                hover: with_alpha(0x1B232F, 0.04),
                selected: with_alpha(0x0F172A, 0.065),
                key_bg: hex(0xF3F5F8),
                accent: hex(0x236BD3),
                sel_bg: hex(0xEAF2FF),
                ink: hex(0x18181C),
                ink_hover: hex(0x2C2D33),
                ink_fg: hex(0xFFFFFF),
                badge_bg: with_alpha(0x0F172A, 0.055),
                quiet,
                obsidian,
                folder: hex(0x368FEE),
                pdf: crate::palette::Palette::light().danger,
                scrim: hsla(0., 0., 0., crate::ui::shared::modal_shell::scrim_alpha(is_dark)),
                dialog_shadow: style.dialog_shadow,
                popover_shadow: style.popover_shadow,
            }
        }
    }
}
