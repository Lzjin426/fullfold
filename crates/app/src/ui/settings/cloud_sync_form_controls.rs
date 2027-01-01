//! 云同步表单共享控件：服务商入口卡片、字段壳与密钥显示切换。

use crate::palette::mix;
use fullfold_core::CloudSyncProvider;
use gpui_kit::component::input::{Input, InputState};

use super::cloud_sync::{cloud_icon_tile, *};
use super::rows::*;
use super::*;

impl AppView {
    pub(super) fn cloud_service_card(
        &mut self,
        p: &crate::palette::Palette,
        s: &SettingsStyle,
        id: &'static str,
        provider: CloudSyncProvider,
        icon: IconName,
        title: String,
        desc: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.hover_value(id);
        let bg = mix(s.group_bg, s.control_bg, hover);
        let card = h_flex()
            .id(id)
            .flex_1()
            .min_w(px(0.))
            .min_h(px(78.))
            .items_center()
            .gap(px(12.))
            .p(px(15.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(bg)
            .cursor_pointer()
            .hover(move |d| d.bg(mix(s.group_bg, s.control_bg, 1.0)))
            .child(cloud_icon_tile(p, s, icon, 38.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(desc),
                    ),
            )
            .child(icon_el(IconName::ChevronRight, 15., s.text3));
        cloud_keyboard_control(card, p.accent, true)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(id, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.cloud_start_provider(provider, window, cx);
            }))
    }

    pub(super) fn cloud_form_field(
        &self,
        s: &SettingsStyle,
        label: String,
        control: impl IntoElement,
    ) -> Div {
        v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(label),
            )
            .child(control)
    }

    pub(super) fn cloud_secret_field(
        &mut self,
        s: &SettingsStyle,
        label: String,
        input: &gpui_kit::Entity<InputState>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let visible = self.cloud_sync.show_secret;
        let eye_id = "set:conn:cloud:secret-eye";
        let eye_label = if visible { ct("隐藏") } else { ct("显示") };
        let eye = self
            .cloud_hover_button(
                s,
                eye_id,
                SettingsButtonKind::Ghost,
                eye_label,
                !disabled,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.cloud_toggle_secret_visibility(window, cx);
            }));
        let shell = input_shell(s, ControlWidth::Auto)
            .w_full()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(input).appearance(false).disabled(disabled)),
            )
            .child(eye);
        self.cloud_form_field(s, label, shell)
    }
}
