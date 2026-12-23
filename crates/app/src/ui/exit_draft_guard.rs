//! 阅读器未提交批注草稿退出确认层：复用退出保护弹层结构与共享按钮/焦点原语。
//!
//! 文案固定「返回保存 / 放弃草稿并退出」；默认聚焦安全项「返回保存」，Esc 只退本层。

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::RADIUS_DIALOG;
use crate::ui::settings_modal::{CONTROL_RADIUS, SettingsButtonKind, SettingsStyle, button_shell};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::{popup_shadow, with_hairline_border};
use crate::AppView;

impl AppView {
    /// 渲染批注草稿退出确认层；未处于确认态时返回 `None`。
    pub(crate) fn render_exit_draft_guard(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.exit.draft_guard_open() {
            return None;
        }
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let count = self.annotation_drafts.draft_count();
        let confirm_focused = self.exit.draft_guard_confirm_focused();
        let return_key = "exit-draft:return";
        let discard_key = "exit-draft:discard";
        let return_hover = self.hover_value(return_key);
        let discard_hover = self.hover_value(discard_key);

        let return_btn = button_shell(
            &s,
            return_key,
            SettingsButtonKind::Secondary,
            return_hover,
            true,
        )
        .track_focus(&self.exit_draft_return_focus)
        .cursor_pointer()
        .child(crate::i18n::t("返回保存"))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(return_key, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.cancel_exit_draft_guard(window, cx);
        }));
        let discard_btn = button_shell(
            &s,
            discard_key,
            SettingsButtonKind::Danger,
            discard_hover,
            true,
        )
        .track_focus(&self.exit_draft_discard_focus)
        .cursor_pointer()
        .child(crate::i18n::t("放弃草稿并退出"))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(discard_key, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.confirm_exit_draft_guard_discard(window, cx);
        }));

        let card_w = 400.0_f32.min((self.viewport_w - 32.0).max(280.0));
        let card = with_hairline_border(
            v_flex()
                .w(px(card_w))
                .px(px(22.))
                .pt(px(20.))
                .pb(px(18.))
                .rounded(px(RADIUS_DIALOG))
                .overflow_hidden()
                .bg(p.raised)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::t("有未提交的批注草稿")),
                )
                .child(
                    div()
                        .mt(px(7.))
                        .mb(px(14.))
                        .text_size(px(13.))
                        .line_height(relative(1.65))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::tf(
                            "有 {count} 条未提交的批注草稿尚未保存。返回可继续编辑并保存；放弃将丢弃这些草稿并退出。",
                            &[("count", count.to_string())],
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .pt(px(14.))
                        .gap(px(8.))
                        .items_center()
                        .justify_end()
                        .child(focus_ring(!confirm_focused, &s, return_btn))
                        .child(focus_ring(confirm_focused, &s, discard_btn)),
                ),
            p.border,
        );

        let mask = hsla(0., 0., 0., modal_shell::scrim_alpha(p.is_dark));
        Some(
            modal_shell::frame()
                .id("exit-draft:backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.cancel_exit_draft_guard(window, cx);
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(modal_shell::backdrop(mask))
                .child(modal_shell::centered().child(card)),
        )
    }
}

fn focus_ring(focused: bool, s: &SettingsStyle, button: impl IntoElement) -> Div {
    div()
        .rounded(px(CONTROL_RADIUS + 2.))
        .p(px(2.))
        .when(focused, |ring| ring.bg(s.border_focus))
        .child(button)
}
