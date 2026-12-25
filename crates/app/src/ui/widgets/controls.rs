//! Shared tactile surfaces. Callers own semantic colors and action handlers.
use super::*;
use gpui_kit::component::v_flex;
use crate::palette::{RADIUS_BUTTON, with_alpha};

/// 浮出面板外壳（图标选择器等紧凑浮层）：卡片圆角 + 菜单底 + 细边 + 浮层阴影。
pub(crate) fn floating_panel_shell(p: &Palette) -> Div {
    v_flex()
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(crate::palette::menu_surface(p))
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
        .occlude()
}

/// 紧凑输入壳（搜索 / 自定义 Emoji）：调用方在内部放 `Input::new(...).appearance(false)`。
pub(crate) fn compact_field_shell(p: &Palette, focused: bool) -> Div {
    h_flex()
        .h(px(crate::ui::metrics::icon_picker::SEARCH_H))
        .px(px(crate::ui::metrics::SPACE_8))
        .gap(px(crate::ui::metrics::SPACE_6))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .bg(if focused { p.subtle } else { alpha_mul(p.hover, 0.75) })
        .border_1()
        .border_color(if focused { p.accent } else { p.border })
        .items_center()
}

/// 可着色图标选择格（32×31）：悬停轻底，选中用语义色浅底与同色细环。
pub(crate) fn tone_pick_shell(
    key: impl Into<String>,
    tone: Hsla,
    active: bool,
    hover: f32,
    p: &Palette,
) -> Stateful<Div> {
    let key = key.into();
    let h = hover.clamp(0., 1.);
    div()
        .id(key)
        .flex_shrink_0()
        .w(px(crate::ui::metrics::icon_picker::PICK_W))
        .h(px(crate::ui::metrics::icon_picker::PICK_H))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active {
            alpha_mul(tone, 0.13)
        } else if h > 0.001 {
            alpha_mul(p.hover, 0.8 * h)
        } else {
            crate::palette::transparent()
        })
        .border_1()
        .border_color(if active {
            alpha_mul(tone, 0.24)
        } else {
            crate::palette::transparent()
        })
        .focusable()
        .tab_index(0)
        .focus_visible(move |s| s.bg(alpha_mul(p.accent_soft, 0.9)))
}

/// 柔和语义色点（22×22 命中区，19px 选中环，15px 圆点）。
pub(crate) fn color_dot_shell(
    key: impl Into<String>,
    tone: Hsla,
    active: bool,
    hover: f32,
    p: &Palette,
) -> Stateful<Div> {
    let key = key.into();
    let h = hover.clamp(0., 1.);
    div()
        .id(key)
        .w(px(crate::ui::metrics::icon_picker::DOT_HIT))
        .h(px(crate::ui::metrics::icon_picker::DOT_HIT))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(alpha_mul(p.hover, 0.7 * h))
        .focusable()
        .tab_index(0)
        .focus_visible(move |s| s.bg(alpha_mul(p.accent_soft, 0.9)))
        .child(
            div()
                .w(px(19.))
                .h(px(19.))
                .rounded_full()
                .border_1()
                .border_color(if active {
                    tone
                } else {
                    crate::palette::transparent()
                })
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(crate::ui::metrics::icon_picker::DOT))
                        .h(px(crate::ui::metrics::icon_picker::DOT))
                        .rounded_full()
                        .bg(tone),
                ),
        )
}

pub(crate) fn button_surface(key: &str, dark: bool, raised: bool, enabled: bool) -> Stateful<Div> {
    let mut btn = h_flex()
        .id(key.to_owned())
        .relative()
        .flex_shrink_0()
        .h(px(metrics::CONTROL_STD))
        .px(px(metrics::BUTTON_PAD))
        .rounded(px(RADIUS_BUTTON))
        .items_center()
        .justify_center()
        .gap(px(metrics::SPACE_6))
        .text_size(px(metrics::CONTROL_FONT))
        .font_weight(FontWeight::MEDIUM)
        .when(raised && enabled, |d| d.shadow(seg_thumb_shadow(dark)))
        .when(enabled, |d| d.cursor_pointer().active(|d| d.opacity(0.8)));
    #[cfg(feature = "devtools")]
    { btn = btn.child(crate::devtools::named_rect_probe(key)); }
    btn
}

pub(crate) fn text_button(
    p: &Palette,
    key: &str,
    kind: TextButtonKind,
    hover: f32,
) -> Stateful<Div> {
    let (bg, fg, border) = text_button_style(p, kind, hover);
    button_surface(key, p.is_dark, border.is_some(), true)
        .bg(bg)
        .text_color(fg)
        .when_some(border, |d, c| d.border_1().border_color(c))
}

pub(crate) struct SwitchColors {
    pub switch_off: Hsla,
    pub switch_off_border: Hsla,
    pub switch_off_knob: Hsla,
    switch_on: Hsla,
    switch_knob: Hsla,
}

impl SwitchColors {
    pub(crate) fn new(dark: bool) -> Self {
        Self {
            switch_off: rgb(if dark { 0x4c4c54 } else { 0xadadb5 }).into(),
            switch_off_border: if dark {
                with_alpha(0xffffff, 0.18)
            } else {
                with_alpha(0, 0.10)
            },
            switch_off_knob: white(),
            switch_on: rgb(if dark { 0xeeeef0 } else { 0x1d1d1f }).into(),
            switch_knob: if dark { rgb(0x18181a).into() } else { white() },
        }
    }
}

pub(crate) fn toggle_switch(p: &Palette, on: bool) -> Div {
    ink_toggle(p.is_dark, on)
}

pub(crate) fn ink_toggle(dark: bool, on: bool) -> Div {
    let s = SwitchColors::new(dark);
    let track = if on { s.switch_on } else { s.switch_off };
    let border = if on {
        crate::palette::transparent()
    } else {
        s.switch_off_border
    };
    let knob = if on { s.switch_knob } else { s.switch_off_knob };
    div()
        .w(px(33.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded(px(crate::palette::RADIUS_PILL))
        .border_1()
        .border_color(border)
        .p(px(1.))
        .bg(track)
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded(px(crate::palette::RADIUS_PILL))
                .bg(knob)
                .shadow(seg_thumb_shadow(dark)),
        )
}

/// Inline feedback lives inside its parent surface, without a second panel.
pub(crate) fn inline_status(p: &Palette, tone: Hsla, text: impl Into<String>) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(metrics::SPACE_8))
        .child(icon_el(IconName::CircleAlert, metrics::ICON_ROW, tone))
        .child(
            t_caption()
                .flex_1()
                .min_w(px(0.))
                .text_color(p.text_secondary)
                .child(text.into()),
        )
}

/// 纯视觉复选框；点击交互由外层标签/行承载。
pub(crate) fn checkbox_visual(checked: bool, p: &Palette) -> Div {
    div()
        .w(px(metrics::ICON_TOOLBAR))
        .h(px(metrics::ICON_TOOLBAR))
        .flex_shrink_0()
        .rounded(px(4.))
        .border_1()
        .border_color(if checked { p.accent } else { p.border })
        .bg(if checked { p.accent } else { p.canvas })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| d.child(icon_el(IconName::Check, 11., white())))
}
