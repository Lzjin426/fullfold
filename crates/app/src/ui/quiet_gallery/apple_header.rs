//! iCloud 单行顶栏。相簿和视图归侧栏，数量、只读状态和缩放归底栏。
use super::apple_header_controls::{HeaderFocus, HeaderMenu};
use super::apple_header_layout::{PAIR_W, plan_apple_header};
use super::*;
use crate::ui::shared::pill::pill_single_icon_btn_shell;

pub(super) const APPLE_HEADER_H: f32 = 57.0;
pub(super) const APPLE_HEADER_NARROW_H: f32 = 48.0;

impl AppView {
    /// 日期入口取当前视口第一张可见卡片（或首个分组）的年月。
    pub(super) fn apple_header_anchor_ymd(&self) -> Option<(i32, u32, u32)> {
        let scroll_top = self.apple_timeline_scroll_top();
        let viewport_h = self
            .quiet
            .apple
            .timeline_scroll
            .bounds()
            .size
            .height
            .as_f32();
        let anchor = self.quiet.apple.timeline.last_anchor.or_else(|| {
            self.quiet
                .apple
                .timeline
                .layout()
                .and_then(|layout| layout.anchor(scroll_top, viewport_h))
        });
        let flat = &self.quiet.flat;
        let flat_ix = anchor
            .map(|a| a.flat_ix)
            .or_else(|| {
                self.quiet
                    .apple
                    .timeline
                    .groups()
                    .first()
                    .and_then(|g| g.indices.first().copied())
            })
            .or_else(|| (!flat.is_empty()).then_some(0))?;
        utc_ymd_from_ms(flat.get(flat_ix)?.mtime)
    }

    pub(super) fn apple_header_any_filter(&self) -> bool {
        self.quiet.apple.header_filters().next().is_some()
    }

    pub(crate) fn close_apple_menus(&mut self) {
        self.quiet.apple.close_header_menus();
    }

    pub(crate) fn apple_any_menu_open(&self) -> bool {
        self.quiet.apple.any_header_menu_open()
    }

    pub(super) fn render_apple_header(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Option<Div>) {
        let p = self.palette;
        let caps = crate::platform::caps();
        let left = if caps.is_macos {
            (crate::MAC_TRAFFIC_LIGHT_SAFE_W - self.chrome.sidebar_spring.value.max(0.))
                .max(metrics::SPACE_16)
        } else {
            metrics::SPACE_16
        };
        let right = metrics::SPACE_16
            + crate::ui::toolbar::window_controls_avoid(
                self.space == crate::AppSpace::Gallery,
                self.chrome.inspector_spring.value,
                caps.window_controls_on_right,
            );
        let collapsed = self.chrome.sidebar_collapsed;
        let badge = if collapsed {
            self.render_update_badge("update:badge:top", TipPlacement::BelowRight, cx)
        } else {
            None
        };
        let width = self.collection.content_w;
        let reserve = if badge.is_some() {
            crate::ui::update_badge::BADGE_HIT + metrics::SPACE_6
        } else {
            0.
        };
        let layout = plan_apple_header(width, left + right + reserve, collapsed);
        let focus = window.use_keyed_state("apple:header:focus", cx, |_, cx| HeaderFocus::new(cx));
        let mut bar = h_flex()
            .id("apple-header")
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(self.apple_header_height()))
            .pl(px(left))
            .pr(px(right))
            .items_center()
            .whitespace_nowrap()
            .bg(p.canvas)
            .border_b_1()
            .border_color(p.divider);
        if collapsed {
            let key = "tb:sidebar-open";
            let button = pill_single_icon_btn_shell(
                key,
                IconName::PanelLeftOpen,
                false,
                true,
                self.hover_value(key),
                &p,
            )
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_apple_menus();
                this.set_sidebar_collapsed(false);
                cx.notify();
            }));
            bar = bar.child(
                pill_single_group(&p)
                    .flex_shrink_0()
                    .mr(px(layout.gap))
                    .child(button),
            );
        }
        if self.space == crate::AppSpace::Gallery && !layout.merge_history {
            let back_on = self.can_go_back();
            let fwd_on = self.can_go_forward();
            let hist = pill_group(&p)
                .w(px(PAIR_W))
                .flex_shrink_0()
                .child(
                    self.pill_inner_btn_tipped(
                        "tb:back",
                        IconName::ChevronLeft,
                        false,
                        back_on,
                        false,
                        crate::i18n::t("后退"),
                        Some(&crate::ui::shortcuts::command_combo_label(
                            "nav.history_back",
                        )),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("tb:back", if *h { 1. } else { 0. });
                        if *h {
                            this.tip_enter("toolbar", "tb:back");
                        } else {
                            this.tip_leave("toolbar", "tb:back");
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.tip_press("toolbar", "tb:back");
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            if back_on {
                                this.hist_back(window, cx);
                            }
                        },
                    )),
                )
                .child(
                    self.pill_inner_btn_tipped(
                        "tb:forward",
                        IconName::ChevronRight,
                        false,
                        fwd_on,
                        false,
                        crate::i18n::t("前进"),
                        Some(&crate::ui::shortcuts::command_combo_label(
                            "nav.history_forward",
                        )),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("tb:forward", if *h { 1. } else { 0. });
                        if *h {
                            this.tip_enter("toolbar", "tb:forward");
                        } else {
                            this.tip_leave("toolbar", "tb:forward");
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.tip_press("toolbar", "tb:forward");
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            if fwd_on {
                                this.hist_forward(window, cx);
                            }
                        },
                    )),
                );

            bar = bar.child(hist.mr(px(layout.date_gap)));
        }
        let date = self.apple_menu_trigger(HeaderMenu::Date, layout, &focus, window, cx);
        bar = bar.child(date).child(div().flex_1().min_w(px(layout.gap)));
        if !layout.merge_filter {
            let filter = self.apple_menu_trigger(HeaderMenu::Filter, layout, &focus, window, cx);
            let shell = if layout.narrow {
                pill_single_group(&p)
            } else {
                pill_group(&p).w(px(PAIR_W))
            };
            bar = bar.child(shell.flex_shrink_0().mr(px(layout.gap)).child(filter));
        }
        let more = self.apple_menu_trigger(HeaderMenu::More, layout, &focus, window, cx);
        let inspector_btn = self
            .pill_inner_btn_tipped(
                "tb:inspector",
                IconName::PanelRight,
                !self.chrome.inspector_state.collapsed(),
                true,
                false,
                crate::i18n::t("信息栏"),
                Some(&crate::ui::shortcuts::command_combo_label(
                    "panel.inspector",
                )),
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("tb:inspector", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("toolbar", "tb:inspector");
                } else {
                    this.tip_leave("toolbar", "tb:inspector");
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("toolbar", "tb:inspector");
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_apple_menus();
                this.toggle_inspector();
                cx.notify();
            }));

        let header = bar
            .child(
                pill_group(&p)
                    .w(px(PAIR_W))
                    .flex_shrink_0()
                    .child(more)
                    .child(inspector_btn),
            )
            .when_some(badge, |d, b| d.child(div().ml(px(layout.gap)).child(b)));
        let overlay = self
            .quiet
            .apple
            .active_header_menu(layout)
            .map(|kind| self.render_apple_menu_overlay(focus.read(cx).handle(kind), cx));
        (header, overlay)
    }
}
