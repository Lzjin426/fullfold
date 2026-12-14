//! Settings shell.

use super::*;

impl AppView {
    /// 打开设置弹窗时把全部分段滑块无动画对齐到当前偏好（跨界面改动也能跟上）。
    pub(crate) fn sync_settings_seg_slides(&mut self) {
        let (theme, space, lh, rw) = settings_seg_phases(
            self.theme_pref,
            self.space,
            self.settings.reader_line_height,
            &self.settings.reader_width,
        );
        let font = reader_font_phase(&self.settings.reader_font);
        let proxy = proxy_mode_phase(fullfold_core::net::ProxyMode::from_setting(
            &self.settings.proxy_mode,
        ));
        self.presentation.settings_theme_slide.jump(theme);
        self.presentation.settings_space_slide.jump(space);
        self.presentation.settings_lh_slide.jump(lh);
        self.presentation.settings_rw_slide.jump(rw);
        self.presentation.settings_font_slide.jump(font);
        self.presentation.settings_proxy_slide.jump(proxy);
    }

    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        {
            let _ = (tab, cx);
            self.show_notice("在线试玩暂不开放设置，下载桌面端体验完整功能".to_string());
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.navigation.context_menu = None;
            self.navigation.popup = None;
            if self.window_controls.settings_tab.is_none() {
                // 只从关闭态打开时复位：弹窗内切页签不打断正在进行的滑块动画。
                self.sync_settings_seg_slides();
            }
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            let entering_ext =
                tab == SettingsTab::Extension && self.window_controls.settings_tab != Some(SettingsTab::Extension);
            if tab == SettingsTab::Connections
                && self.window_controls.settings_tab != Some(SettingsTab::Connections)
            {
                self.quiet_bin_cache = None;
                self.cli_bin_cache = None;
                self.quiet_bin_probe();
                self.fullfold_cli_probe();
            }
            if tab == SettingsTab::Advanced
                && self.window_controls.settings_tab != Some(SettingsTab::Advanced)
            {
                self.request_video_engines_status();
            }
            // 配对码只在自然过期、配对成功或用户点「重新生成」时变化：
            // 打开/关闭设置弹窗绝不作废仍在有效期内的配对码。
            if entering_ext {
                self.pair_conn_at = None;
            }
            if tab == SettingsTab::Storage
                && self.window_controls.settings_tab != Some(SettingsTab::Storage)
            {
                // 进入存储页刷新一次缓存占用（本地目录统计，不联网）。
                self.request_cache_usage(cx);
            }
            self.window_controls.settings_tab = Some(tab);
            cx.notify();
        }
    }

    pub fn close_settings(&mut self) {
        // 关闭设置绝不能刷新配对码：用户常常只是回来拿一次码/看一眼状态，
        // 一开一关就让浏览器里还没填的码失效，是过去配对反复失败的主因。
        self.window_controls.settings_tab = None;
    }

    pub fn render_settings_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let active_tab = self.window_controls.settings_tab?;
        let p = self.palette;

        // 定期刷新扩展连接状态（每 800ms）
        let now = Instant::now();
        let stale = self
            .pair_conn_at
            .map(|at| now.duration_since(at).as_millis() > 800)
            .unwrap_or(true);
        if stale {
            self.pair_connected = self.pair_connected_now();
            self.pair_conn_at = Some(now);
        }
        let connected = self.pair_connected;

        // 左侧导航栏
        let mut nav_col = v_flex()
            .w(px(172.))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.divider)
            .rounded_l(px(inner_border_radius(crate::palette::RADIUS_DIALOG, 1.0)))
            .p(px(14.))
            .gap(px(4.))
            .child(
                h_flex()
                    .h(px(30.))
                    .px(px(8.))
                    .mb(px(6.))
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("设置"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(current_combo_label(",")),
                    ),
            );

        for tab in SETTINGS_TABS {
            let is_active = tab == active_tab;
            let key = match tab {
                SettingsTab::Extension => "set:tab:ext",
                SettingsTab::General => "set:tab:gen",
                SettingsTab::Reader => "set:tab:reader",
                SettingsTab::Storage => "set:tab:storage",
                SettingsTab::Connections => "set:tab:conn",
                SettingsTab::Advanced => "set:tab:adv",
            };
            let hover = self.hover_value(key);
            let bg = if is_active {
                p.active
            } else {
                alpha_mul(p.hover, hover)
            };
            let fg = if is_active { p.text } else { p.text_secondary };
            let ic = if is_active { p.accent } else { p.text_tertiary };

            let mut row = h_flex()
                .id(key)
                .h(px(32.))
                .px(px(10.))
                .rounded(px(8.))
                .bg(bg)
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .child(icon_el(tab.icon(), 14., ic))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(fg)
                        .child(tab.label()),
                );

            if tab == SettingsTab::Extension {
                row = row.child(
                    div()
                        .w(px(7.))
                        .h(px(7.))
                        .rounded(px(4.))
                        .bg(if connected {
                            hsla(142. / 360., 0.65, 0.45, 1.)
                        } else {
                            p.border
                        }),
                );
            }

            row = row
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_settings(tab, cx);
                }));

            nav_col = nav_col.child(row);
        }

        // 右侧正文区
        let body = match active_tab {
            SettingsTab::Extension => self.render_settings_extension(cx),
            SettingsTab::General => self.render_settings_general(window, cx),
            SettingsTab::Reader => self.render_settings_reader(cx),
            SettingsTab::Storage => self.render_settings_storage(cx),
            SettingsTab::Connections => self.render_settings_connections(cx),
            SettingsTab::Advanced => self.render_settings_advanced(window, cx),
        };

        let close_hover = self.hover_value("set:close");
        let right_pane = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .child(
                h_flex()
                    .px(px(24.))
                    .pt(px(18.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(p.divider)
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(active_tab.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_tertiary)
                                    .child(active_tab.subtitle()),
                            ),
                    )
                    .child(
                        div()
                            .id("set:close")
                            .flex_shrink_0()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(crate::palette::RADIUS_CONTROL))
                            .bg(alpha_mul(p.hover, close_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 14., p.text_secondary))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:close", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_settings();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("set:body-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scrollbar()
                    .px(px(24.))
                    .py(px(14.))
                    .gap(px(14.))
                    .child(body),
            );

        Some(
            crate::ui::shared::modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_settings();
                        cx.notify();
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0.04, 0.48)))
                .child(
                    crate::ui::shared::modal_shell::centered()
                        .child(
                            h_flex()
                                .relative()
                                .w(px(668.0f32.min((self.viewport_w - 32.0).max(320.0))))
                                .h(px(600.0f32.min((self.viewport_h - 32.0).max(320.0))))
                                .rounded(px(crate::palette::RADIUS_DIALOG))
                                .overflow_hidden()
                                .bg(p.raised)
                                .border_1()
                                .border_color(p.border)
                                .shadow(popup_shadow(p.is_dark))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(nav_col)
                                .child(right_pane),
                        ),
                ),
        )
    }

    // ---------- Tab 1: 浏览器扩展 ----------
}
