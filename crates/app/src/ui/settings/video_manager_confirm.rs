//! 释放离线视频的确认层（默认聚焦「取消」并带蓝色 focus ring，Tab 在取消/确认间循环）。

use super::style::VideoManagerStyle;
use super::*;

use crate::palette::{
    RADIUS_BUTTON, RADIUS_CARD, RADIUS_DIALOG, alpha_mul, inner_border_radius, mix,
};
use crate::state::video_manager::VideoReleaseConfirm;
use crate::ui::shared::modal_shell;
use crate::ui::widgets::{
    asset_img, icon_el, with_hairline_border, with_hairline_border_stateful,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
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
        let vm = VideoManagerStyle::new(&p);
        Some(self.render_video_release_confirm(&vm, &p, &confirm, cx))
    }

    pub(super) fn render_video_release_confirm(
        &mut self,
        vm: &VideoManagerStyle,
        p: &crate::palette::Palette,
        confirm: &VideoReleaseConfirm,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = confirm.targets.len();
        let (title, body, ok_label) = Self::video_manager_confirm_text(confirm);
        let cancel_key = "vm:confirm-cancel";
        let ok_key = "vm:confirm-ok";
        let cancel_hover = self.hover_value(cancel_key);
        let ok_hover = self.hover_value(ok_key);
        let busy = confirm.busy;
        let can_confirm = confirm.can_confirm();
        let cancel_focused = !confirm.confirm_focused;
        let confirm_focused = confirm.confirm_focused;

        // 待释放项清单：真实封面缩略图 + 标题 + 大小（与执行目标集合一致）。
        let entries = self
            .storage_usage
            .as_ref()
            .map(|report| report.offline_videos.clone())
            .unwrap_or_default();
        let mut target_rows = Vec::with_capacity(count);
        for target in &confirm.targets {
            let entry = entries
                .iter()
                .find(|entry| entry.item_id == target.item_id && entry.video_id == target.video_id);
            let title = entry
                .map(|entry| entry.title.clone())
                .filter(|title| !title.trim().is_empty())
                .or_else(|| {
                    (count == 1)
                        .then(|| confirm.single_title.clone())
                        .flatten()
                        .filter(|title| !title.trim().is_empty())
                })
                .unwrap_or_else(|| crate::i18n::t("未命名视频").to_string());
            let bytes = entry.map(|entry| entry.bytes).unwrap_or(if count == 1 {
                confirm.bytes
            } else {
                0
            });
            let thumb = self.thumb_for(&target.item_id, 256);
            target_rows.push((title, bytes, thumb));
        }

        let cancel_bg = mix(vm.card, vm.primary, 0.04 * cancel_hover);
        let cancel_fg = mix(vm.secondary, vm.primary, cancel_hover);
        let cancel_btn = with_hairline_border_stateful(
            div()
                .id(cancel_key)
                .track_focus(&self.video_manager_cancel_focus)
                .h(px(32.))
                .px(px(14.))
                .rounded(px(RADIUS_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .bg(cancel_bg)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cancel_fg)
                .whitespace_nowrap()
                .child(crate::i18n::t("取消")),
            vm.divider,
        );
        let cancel_btn = if !busy {
            let btn = cancel_btn
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(cancel_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.cancel_video_release_confirm(window, cx);
                }));
            confirm_focus_ring(cancel_focused, p, btn)
        } else {
            confirm_focus_ring(cancel_focused, p, cancel_btn.opacity(0.55))
        };

        let danger_bg = if can_confirm && !busy {
            mix(vm.danger, vm.danger_hover, ok_hover)
        } else {
            alpha_mul(vm.danger, 0.45)
        };
        let ok_btn = div()
            .id(ok_key)
            .h(px(32.))
            .px(px(14.))
            .rounded(px(RADIUS_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.video_manager_danger_focus)
            .bg(danger_bg)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(white())
            .whitespace_nowrap()
            .child(if busy {
                crate::i18n::t("正在释放…").to_string()
            } else {
                ok_label
            });
        let ok_btn = if can_confirm && !busy {
            let btn = ok_btn
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(ok_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.execute_video_release_confirm(window, cx);
                }));
            confirm_focus_ring(confirm_focused, p, btn)
        } else {
            confirm_focus_ring(confirm_focused, p, ok_btn.opacity(0.78))
        };

        let mut targets_card = v_flex()
            .id("vm:confirm-targets")
            .w_full()
            .max_h(px(190.))
            .overflow_y_scrollbar()
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(RADIUS_CARD))
            .bg(vm.card);
        targets_card = with_hairline_border_stateful(targets_card, vm.divider);
        for (title, bytes, thumb) in target_rows {
            let mut thumb_box = div()
                .flex_shrink_0()
                .w(px(52.))
                .h(px(30.))
                .rounded(px(4.))
                .bg(vm.thumb_bg);
            thumb_box = with_hairline_border(thumb_box, alpha_mul(vm.divider, 0.8));
            if let Some(path) = thumb {
                thumb_box = thumb_box.child(
                    asset_img(&path)
                        .size_full()
                        .rounded(px(inner_border_radius(4., 1.0)))
                        .object_fit(ObjectFit::Cover),
                );
            } else {
                thumb_box = thumb_box.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Video, 14., vm.sub)),
                );
            }
            targets_card = targets_card.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .child(thumb_box)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(vm.primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(12.))
                            .text_color(vm.sub)
                            .child(crate::video_intake::bytes_label(bytes)),
                    ),
            );
        }

        let card_w = 410.0_f32.min((self.viewport_w - 32.0).max(280.0));
        let mut card = v_flex()
            .w(px(card_w))
            .rounded(px(RADIUS_DIALOG))
            .bg(vm.shell)
            .shadow(vm.dialog_shadow.clone())
            .p(px(22.))
            .gap(px(12.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(16.))
                    .line_height(relative(1.35))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(vm.primary)
                    .child(title),
            )
            .child(targets_card)
            .child(
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(13.))
                    .line_height(relative(1.65))
                    .text_color(vm.secondary)
                    .child(body),
            );
        if let Some(error) = confirm.error.clone() {
            card = card.child(
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(12.5))
                    .line_height(relative(1.45))
                    .text_color(vm.danger)
                    .child(error),
            );
        }
        let card = card.child(
            h_flex()
                .w_full()
                .pt(px(4.))
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(cancel_btn)
                .child(ok_btn),
        );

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
                modal_shell::scrim_alpha(vm.is_dark),
            )))
            .child(modal_shell::centered().child(card))
    }
}

/// 危险确认按钮外层焦点环：默认停在「取消」时显示蓝色 focus ring。
fn confirm_focus_ring(focused: bool, p: &crate::palette::Palette, button: impl IntoElement) -> Div {
    div()
        .rounded(px(RADIUS_BUTTON + 2.))
        .p(px(2.))
        .when(focused, |ring| {
            ring.shadow(crate::ui::shared::pill::focus_ring(p.accent))
        })
        .child(button)
}
