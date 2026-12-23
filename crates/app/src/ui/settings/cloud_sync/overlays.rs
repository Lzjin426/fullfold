//! 云同步设置页弹层：断开二次确认、设备与配对码、30 天版本历史占位弹窗。

use super::*;
use super::widgets::*;
use crate::palette::alpha_mul;

fn confirm_focus_ring(focused: bool, s: &SettingsStyle, button: impl IntoElement) -> Div {
    div()
        .rounded(px(CONTROL_RADIUS + 2.))
        .p(px(2.))
        .when(focused, |ring| ring.bg(s.border_focus))
        .child(button)
}

impl AppView {
    /// 设置弹窗顶层：按当前弹层状态返回对应覆盖层（断开确认优先）。
    pub(crate) fn render_cloud_sync_overlays(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        if self.window_controls.cloud_sync_ui.confirm_disconnect {
            return Some(self.render_cloud_confirm_overlay(&s, cx));
        }
        if self.window_controls.cloud_sync_ui.devices_open() {
            return Some(self.render_cloud_devices_overlay(&s, cx));
        }
        if self.window_controls.cloud_sync_ui.history_open {
            return Some(self.render_cloud_history_overlay(&s, cx));
        }
        None
    }

    /// 断开连接二次确认（默认聚焦取消，Esc/点外取消，回车不误断）。
    fn render_cloud_confirm_overlay(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let confirm_focused = self.window_controls.cloud_sync_ui.confirm_focused;
        let cancel_focused = !confirm_focused;

        let cancel_key = "set:cloud:confirm:cancel";
        let cancel_hover = self.hover_value(cancel_key);
        let cancel_btn = button_shell(
            s,
            cancel_key,
            SettingsButtonKind::Secondary,
            cancel_hover,
            true,
        )
        .child("取消")
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:cloud:confirm:cancel", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.cloud_sync_cancel_disconnect(window, cx);
        }));

        let ok_key = "set:cloud:confirm:ok";
        let ok_hover = self.hover_value(ok_key);
        let ok_btn = button_shell(
            s,
            ok_key,
            SettingsButtonKind::Danger,
            ok_hover,
            true,
        )
        .child("断开连接")
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:cloud:confirm:ok", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.cloud_sync_confirm_disconnect(cx);
        }));

        let card = v_flex()
            .w(px(420.))
            .rounded(px(14.))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .px(px(18.))
            .pt(px(16.))
            .pb(px(14.))
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child("断开当前存储？"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.text2)
                    .child("这台电脑将停止同步。本机和云端已有的内容都会保留。"),
            )
            .child(
                h_flex()
                    .w_full()
                    .pt(px(6.))
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(confirm_focus_ring(cancel_focused, s, cancel_btn))
                    .child(confirm_focus_ring(confirm_focused, s, ok_btn)),
            );

        crate::ui::shared::modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.cloud_sync_cancel_disconnect(window, cx);
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                crate::ui::shared::modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(crate::ui::shared::modal_shell::centered().child(card))
    }

    /// 设备与配对码弹层（仅自部署连接）。
    fn render_cloud_devices_overlay(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let connection = self.cloud_sync.connection.clone();
        let address = connection
            .as_ref()
            .map(|connection| connection.address_summary())
            .unwrap_or_else(|| "尚未连接".to_string());
        let key_hint = self
            .cloud_sync
            .key_hint
            .clone()
            .unwrap_or_else(|| "••••••".to_string());
        let revealed_key = self
            .cloud_sync
            .revealed_connection_key
            .as_ref()
            .map(|key| key.as_str().to_string());
        let show_key = revealed_key.clone().unwrap_or_else(|| key_hint.clone());
        let key_label = if revealed_key.is_some() { "隐藏" } else { "显示" };
        let copy_key_label = if self.window_controls.cloud_sync_ui.copied_key {
            "已复制"
        } else {
            "复制"
        };

        let now = cloud_now_ms();
        let pairing_view = self.cloud_sync.pairing_code.clone();
        let countdown = crate::state::cloud_sync::pairing_countdown(now, pairing_view.as_ref());
        let active_code = match &countdown {
            crate::state::cloud_sync::PairingCountdown::Active { .. } => pairing_view
                .as_ref()
                .map(|view| view.code.clone()),
            _ => None,
        };
        let generating = self.window_controls.cloud_sync_ui.pairing_generating;
        let copied_pairing = self.window_controls.cloud_sync_ui.copied_pairing;
        let selfhost_error = self.cloud_sync.selfhost_error.clone();

        let close_hover = self.hover_value("set:cloud:devices:close");
        let close_btn = div()
            .id("set:cloud:devices:close")
            .flex_shrink_0()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(14.))
            .bg(alpha_mul(s.hover, close_hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(IconName::X, 14., s.text2))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:cloud:devices:close", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.cloud_sync_close_devices(window, cx);
            }));

        let reveal_key = "set:cloud:devices:reveal";
        let reveal_btn = cloud_button(
            s,
            reveal_key,
            key_label,
            SettingsButtonKind::Ghost,
            true,
            self.hover_value(reveal_key),
            |this, _, _, cx| this.cloud_sync_toggle_reveal_key(cx),
            cx,
        );
        let copy_key = "set:cloud:devices:copy-key";
        let copy_key_btn = cloud_button(
            s,
            copy_key,
            copy_key_label,
            SettingsButtonKind::Secondary,
            true,
            self.hover_value(copy_key),
            |this, _, _, cx| this.cloud_sync_copy_connection_key(cx),
            cx,
        );

        let key_row = h_flex()
            .w_full()
            .min_h(px(41.))
            .items_center()
            .gap(px(9.))
            .py(px(9.))
            .child(icon_el(IconName::KeyRound, 15., s.text2))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child("连接密钥"),
                    )
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(show_key),
                    ),
            )
            .child(h_flex().flex_shrink_0().items_center().gap(px(6.)).child(reveal_btn).child(copy_key_btn));

        let address_row = h_flex()
            .w_full()
            .min_h(px(41.))
            .items_center()
            .gap(px(9.))
            .py(px(9.))
            .child(icon_el(IconName::Server, 15., s.text2))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child("服务器地址"),
                    )
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(address),
                    ),
            );

        let credential_card = group_surface(s)
            .px(px(12.))
            .child(address_row)
            .child(div().h(px(1.)).w_full().bg(s.divider))
            .child(key_row);

        let has_active_code = active_code.is_some();
        let code_col = match &countdown {
            crate::state::cloud_sync::PairingCountdown::Active { remaining_secs } => v_flex()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text_strong)
                        .child(active_code.clone().unwrap_or_default()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(s.text2)
                        .child(format!(
                            "剩余 {}",
                            crate::state::cloud_sync::format_pairing_countdown(*remaining_secs)
                        )),
                ),
            crate::state::cloud_sync::PairingCountdown::Expired => div()
                .text_size(px(12.))
                .text_color(s.warn_text)
                .child("配对码已过期，请重新生成。"),
            crate::state::cloud_sync::PairingCountdown::Hidden => div()
                .text_size(px(13.))
                .text_color(s.text2)
                .child("尚未生成"),
        };

        let copy_pairing_key = "set:cloud:devices:copy-pairing";
        let copy_pairing_btn = cloud_button(
            s,
            copy_pairing_key,
            if copied_pairing { "已复制" } else { "复制" },
            SettingsButtonKind::Secondary,
            has_active_code,
            self.hover_value(copy_pairing_key),
            |this, _, _, cx| this.cloud_sync_copy_pairing_code(cx),
            cx,
        );

        let generate_key = "set:cloud:devices:generate";
        let generate_label = if generating {
            "正在生成…"
        } else if pairing_view.is_some() {
            "重新生成"
        } else {
            "生成配对码"
        };
        let generate_btn = cloud_button(
            s,
            generate_key,
            generate_label,
            SettingsButtonKind::Primary,
            !generating,
            self.hover_value(generate_key),
            |this, _, _, cx| this.cloud_sync_generate_pairing_code(cx),
            cx,
        );

        let mut pairing_row = h_flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w(px(0.)).child(code_col));
        if has_active_code {
            pairing_row = pairing_row.child(copy_pairing_btn);
        }
        pairing_row = pairing_row.child(generate_btn);

        let mut stack = v_flex()
            .gap(px(9.))
            .py(px(13.))
            .child(div().text_size(px(13.)).text_color(s.text).child("在另一台电脑上连接"))
            .child(cloud_note_lines(
                s,
                &["配对码 10 分钟内有效，只能使用一次。重新生成会让旧码失效。"],
            ))
            .child(pairing_row);
        if let Some(error) = selfhost_error {
            stack = stack.child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.warn_text)
                    .child(error),
            );
        }

        let card = v_flex()
            .w(px(460.))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .p(px(20.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child("设备与配对码"),
                    )
                    .child(close_btn),
            )
            .child(credential_card)
            .child(stack);

        crate::ui::shared::modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.cloud_sync_close_devices(window, cx);
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                crate::ui::shared::modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(crate::ui::shared::modal_shell::centered().child(card))
    }

    /// 30 天版本历史占位弹窗（M3c 升级为完整时间线/预览/恢复）。
    fn render_cloud_history_overlay(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let loading = self.cloud_sync.history_loading;
        let error = self.cloud_sync.history_error.clone();
        let history = self.cloud_sync.history.clone();
        let now_ms = cloud_now_ms();

        let close_hover = self.hover_value("set:cloud:history:close");
        let close_btn = div()
            .id("set:cloud:history:close")
            .flex_shrink_0()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(14.))
            .bg(alpha_mul(s.hover, close_hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(IconName::X, 14., s.text2))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:cloud:history:close", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.cloud_sync_close_history(window, cx);
            }));

        let body: Div = if loading {
            div()
                .py(px(8.))
                .text_size(px(12.5))
                .text_color(s.text2)
                .child("正在读取版本历史…")
        } else if let Some(error) = error {
            div()
                .py(px(8.))
                .text_size(px(12.5))
                .text_color(s.warn_text)
                .child(error)
        } else if history.is_empty() {
            div()
                .py(px(8.))
                .text_size(px(12.5))
                .text_color(s.text2)
                .child("暂无旧版本，下一次修改后会自动保留。")
        } else {
            let mut col = v_flex().gap(px(2.));
            for (index, entry) in history.iter().take(8).enumerate() {
                if index > 0 {
                    col = col.child(div().h(px(1.)).w_full().bg(s.divider));
                }
                let summary = if entry.summary.trim().is_empty() {
                    entry.message.trim().to_string()
                } else {
                    entry.summary.trim().to_string()
                };
                let time = format_sync_time(entry.time_ms, now_ms);
                let meta = if entry.device_name.trim().is_empty() {
                    time
                } else if time.is_empty() {
                    entry.device_name.clone()
                } else {
                    format!("{} · {time}", entry.device_name.trim())
                };
                col = col.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(9.))
                        .py(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.5))
                                .text_color(s.text)
                                .child(summary),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(meta),
                        ),
                );
            }
            col
        };

        let card = v_flex()
            .w(px(520.))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .p(px(20.))
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child("30 天版本历史"),
                    )
                    .child(close_btn),
            )
            .child(cloud_note_lines(
                s,
                &["恢复会新增一个版本，原有记录仍保留。"],
            ))
            .child(body);

        crate::ui::shared::modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.cloud_sync_close_history(window, cx);
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                crate::ui::shared::modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(crate::ui::shared::modal_shell::centered().child(card))
    }
}
