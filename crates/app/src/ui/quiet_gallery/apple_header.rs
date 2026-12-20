//! iCloud 照片单行工具栏：视图切换、年月日期导航与下拉菜单（浏览方式 / 排列 / 日期 / 筛选 / 相簿）。
//!
//! 所有低频操作收进下拉菜单，窄窗时只保留图标；菜单复用 `ui/menu.rs` 的 `MenuPanel` 原语。

use super::apple_timeline::format_active_date_range;
use super::*;
use crate::GRID_PAD_X;
use fullfold_core::apple_photos::ApplePhotosView;

pub(super) const APPLE_HEADER_H: f32 = 57.0;
pub(super) const APPLE_HEADER_NARROW_H: f32 = 48.0;
const MENU_WIDTH: f32 = 264.0;
const DATE_MENU_WIDTH: f32 = 336.0;

fn apple_view_seg_shell(p: &crate::palette::Palette) -> Div {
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

    fn apple_view_tab(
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

    fn apple_crumb_chip(&self, id: &'static str, label: String, strong: bool, cx: &mut Context<Self>) -> Stateful<Div> {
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

    fn apple_header_button(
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
        let narrow = content_w < 760.0;
        let compact = content_w < 840.0 || (self.quiet.apple.permission.is_limited() && content_w < 940.0);
        let header_h = self.apple_header_height();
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
                    self.pill_inner_btn("tb:back", IconName::ChevronLeft, false, back_on, false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("tb:back", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if back_on {
                                this.hist_back(window, cx);
                            }
                        })),
                )
                .child(
                    self.pill_inner_btn("tb:forward", IconName::ChevronRight, false, fwd_on, false)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("tb:forward", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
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
                narrow,
                cx,
            ))
            .child(self.apple_view_tab(
                ApplePhotosView::Favorites,
                "apple:view-fav",
                "个人收藏",
                IconName::Heart,
                fav_count,
                narrow,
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
        if !narrow && let Some(range) = format_active_date_range(self.quiet.apple.date_from, self.quiet.apple.date_to) {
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
                narrow,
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
        let saver_btn = h_flex()
            .id("apple:data-saver")
            .h(px(25.))
            .px(px(6.))
            .rounded(px(crate::palette::RADIUS_PILL))
            .flex_shrink_0()
            .items_center()
            .gap(px(7.))
            .cursor_pointer()
            .bg(crate::palette::alpha_mul(p.hover, saver_hover))
            .text_size(px(12.))
            .text_color(p.accent)
            .child(icloud_icon(17., p.accent))
            .child(div().whitespace_nowrap().child(saver_label))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("apple:data-saver", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_apple_menus();
                this.set_apple_photos_data_saver(!data_saver, cx);
            }));

        let grouping = pill_group(&p).child(arrange).child(date_btn).child(filter_btn);
        let mut actions = pill_group(&p).child(saver_btn);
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
        let refresh = crate::ui::quiet_gallery_view::quiet_refresh_button(self, cx);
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

        let mut bar = h_flex()
            .id("apple-header")
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(header_h))
            .pl(px(left_pad))
            .pr(px(right_pad))
            .gap(px(6.))
            .items_center()
            .bg(p.canvas)
            .border_b_1()
            .border_color(p.divider)
            .child(global_left)
            .child(tabs)
            .child(self.apple_menu_sep())
            .child(crumb)
            .child(right);
        if self.chrome.sidebar_collapsed
            && let Some(badge) = self.render_update_badge("update:badge:top", TipPlacement::BelowRight, cx)
        {
            bar = bar.child(badge);
        }
        let _ = window;
        bar
    }

    /// 当前打开的下拉菜单浮层（覆盖内容区，点击外部 / Esc 关闭）。
    pub(super) fn render_apple_menu_overlay(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let any_open = self.quiet.apple.arrange_menu_open
            || self.quiet.apple.filter_menu_open
            || self.quiet.apple.date_jump_open
            || self.quiet.apple.album_picker_open;
        if !any_open {
            return None;
        }
        let content_w = self.collection.content_w.max(1.0);
        let header_h = self.apple_header_height();
        let max_h = (self.viewport_h - header_h - 72.0).clamp(180.0, 480.0);
        let width = (content_w - 24.0).clamp(200.0, MENU_WIDTH);
        let date_width = (content_w - 24.0).clamp(220.0, DATE_MENU_WIDTH);
        let panel = if self.quiet.apple.album_picker_open {
            self.build_apple_album_menu(width, max_h, cx)
        } else if self.quiet.apple.date_jump_open {
            self.build_apple_date_menu(date_width, max_h, cx)
        } else if self.quiet.apple.filter_menu_open {
            self.build_apple_filter_menu(width, max_h, cx)
        } else {
            self.build_apple_arrange_menu(width, max_h, cx)
        };
        Some(
            div()
                .absolute()
                .top(px(header_h))
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_apple_menus();
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(div().absolute().top(px(4.)).right(px(GRID_PAD_X)).child(panel)),
        )
    }
}
