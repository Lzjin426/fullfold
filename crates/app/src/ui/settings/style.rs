//! Oil-UI-Pro settings visual tokens (light / dark), 1:1 with
//! `fullfold-settings-oil-pro-v2.html` and same visual language as the unified
//! export dialog (monochrome ink switch, neutral segmented control, soft group
//! surfaces, white-card navigation).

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
pub(crate) struct SettingsStyle {
    pub modal_bg: Hsla,
    pub rail_bg: Hsla,
    pub group_bg: Hsla,
    pub control_bg: Hsla,
    pub seg_bg: Hsla,
    pub seg_active: Hsla,
    pub divider: Hsla,
    pub border_soft: Hsla,
    pub border_focus: Hsla,
    pub text_strong: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub hover: Hsla,
    pub nav_active_bg: Hsla,
    pub ink: Hsla,
    pub ink_hover: Hsla,
    pub ink_fg: Hsla,
    pub switch_off: Hsla,
    pub switch_on: Hsla,
    pub switch_knob: Hsla,
    pub warn_text: Hsla,
    pub danger: Hsla,
    pub danger_hover: Hsla,
    pub ok_dot: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
    pub popover_shadow: Vec<BoxShadow>,
    pub nav_shadow: Vec<BoxShadow>,
    pub seg_thumb_shadow: Vec<BoxShadow>,
    pub knob_shadow: Vec<BoxShadow>,
}

impl SettingsStyle {
    pub(crate) fn for_palette(is_dark: bool) -> Self {
        if is_dark {
            Self {
                modal_bg: hex(0x1C1D21),
                rail_bg: hex(0x16171B),
                group_bg: hex(0x23252B),
                control_bg: hex(0x2B2E36),
                seg_bg: hex(0x18191D),
                seg_active: hex(0x2E3139),
                divider: with_alpha(0xFFFFFF, 0.07),
                border_soft: with_alpha(0xFFFFFF, 0.10),
                border_focus: with_alpha(0xFFFFFF, 0.30),
                text_strong: hex(0xF2F4F8),
                text: hex(0xE2E5EC),
                text2: hex(0x9BA2B0),
                text3: hex(0x6C7380),
                hover: with_alpha(0xFFFFFF, 0.055),
                nav_active_bg: hex(0x262830),
                ink: hex(0xEEF0F4),
                ink_hover: hex(0xFFFFFF),
                ink_fg: hex(0x141518),
                switch_off: hex(0x3A3D46),
                switch_on: hex(0xEEF0F4),
                switch_knob: hex(0x16171A),
                warn_text: hex(0xFBBF24),
                danger: hex(0xF87171),
                danger_hover: hex(0xFCA5A5),
                ok_dot: hex(0x4ADE80),
                dialog_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.58), 0., 26., 60., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.09), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.54), 0., 16., 38., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.10), 0., 0., 0., 1.),
                ],
                nav_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.40), 0., 1., 3., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.08), 0., 0., 0., 0.5),
                ],
                seg_thumb_shadow: vec![shadow(hsla(0., 0., 0., 0.42), 0., 1., 3., 0.)],
                knob_shadow: vec![shadow(hsla(0., 0., 0., 0.22), 0., 1., 2., 0.)],
            }
        } else {
            Self {
                modal_bg: hex(0xFFFFFF),
                rail_bg: hex(0xF5F6F8),
                group_bg: hex(0xF6F7F9),
                control_bg: hex(0xFFFFFF),
                seg_bg: hex(0xE9ECF0),
                seg_active: hex(0xFFFFFF),
                divider: with_alpha(0x0F172A, 0.065),
                border_soft: with_alpha(0x0F172A, 0.09),
                border_focus: with_alpha(0x0F172A, 0.28),
                text_strong: hex(0x14161A),
                text: hex(0x22262E),
                text2: hex(0x5D6472),
                text3: hex(0x8C93A0),
                hover: with_alpha(0x0F172A, 0.045),
                nav_active_bg: hex(0xFFFFFF),
                ink: hex(0x18181B),
                ink_hover: hex(0x2C2D33),
                ink_fg: hex(0xFFFFFF),
                switch_off: hex(0xD2D6DF),
                switch_on: hex(0x18181B),
                switch_knob: hex(0xFFFFFF),
                warn_text: hex(0xB45309),
                danger: hex(0xDC2626),
                danger_hover: hex(0xEF4444),
                ok_dot: hex(0x16A34A),
                dialog_shadow: vec![
                    shadow(with_alpha(0x0F172A, 0.15), 0., 22., 54., 0.),
                    shadow(with_alpha(0x0F172A, 0.05), 0., 4., 12., 0.),
                    shadow(with_alpha(0x0F172A, 0.075), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(with_alpha(0x0F172A, 0.14), 0., 12., 30., 0.),
                    shadow(with_alpha(0x0F172A, 0.06), 0., 2., 6., 0.),
                    shadow(with_alpha(0x0F172A, 0.08), 0., 0., 0., 1.),
                ],
                nav_shadow: vec![
                    shadow(with_alpha(0x0F172A, 0.08), 0., 1., 2.5, 0.),
                    shadow(with_alpha(0x0F172A, 0.05), 0., 0., 0., 0.5),
                ],
                seg_thumb_shadow: vec![shadow(with_alpha(0x0F172A, 0.09), 0., 1., 2., 0.)],
                knob_shadow: vec![shadow(hsla(0., 0., 0., 0.22), 0., 1., 2., 0.)],
            }
        }
    }
}
