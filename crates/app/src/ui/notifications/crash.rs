//! 启动闪退可选上报通知卡：非阻断停在右上角，不抓焦点、不拦按键。

use super::*;

/// 渲染崩溃上报卡；返回 `None` 表示当前没有待报记录（卡片会被移除）。
pub(super) fn render_crash_notice_card(
    app: &AppView,
    card: &NoticeCard,
    now: Instant,
    cx: &mut Context<AppView>,
) -> Option<AnyElement> {
    if !app.crash.has_pending() {
        return None;
    }
    let p = app.palette;
    let age = now.saturating_duration_since(card.shown_at).as_secs_f32();
    let enter = super::notice_enter(age, cx.reduce_motion());
    let card_id = card.id;
    let sending = app.crash.sending;
    let preview_open = app.crash.preview_open;
    let error = app.crash.error.clone();
    #[cfg(feature = "devtools")]
    let is_probe_owner = app
        .notices
        .cards
        .first()
        .is_some_and(|latest| latest.id == card_id);

    let close_key = "notice:crash:close";
    let close_hover = app.hover_value(close_key);
    let mut close_button = div()
        .id(("notice-close", card_id))
        .relative()
        .w(px(24.))
        .h(px(24.))
        .rounded(px(RADIUS_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(alpha_mul(p.hover, close_hover))
        .child(icon_el(
            IconName::X,
            12.,
            mix(p.text_tertiary, p.text, close_hover),
        ))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(close_key, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.crash_notice_ignore(cx);
        }));
    #[cfg(feature = "devtools")]
    if is_probe_owner {
        close_button = close_button.child(crate::devtools::rect_probe(
            app.devtools_hub.rects.notice_close.clone(),
        ));
    }

    let preview_key = "notice:crash:preview";
    let preview_hover = app.hover_value(preview_key);
    let preview_label = if preview_open {
        crate::i18n::t("收起内容")
    } else {
        crate::i18n::t("查看将发送的内容")
    };
    let preview_toggle = text_button(
        &p,
        preview_key,
        TextButtonKind::Ghost,
        preview_hover,
    )
    .h(px(26.))
    .px(px(8.))
    .cursor_pointer()
    .child(preview_label)
    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
        this.set_hover_target(preview_key, if *hovered { 1. } else { 0. });
        cx.notify();
    }))
    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
        this.crash_notice_toggle_preview(cx);
    }));

    let ignore_key = "notice:crash:ignore";
    let ignore_hover = app.hover_value(ignore_key);
    let ignore_button = text_button(
        &p,
        ignore_key,
        TextButtonKind::Secondary,
        ignore_hover,
    )
    .h(px(26.))
    .px(px(10.))
    .cursor_pointer()
    .child(crate::i18n::t("忽略"))
    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
        this.set_hover_target(ignore_key, if *hovered { 1. } else { 0. });
        cx.notify();
    }))
    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
        this.crash_notice_ignore(cx);
    }));

    let send_key = "notice:crash:send";
    let send_hover = app.hover_value(send_key);
    let send_label = if sending {
        crate::i18n::t("正在发送…")
    } else if error.is_some() {
        crate::i18n::t("重试发送")
    } else {
        crate::i18n::t("发送崩溃信息")
    };
    #[allow(unused_mut)]
    let mut send_button = text_button(
        &p,
        send_key,
        TextButtonKind::Primary,
        send_hover,
    )
    .h(px(26.))
    .px(px(11.))
    .child(send_label)
    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
        this.set_hover_target(send_key, if *hovered { 1. } else { 0. });
        cx.notify();
    }));
    if !sending {
        send_button = send_button.cursor_pointer().on_click(cx.listener(
            |this, _: &ClickEvent, window, cx| {
                this.crash_notice_send(window, cx);
            },
        ));
    }
    #[cfg(feature = "devtools")]
    if is_probe_owner {
        send_button = send_button.child(crate::devtools::rect_probe(
            app.devtools_hub.rects.notice_action.clone(),
        ));
    }

    let mut card_el = v_flex()
        .id(("notice-card", card_id))
        .w_full()
        .p(px(12.))
        .gap(px(6.))
        .rounded(px(RADIUS_NOTIFICATION))
        .bg(p.raised)
        .shadow(popup_shadow(p.is_dark))
        .occlude()
        .opacity(enter)
        .mt(px(-6.0 * (1.0 - enter)))
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(
                    div()
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(p.subtle)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Info, 14., p.text_secondary)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .text_ellipsis()
                        .child(card.title.clone()),
                )
                .child(close_button),
        )
        .child(
            div()
                .pl(px(32.))
                .text_size(px(12.))
                .line_height(relative(1.4))
                .text_color(p.text_secondary)
                .child(card.body.clone()),
        );
    if preview_open {
        card_el = card_el.child(
            div()
                .ml(px(32.))
                .p(px(8.))
                .rounded(px(crate::palette::RADIUS_CHIP))
                .bg(p.subtle)
                .text_size(px(11.))
                .line_height(relative(1.45))
                .text_color(p.text_secondary)
                .child(app.crash.preview_text()),
        );
    }
    if let Some(error) = error {
        card_el = card_el.child(
            div()
                .pl(px(32.))
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(p.danger)
                .child(error),
        );
    }
    card_el = card_el.child(
        h_flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .pt(px(2.))
            .child(preview_toggle)
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(ignore_button)
                    .child(send_button),
            ),
    );
    Some(card_el.into_any_element())
}
