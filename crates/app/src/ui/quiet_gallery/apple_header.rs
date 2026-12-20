//! iCloud 照片单行工具栏：视图切换、年月日期导航与下拉菜单（浏览方式 / 排列 / 日期 / 筛选 / 相簿）。
//!
//! 所有低频操作收进下拉菜单，窄窗时只保留图标；菜单复用 `ui/menu.rs` 的 `MenuPanel` 原语。

use super::apple_header_controls::apple_view_seg_shell;
use super::apple_header_layout::plan_apple_header;
use super::apple_timeline::format_active_date_range;
use super::*;
use fullfold_core::apple_photos::ApplePhotosView;

pub(super) const APPLE_HEADER_H: f32 = 57.0;
pub(super) const APPLE_HEADER_NARROW_H: f32 = 48.0;

impl AppView {
    /// 顶部面包屑取当前视口第一张可见卡片（或首个分组）的年月。
    pub(super) fn apple_header_anchor_ymd(&self) -> Option<(i32, u32, u32)> {
        let scroll_top = self.apple_timeline_scroll_top();
        let viewport_h = self.quiet.apple.timeline_scroll.bounds().size.height.as_f32();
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

    fn apple_header_has_extra_filter(&self) -> bool {
        self.quiet.apple.media_filter != AppleMediaFilter::All
            || self.quiet.apple.hide_screenshots
            || self.quiet.apple.recently_added_only
            || self.quiet.apple.imported_only
            || self.quiet.apple.selected_album_id.is_some()
    }

    fn apple_header_has_date_filter(&self) -> bool {
        self.quiet.apple.date_from.is_some()
            || self.quiet.apple.date_to.is_some()
            || self.quiet.apple.scope_year.is_some()
            || self.quiet.apple.scope_month.is_some()
    }

    pub(super) fn apple_header_any_filter(&self) -> bool {
        self.apple_header_has_extra_filter() || self.apple_header_has_date_filter()
    }

    pub(crate) fn close_apple_menus(&mut self) {
        self.quiet.apple.close_header_menus();
    }

    fn toggle_apple_date_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.quiet.apple.date_jump_open;
        self.close_apple_menus();
        if next {
            self.quiet.apple.date_jump_open = true;
            self.ensure_apple_date_inputs(window, cx);
        } else {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn apple_any_menu_open(&self) -> bool {
        self.quiet.apple.any_header_menu_open()
    }

    fn apple_menu_sep(&self) -> Div {
        div().w(px(1.)).h(px(18.)).flex_shrink_0().bg(self.palette.divider)
    }

    /// 整页单行主顶栏：保留全局侧栏/历史/刷新/信息栏功能、视图切换、日期导航、
    /// 浏览/日期/筛选菜单与省流量开关；窄窗收紧为 48px 图标态。
    pub(super) fn render_apple_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let content_w = self.collection.content_w.max(1.0);
        let is_macos = crate::platform::caps().is_macos;
        let left_pad = if is_macos {
            (crate::MAC_TRAFFIC_LIGHT_SAFE_W - self.chrome.sidebar_spring.value.max(0.0)).max(16.0)
        } else {
            16.0
        };
        let right_pad = 16.0
            + crate::ui::toolbar::window_controls_avoid(
                self.space == crate::AppSpace::Gallery,
                self.chrome.inspector_spring.value,
                crate::platform::caps().window_controls_on_right,
            );
        let layout = plan_apple_header(
            content_w,
            left_pad,
            right_pad,
            self.quiet.apple.permission.is_limited(),
            self.quiet.apple.date_from.is_some() || self.quiet.apple.date_to.is_some(),
            self.chrome.sidebar_collapsed,
            crate::i18n::lang(),
        );
        let header_h = if layout.narrow {
            APPLE_HEADER_NARROW_H
        } else {
            APPLE_HEADER_H
        };
        let compact = layout.compact_actions;

        let mut global_left = h_flex().flex_shrink_0().items_center().gap(px(6.));
        if self.chrome.sidebar_collapsed {
            global_left = global_left.child(
                crate::ui::widgets::pill_group(&p).child(
                    self.pill_inner_btn("tb:sidebar-open", IconName::PanelLeftOpen, false, true, false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("tb:sidebar-open", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_sidebar_collapsed(false);
                            cx.notify();
                        })),
                ),
            );
        }
        if self.space == crate::AppSpace::Gallery {
            let back_on = self.can_go_back();
            let fwd_on = self.can_go_forward();
            let hist = crate::ui::widgets::pill_group(&p)
                .child(
                    self.pill_inner_btn_tipped(
                        "tb:back",
                        IconName::ChevronLeft,
                        false,
                        back_on,
                        false,
                        crate::i18n::t("后退"),
                        Some(&crate::ui::shortcuts::command_combo_label("nav.history_back")),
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
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if back_on {
                            this.hist_back(window, cx);
                        }
                    })),
                )
                .child(
                    self.pill_inner_btn_tipped(
                        "tb:forward",
                        IconName::ChevronRight,
                        false,
                        fwd_on,
                        false,
                        crate::i18n::t("前进"),
                        Some(&crate::ui::shortcuts::command_combo_label("nav.history_forward")),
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
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if fwd_on {
                            this.hist_forward(window, cx);
                        }
                    })),
                );
            global_left = global_left.child(hist);
        }
        let (all_count, fav_count) = self.quiet.apple_view_counts();
        let mode = self.quiet.apple.date_mode;
        let scope_year = self.quiet.apple.scope_year;
        let scope_month = self.quiet.apple.scope_month;
        let ymd = self.apple_header_anchor_ymd();
        let anchor_year = ymd.map(|(y, _, _)| y);

        let tabs = apple_view_seg_shell(&p)
            .flex_shrink_0()
            .items_center()
            .child(self.apple_view_tab(
                ApplePhotosView::All,
                "apple:view-all",
                "全部照片",
                IconName::Images,
                all_count,
                layout.compact_tabs,
                cx,
            ))
            .child(self.apple_view_tab(
                ApplePhotosView::Favorites,
                "apple:view-fav",
                "个人收藏",
                IconName::Heart,
                fav_count,
                layout.compact_tabs,
                cx,
            ));

        let mut crumb = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(30.))
            .items_center()
            .gap(px(1.))
            .overflow_hidden();
        match mode {
            AppleDateMode::Year => {
                crumb = crumb.child(
                    div()
                        .px(px(4.))
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::t("按年")),
                );
            }
            AppleDateMode::Month => {
                if scope_year.is_some() || scope_month.is_some() {
                    let y = scope_year.or(scope_month.map(|(y, _)| y)).or(anchor_year);
                    crumb = crumb
                        .child(
                            self.apple_crumb_chip("apple:crumb-root", crate::i18n::t("年份").to_string(), false, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.close_apple_menus();
                                    this.quiet.apple.date_mode = AppleDateMode::Year;
                                    this.quiet.apple.scope_year = None;
                                    this.quiet.apple.scope_month = None;
                                    this.grid_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary));
                    if let Some(y) = y {
                        let year_label = format!("{y}年");
                        crumb = crumb.child(
                            self.apple_crumb_chip("apple:crumb-year", year_label, scope_month.is_none(), cx)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.close_apple_menus();
                                    this.quiet.apple.date_mode = AppleDateMode::Month;
                                    this.quiet.apple.scope_year = Some(y);
                                    this.quiet.apple.scope_month = None;
                                    this.grid_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        );
                    }
                } else if let Some(y) = anchor_year {
                    let year_label = format!("{y}年");
                    crumb = crumb.child(
                        self.apple_crumb_chip("apple:crumb-year", year_label, true, cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_apple_menus();
                                this.quiet.apple.date_mode = AppleDateMode::Month;
                                this.quiet.apple.scope_year = Some(y);
                                this.quiet.apple.scope_month = None;
                                this.grid_focus.focus(window, cx);
                                cx.notify();
                            })),
                    );
                }
            }
            AppleDateMode::Day => {
                let scoped = scope_year.is_some() || scope_month.is_some();
                if scoped {
                    crumb = crumb
                        .child(
                            self.apple_crumb_chip("apple:crumb-root", crate::i18n::t("年份").to_string(), false, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.close_apple_menus();
                                    this.quiet.apple.date_mode = AppleDateMode::Year;
                                    this.quiet.apple.scope_year = None;
                                    this.quiet.apple.scope_month = None;
                                    this.grid_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary));
                    if let Some(y) = scope_year.or(scope_month.map(|(y, _)| y)).or(anchor_year) {
                        let year_label = format!("{y}年");
                        crumb = crumb.child(
                            self.apple_crumb_chip("apple:crumb-year", year_label, scope_month.is_none(), cx)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.close_apple_menus();
                                    this.quiet.apple.date_mode = AppleDateMode::Month;
                                    this.quiet.apple.scope_year = Some(y);
                                    this.quiet.apple.scope_month = None;
                                    this.grid_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        );
                    }
                    if let Some((_, m)) = scope_month {
                        crumb = crumb
                            .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                            .child(
                                self.apple_crumb_chip("apple:crumb-month", format!("{m}月"), true, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.toggle_apple_date_menu(window, cx);
                                    })),
                            );
                    }
                } else if let Some((y, m, _)) = ymd {
                    let year_label = format!("{y}年");
                    let month_label = format!("{m}月");
                    crumb = crumb
                        .child(
                            self.apple_crumb_chip("apple:crumb-year", year_label, false, cx)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.close_apple_menus();
                                    this.quiet.apple.date_mode = AppleDateMode::Month;
                                    this.quiet.apple.scope_year = Some(y);
                                    this.quiet.apple.scope_month = None;
                                    this.grid_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                        .child(
                            self.apple_crumb_chip("apple:crumb-month", month_label, true, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.toggle_apple_date_menu(window, cx);
                                })),
                        );
                } else {
                    crumb = crumb.child(
                        div()
                            .px(px(4.))
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(crate::i18n::t("按日")),
                    );
                }
            }
            AppleDateMode::Continuous => {
                crumb = crumb.child(
                    div()
                        .px(px(4.))
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::t("连续")),
                );
            }
        }
        if layout.show_date_range
            && let Some(range) =
                format_active_date_range(self.quiet.apple.date_from, self.quiet.apple.date_to)
        {
            crumb = crumb.child(
                div()
                    .ml(px(4.))
                    .min_w(px(0.))
                    .px(px(7.))
                    .h(px(20.))
                    .rounded(px(999.))
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .text_color(p.text_secondary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(range),
            );
        }

        let arrange_open = self.quiet.apple.arrange_menu_open;
        let arrange_icon = match mode {
            AppleDateMode::Year => IconName::Calendar,
            AppleDateMode::Month => IconName::LayoutGrid,
            AppleDateMode::Day => IconName::Rows3,
            AppleDateMode::Continuous => IconName::Images,
        };
        let arrange = self
            .apple_header_button(
                "apple:arrange",
                icon_el(arrange_icon, 15., if arrange_open { p.text } else { p.text_secondary }).into_any_element(),
                mode.label(),
                compact,
                arrange_open,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let next = !this.quiet.apple.arrange_menu_open;
                this.close_apple_menus();
                if next {
                    this.quiet.apple.arrange_menu_open = true;
                } else {
                    this.grid_focus.focus(window, cx);
                }
                cx.notify();
            }));

        let date_open = self.quiet.apple.date_jump_open;
        let date_active = date_open || self.apple_header_has_date_filter();
        let date_btn = self
            .apple_header_button(
                "apple:date-menu",
                icon_el(
                    IconName::Calendar,
                    15.,
                    if date_active { p.text } else { p.text_secondary },
                )
                .into_any_element(),
                crate::i18n::t("日期"),
                compact,
                date_active,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_apple_date_menu(window, cx);
            }));

        let filter_open = self.quiet.apple.filter_menu_open;
        let filter_active = self.apple_header_has_extra_filter();
        let filter_icon = {
            let fg = if filter_open || filter_active {
                p.text
            } else {
                p.text_secondary
            };
            let base = icon_el(IconName::ListFilter, 15., fg);
            if filter_active {
                div()
                    .relative()
                    .child(base)
                    .child(
                        div()
                            .absolute()
                            .top(px(-1.))
                            .right(px(-2.))
                            .w(px(5.))
                            .h(px(5.))
                            .rounded(px(999.))
                            .bg(p.accent),
                    )
                    .into_any_element()
            } else {
                base.into_any_element()
            }
        };
        let filter_btn = self
            .apple_header_button(
                "apple:filter-menu",
                filter_icon,
                crate::i18n::t("筛选"),
                compact,
                filter_open || filter_active,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let next = !this.quiet.apple.filter_menu_open;
                this.close_apple_menus();
                if next {
                    this.quiet.apple.filter_menu_open = true;
                } else {
                    this.grid_focus.focus(window, cx);
                }
                cx.notify();
            }));

        // 主稿双态云端模式：省流量（已开启）/ 自动加载（关闭）蓝色图文按钮。
        let data_saver = self.settings.apple_photos_data_saver;
        let saver_label = if data_saver {
            crate::i18n::t("省流量")
        } else {
            crate::i18n::t("自动加载")
        };
        let saver_hover = self.hover_value("apple:data-saver");
        let show_saver_label = layout.show_saver_label;
        let mut saver_btn = h_flex()
            .id("apple:data-saver")
            .h(px(25.))
            .when(show_saver_label, |d| d.px(px(6.)).gap(px(7.)))
            .when(!show_saver_label, |d| d.w(px(30.)).justify_center())
            .rounded(px(crate::palette::RADIUS_PILL))
            .flex_shrink_0()
            .items_center()
            .cursor_pointer()
            .bg(crate::palette::alpha_mul(p.hover, saver_hover))
            .text_size(px(12.))
            .text_color(p.accent)
            .child(icloud_icon(17., p.accent))
            .when(show_saver_label, |d| {
                d.child(div().whitespace_nowrap().child(saver_label))
            })
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target("apple:data-saver", if *h { 1. } else { 0. });
                if !show_saver_label {
                    if *h {
                        this.tip_enter("toolbar", "apple:data-saver");
                    } else {
                        this.tip_leave("toolbar", "apple:data-saver");
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if !show_saver_label {
                        this.tip_press("toolbar", "apple:data-saver");
                    }
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_apple_menus();
                this.set_apple_photos_data_saver(!data_saver, cx);
            }));
        if !show_saver_label {
            saver_btn = with_icon_tip(
                saver_btn,
                &p,
                self.active_tip(),
                "apple:data-saver",
                TipPlacement::BelowRight,
                saver_label,
                None,
            );
        }

        let grouping = pill_group(&p)
            .flex_shrink_0()
            .child(arrange)
            .child(date_btn)
            .child(filter_btn);
        let mut actions = pill_group(&p).flex_shrink_0().child(saver_btn);
        if self.quiet.apple.permission.is_limited() {
            let limited_btn = self
                .apple_header_button(
                    "apple:limited-manage",
                    icon_el(IconName::CircleAlert, 14., p.danger).into_any_element(),
                    crate::i18n::t("管理可访问照片"),
                    compact,
                    false,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_apple_menus();
                    this.open_apple_photos_settings(cx);
                }));
            actions = actions.child(limited_btn);
        }
        let refresh = with_icon_tip(
            crate::ui::quiet_gallery_view::quiet_refresh_button(self, cx),
            &p,
            self.active_tip(),
            "qg:refresh",
            TipPlacement::BelowRight,
            crate::i18n::t("刷新外部仓库"),
            None,
        );
        let inspector_btn = self
            .pill_inner_btn_tipped(
                "tb:inspector",
                IconName::PanelRight,
                !self.chrome.inspector_state.collapsed(),
                true,
                false,
                crate::i18n::t("信息栏"),
                Some(&crate::ui::shortcuts::command_combo_label("panel.inspector")),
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
                this.toggle_inspector();
                cx.notify();
            }));
        let right = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(metrics::SPACE_6))
            .child(grouping)
            .child(actions.child(refresh).child(inspector_btn));

        let title_pill = layout.show_title.then(|| self.apple_title_pill(cx));
        let mut bar = h_flex()
            .id("apple-header")
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(header_h))
            .pl(px(left_pad))
            .pr(px(right_pad))
            .gap(px(layout.bar_gap))
            .items_center()
            .bg(p.canvas)
            .border_b_1()
            .border_color(p.divider)
            .child(global_left)
            .child(tabs)
            .child(self.apple_menu_sep())
            .child(crumb);
        if let Some(title) = title_pill {
            bar = bar.child(title);
        }
        bar = bar.child(right);
        if self.chrome.sidebar_collapsed
            && let Some(badge) = self.render_update_badge("update:badge:top", TipPlacement::BelowRight, cx)
        {
            bar = bar.child(badge);
        }
        let _ = window;
        bar
    }
}
