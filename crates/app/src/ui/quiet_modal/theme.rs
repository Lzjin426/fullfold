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
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub seg_bg: Hsla,
    pub seg_active: Hsla,
    pub divider: Hsla,
    pub border_soft: Hsla,
    pub border_focus: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub ink: Hsla,
    pub ink_hover: Hsla,
    pub ink_fg: Hsla,
    pub switch_off: Hsla,
    pub switch_on: Hsla,
    pub switch_knob: Hsla,
    pub badge_bg: Hsla,
    pub quiet: Hsla,
    pub obsidian: Hsla,
    pub scrim: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
    pub popover_shadow: Vec<BoxShadow>,
    pub active_tab_shadow: Vec<BoxShadow>,
    pub knob_shadow: Vec<BoxShadow>,
}

impl ExportStyle {
    pub(super) fn for_palette(is_dark: bool) -> Self {
        if is_dark {
            Self {
                modal_bg: hex(0x1C1D21),
                surface: hex(0x24262C),
                surface_hover: hex(0x2B2D35),
                seg_bg: hex(0x151619),
                seg_active: hex(0x282A31),
                divider: with_alpha(0xFFFFFF, 0.08),
                border_soft: with_alpha(0xFFFFFF, 0.10),
                border_focus: with_alpha(0xFFFFFF, 0.30),
                text: hex(0xEEF0F4),
                text2: hex(0x9CA3B0),
                text3: hex(0x6C7380),
                hover: with_alpha(0xFFFFFF, 0.055),
                selected: with_alpha(0xFFFFFF, 0.09),
                ink: hex(0xF1F3F7),
                ink_hover: hex(0xFFFFFF),
                ink_fg: hex(0x141518),
                switch_off: hex(0x3A3D46),
                switch_on: hex(0xEEF0F4),
                switch_knob: hex(0x16171A),
                badge_bg: with_alpha(0xFFFFFF, 0.08),
                quiet: hex(0x60A5FA),
                obsidian: hex(0xA78BFA),
                scrim: hsla(0., 0., 0., 0.42),
                dialog_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.58), 0., 26., 60., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.09), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.54), 0., 16., 38., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.10), 0., 0., 0., 1.),
                ],
                active_tab_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.45), 0., 1., 3., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.08), 0., 0., 0., 0.5),
                ],
                knob_shadow: vec![shadow(hsla(0., 0., 0., 0.22), 0., 1., 2.5, 0.)],
            }
        } else {
            Self {
                modal_bg: hex(0xFFFFFF),
                surface: hex(0xF4F5F7),
                surface_hover: hex(0xECEEF2),
                seg_bg: hex(0xF1F2F5),
                seg_active: hex(0xFFFFFF),
                divider: with_alpha(0x0F172A, 0.075),
                border_soft: with_alpha(0x0F172A, 0.09),
                border_focus: with_alpha(0x0F172A, 0.28),
                text: hex(0x16181D),
                text2: hex(0x5B6270),
                text3: hex(0x8C93A0),
                hover: with_alpha(0x0F172A, 0.045),
                selected: with_alpha(0x0F172A, 0.065),
                ink: hex(0x18181B),
                ink_hover: hex(0x2C2D33),
                ink_fg: hex(0xFFFFFF),
                switch_off: hex(0xD6DAE2),
                switch_on: hex(0x18181B),
                switch_knob: hex(0xFFFFFF),
                badge_bg: with_alpha(0x0F172A, 0.055),
                quiet: hex(0x3B82F6),
                obsidian: hex(0x7C3AED),
                scrim: with_alpha(0x0F172A, 0.14),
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
                active_tab_shadow: vec![
                    shadow(with_alpha(0x0F172A, 0.09), 0., 1., 2.5, 0.),
                    shadow(with_alpha(0x0F172A, 0.05), 0., 0., 0., 0.5),
                ],
                knob_shadow: vec![shadow(hsla(0., 0., 0., 0.22), 0., 1., 2.5, 0.)],
            }
        }
    }
}
