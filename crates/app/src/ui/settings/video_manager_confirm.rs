//! 释放离线视频的确认层（默认聚焦「取消」，Tab 在取消/确认间循环）。

use super::rows::*;
use super::*;

use crate::state::video_manager::VideoReleaseConfirm;
use crate::ui::shared::modal_shell;
use gpui_kit::prelude::FluentBuilder;

impl AppView {
    /// 右键菜单 / 阅读器内联菜单直删确认：复用管理弹窗的同一确认层组件，
    /// 管理弹窗关闭时在窗口根层绘制。
    pub(crate) fn render_video_release_confirm_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.storage.video_manager.open {
            return None;
        }
        let confirm = self.storage.video_manager.confirm.clone()?;
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        Some(self.render_video_release_confirm(&s, &p, &confirm, false, cx))
    }

    pub(super) fn render_video_release_confirm(
        &mut self,
        s: &SettingsStyle,
        p: &crate::palette::Palette,
        confirm: &VideoReleaseConfirm,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (title, body, ok_label) = Self::video_manager_confirm_text(confirm);
        let cancel_key = "vm:confirm-cancel";
        let ok_key = "vm:confirm-ok";
        let cancel_hover = self.hover_value(cancel_key);
        let ok_hover = self.hover_value(ok_key);
        let busy = confirm.busy;
        let can_confirm = confirm.can_confirm();
        let cancel_focused = !confirm.confirm_focused;
        let confirm_focused = confirm.confirm_focused;

        let cancel_btn = button_shell(
            s,
            cancel_key,
            SettingsButtonKind::Secondary,
            if busy { 0. } else { cancel_hover },
            !busy,
        )
        .track_focus(&self.video_manager_cancel_focus)
        .child(crate::i18n::t("取消"));
        let cancel_btn = if !busy {
            let btn = cancel_btn
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(cancel_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.cancel_video_release_confirm(window, cx);
                }));
            confirm_focus_ring(cancel_focused, s, btn)
        } else {
            confirm_focus_ring(false, s, cancel_btn)
        };
        let ok_btn = button_shell(
            s,
            ok_key,
            SettingsButtonKind::Danger,
            if can_confirm && !busy { ok_hover } else { 0. },
            can_confirm && !busy,
        )
        .track_focus(&self.video_manager_danger_focus)
        .child(if busy {
            crate::i18n::t("正在释放…").to_string()
        } else {
            ok_label
        });
        let ok_btn = if can_confirm && !busy {
            let btn = ok_btn
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(ok_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.execute_video_release_confirm(window, cx);
                }));
            confirm_focus_ring(confirm_focused, s, btn)
        } else {
            confirm_focus_ring(confirm_focused, s, ok_btn)
        };

        let card_w = 420.0_f32.min((self.viewport_w - 32.0).max(280.0));
        let mut card = v_flex()
            .w(px(if compact {
                (card_w - 24.0).max(268.0)
            } else {
                card_w
            }))
            .rounded(px(14.))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .px(px(if compact { 14. } else { 18. }))
            .pt(px(16.))
            .pb(px(14.))
            .gap(px(8.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.text2)
                    .child(body),
            );
        if let Some(title) = confirm.single_title.as_deref()
            && !title.trim().is_empty()
        {
            card = card.child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.5))
                    .text_color(s.text3)
                    .child(title.to_string()),
            );
        }
        if let Some(error) = confirm.error.clone() {
            card = card.child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.danger)
                    .child(error),
            );
        }
        let card = card.child(
            h_flex()
                .w_full()
                .pt(px(6.))
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(cancel_btn)
                .child(ok_btn),
        );

        let _ = p;
        modal_shell::frame()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.cancel_video_release_confirm(window, cx);
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(modal_shell::backdrop(hsla(
                0.,
                0.,
                0.,
                modal_shell::scrim_alpha(s.is_dark),
            )))
            .child(
                modal_shell::centered().child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(card),
                ),
            )
    }
}

fn confirm_focus_ring(focused: bool, s: &SettingsStyle, button: impl IntoElement) -> Div {
    div()
        .rounded(px(CONTROL_RADIUS + 2.))
        .p(px(2.))
        .when(focused, |ring| ring.bg(s.border_focus))
        .child(button)
}
