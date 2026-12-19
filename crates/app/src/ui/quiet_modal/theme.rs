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
pub(super) struct ExportStyle {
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
    pub switch_off: Hsla,
    pub switch_on: Hsla,
    pub switch_knob: Hsla,
    pub badge_bg: Hsla,
    pub quiet: Hsla,
    pub obsidian: Hsla,
    pub folder: Hsla,
    pub scrim: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
    pub popover_shadow: Vec<BoxShadow>,
    pub knob_shadow: Vec<BoxShadow>,
}

impl ExportStyle {
    pub(super) fn for_palette(is_dark: bool) -> Self {
        if is_dark {
            Self {
                modal_bg: hex(0x1E2024),
                tile_bg: hex(0x30333A),
                surface: hex(0x292C32),
                surface_hover: hex(0x34383F),
                divider: with_alpha(0xFFFFFF, 0.07),
                border_soft: with_alpha(0xFFFFFF, 0.10),
                border_focus: with_alpha(0xFFFFFF, 0.30),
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
                switch_off: with_alpha(0x888993, 0.33),
                switch_on: hex(0xEEF0F4),
                switch_knob: hex(0x16171A),
                badge_bg: with_alpha(0xFFFFFF, 0.08),
                quiet: hex(0x60A5FA),
                obsidian: hex(0xA78BFA),
                folder: hex(0x38BDF8),
                scrim: hsla(0., 0., 0., 0.48),
                dialog_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.58), 0., 26., 60., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.09), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.54), 0., 16., 38., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.10), 0., 0., 0., 1.),
                ],
                knob_shadow: vec![shadow(hsla(0., 0., 0., 0.22), 0., 1., 2.5, 0.)],
            }
        } else {
            Self {
                modal_bg: hex(0xFFFFFF),
                tile_bg: hex(0xFFFFFF),
                surface: hex(0xF6F7F9),
                surface_hover: hex(0xECEEF2),
                divider: with_alpha(0x253650, 0.07),
                border_soft: with_alpha(0x27384B, 0.09),
                border_focus: with_alpha(0x0F172A, 0.28),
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
                switch_off: with_alpha(0x888993, 0.33),
                switch_on: hex(0x18181C),
                switch_knob: hex(0xFFFFFF),
                badge_bg: with_alpha(0x0F172A, 0.055),
                quiet: hex(0x2679FF),
                obsidian: hex(0x8957EE),
                folder: hex(0x368FEE),
                scrim: hsla(0., 0., 0., 0.28),
                dialog_shadow: vec![
                    shadow(with_alpha(0x0F172A, 0.16), 0., 22., 54., 0.),
                    shadow(with_alpha(0x0F172A, 0.06), 0., 4., 12., 0.),
                    shadow(with_alpha(0x0F172A, 0.075), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(with_alpha(0x0F172A, 0.14), 0., 12., 32., 0.),
                    shadow(with_alpha(0x0F172A, 0.06), 0., 2., 6., 0.),
                    shadow(with_alpha(0x0F172A, 0.075), 0., 0., 0., 1.),
                ],
                knob_shadow: vec![shadow(hsla(0., 0., 0., 0.22), 0., 1., 2.5, 0.)],
            }
        }
    }
}
