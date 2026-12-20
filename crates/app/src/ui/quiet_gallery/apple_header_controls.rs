//! iCloud 照片顶栏共享控件原语：视图分段标签、面包屑芯片与胶囊文字按钮。

use super::*;
use fullfold_core::apple_photos::ApplePhotosView;

pub(super) fn apple_view_seg_shell(p: &crate::palette::Palette) -> Div {
    h_flex()
        .relative()
        .p(px(metrics::SPACE_2))
        .gap(px(metrics::SPACE_2))
        .rounded(px(crate::palette::RADIUS_TROUGH))
        .bg(crate::palette::seg_trough(p))
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., if p.is_dark { 0.22 } else { 0.055 }),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        }])
}

fn apple_view_seg_thumb_shadow(p: &crate::palette::Palette) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., if p.is_dark { 0.28 } else { 0.09 }),
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.5),
        spread_radius: px(0.),
        inset: false,
    }]
}

impl AppView {
    pub(super) fn apple_view_tab(
        &self,
        view: ApplePhotosView,
        id: &'static str,
        label: &'static str,
        icon: IconName,
        count: usize,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let active = self.quiet.apple.view == view;
        let hover = self.hover_value(id);
        let tab = h_flex()
            .relative()
            .id(id)
            .h(px(28.))
            .px(px(if narrow { 7. } else { 10. }))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .when(active, |d| d.bg(p.raised).shadow(apple_view_seg_thumb_shadow(&p)))
            .when(!active, |d| d.bg(crate::palette::alpha_mul(p.hover, hover)))
            .child(icon_el(icon, 12.5, if active { p.text } else { p.text_tertiary }))
            .when(!narrow, |d| {
                d.child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { p.text } else { p.text_secondary })
                        .whitespace_nowrap()
                        .child(crate::i18n::t(label)),
                )
            })
            .when(!narrow && !active, |d| {
                d.child(
                    div()
                        .text_size(px(metrics::TEXT_BADGE))
                        .text_color(p.text_tertiary)
                        .child(format!("{count}")),
                )
            });
        with_icon_tip(
            tab,
            &p,
            self.active_tip(),
            id,
            TipPlacement::BelowLeft,
            &format!("{} · {count}", crate::i18n::t(label)),
            None,
        )
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(id, if *h { 1. } else { 0. });
            if *h {
                this.tip_enter("toolbar", id);
            } else {
                this.tip_leave("toolbar", id);
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.tip_press("toolbar", id);
            this.close_apple_menus();
            if !active {
                this.switch_apple_view(view, cx);
                this.grid_focus.focus(window, cx);
            }
        }))
    }

    pub(super) fn apple_crumb_chip(
        &self,
        id: &'static str,
        label: String,
        strong: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id(id)
            .h(px(26.))
            .px(px(7.))
            .rounded(px(crate::palette::RADIUS_CHIP))
            .flex()
            .items_center()
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(px(13.5))
            .font_weight(if strong {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if strong { p.text } else { p.text_secondary })
            .hover(|h| h.bg(p.hover).text_color(p.text))
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
    }

    pub(super) fn apple_header_button(
        &self,
        id: &'static str,
        icon: AnyElement,
        label: &'static str,
        compact: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let kind = if active {
            TextButtonKind::AccentSoft
        } else {
            TextButtonKind::Ghost
        };
        let button = text_button(&p, id, kind, self.hover_value(id))
            .h(px(metrics::TOOLBAR_PILL_BTN_H))
            .rounded(px(crate::palette::RADIUS_PILL))
            .px(px(if compact { 0. } else { 8. }))
            .text_size(px(metrics::TEXT_CAPTION))
            .child(icon)
            .when(compact, |d| d.w(px(metrics::TOOLBAR_PILL_BTN_W)))
            .when(!compact, |d| d.child(div().whitespace_nowrap().child(label)));
        let button = if compact {
            with_icon_tip(button, &p, self.active_tip(), id, TipPlacement::BelowRight, label, None)
        } else {
            button
        };
        button
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(id, if *h { 1. } else { 0. });
                if *h && compact {
                    this.tip_enter("toolbar", id);
                } else {
                    this.tip_leave("toolbar", id);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("toolbar", id);
                    cx.stop_propagation();
                }),
            )
    }
}
