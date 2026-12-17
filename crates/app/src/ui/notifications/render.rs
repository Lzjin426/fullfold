//! Rendering for toast and notification layers.

use super::*;

impl AppView {
    /// 窗口根层的两层提示：顶部居中 Toast + 右上角持久通知卡。
    pub fn render_notice_layers(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let now = Instant::now();
        let mut out: Vec<AnyElement> = Vec::new();
        let vw = self.viewport_w;

        // 没有通知卡时清空探针槽：卡片关闭后重新读状态必须得到 null。
        // 有卡片时不预清（矩形由本帧 prepaint 回填），避免渲染与落盘之间出现瞬时 null；
        // 例外是最新卡没有动作按钮——动作探针本帧不会挂载，留存旧矩形会给出过期状态。
        #[cfg(feature = "devtools")]
        let probe_owner = notice_probe_owner(&self.notices.cards);
        #[cfg(feature = "devtools")]
        match probe_owner {
            None => {
                self.devtools_hub.rects.notice_close.set(None);
                self.devtools_hub.rects.notice_action.set(None);
            }
            Some((_, false)) => self.devtools_hub.rects.notice_action.set(None),
            Some((_, true)) => {}
        }

        // 方案 A：插件自动连接请求的顶部温和确认条（不抢焦点、不锁死界面）。
        if let Some(prompt) = self.pair_prompt.clone() {
            let banner_w = 440.0_f32.min((vw - 32.0).max(260.0));
            let left = ((vw - banner_w) * 0.5).max(8.0);
            let reject_hover = self.hover_value("pair-request:reject");
            let accept_hover = self.hover_value("pair-request:accept");
            let reject_id = prompt.request_id.clone();
            let accept_id = prompt.request_id.clone();
            let banner = v_flex()
                .id("pair-request-banner")
                .absolute()
                .top(px(TOAST_TOP))
                .left(px(left))
                .w(px(banner_w))
                .p(px(12.))
                .gap(px(8.))
                .rounded(px(RADIUS_NOTIFICATION))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(p.accent_soft)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::Info, 14., p.accent)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .text_ellipsis()
                                .child(prompt.title.clone()),
                        ),
                )
                .child(
                    div()
                        .pl(px(32.))
                        .text_size(px(12.))
                        .line_height(relative(1.4))
                        .text_color(p.text_secondary)
                        .child(prompt.body.clone()),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            text_button(
                                &p,
                                "pair-request:reject",
                                TextButtonKind::Secondary,
                                reject_hover,
                            )
                            .h(px(26.))
                            .px(px(10.))
                            .cursor_pointer()
                            .child(crate::i18n::t("拒绝"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "pair-request:reject",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(handle) = &this.bridge {
                                    let _ = handle.reject_pair_request(&reject_id);
                                }
                                this.pair_prompt = None;
                                this.show_notice(crate::i18n::t("已拒绝插件连接请求").into());
                                cx.notify();
                            })),
                        )
                        .child(
                            text_button(
                                &p,
                                "pair-request:accept",
                                TextButtonKind::Primary,
                                accept_hover,
                            )
                            .h(px(26.))
                            .px(px(12.))
                            .cursor_pointer()
                            .child(crate::i18n::t("允许"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "pair-request:accept",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let result = match &this.bridge {
                                    Some(handle) => handle.approve_pair_request(&accept_id),
                                    None => Err(crate::i18n::t("本地桥未启动").to_string()),
                                };
                                this.pair_prompt = None;
                                match result {
                                    Ok(()) => {
                                        this.pair_connected = true;
                                        this.pair_conn_at = None;
                                        this.show_notice(
                                            crate::i18n::t("已允许插件连接，之后会自动记住本浏览器").into(),
                                        );
                                    }
                                    Err(error) => {
                                        this.show_notice(crate::i18n::tf("允许插件连接失败：{error}", &[("error", format!("{}", error))]));
                                    }
                                }
                                cx.notify();
                            })),
                        ),
                );
            out.push(banner.into_any_element());
        }

        if let Some(toast) = self.notices.toast.clone() {
            let alpha = toast.alpha(now);
            if alpha > 0.001 {
                let undo = toast.kind == ToastKind::Undo;
                let resolved = toast.kind == ToastKind::Resolved;
                let text_len = toast.text.chars().count() as f32 * 13.0;
                let w = (text_len + if undo { 118.0 } else { 74.0 })
                    .clamp(176.0, 440.0)
                    .min((vw - 32.0).max(160.0));
                let left = ((vw - w) * 0.5).max(8.0);
                let (icon, tint) = match (toast.kind, toast.tone) {
                    (ToastKind::Undo, _) => (IconName::RotateCcw, p.accent),
                    (_, Tone::Danger) => (IconName::CircleAlert, p.danger),
                    (_, Tone::Success) => (IconName::CircleCheck, p.accent),
                    _ => (IconName::Info, p.text_secondary),
                };
                let tile_bg = match toast.tone {
                    Tone::Danger => alpha_mul(p.danger, 0.12),
                    _ => p.accent_soft,
                };
                let mut toast_el = h_flex()
                    .id("toast:root")
                    .absolute()
                    .top(px(TOAST_TOP))
                    .left(px(left))
                    .w(px(w))
                    .h(px(TOAST_H))
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(RADIUS_TOAST))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(popup_shadow(p.is_dark))
                    .occlude()
                    .items_center()
                    .opacity(alpha)
                    .mt(px(6.0 * (1.0 - alpha)))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.notices.toast_hover(*hovered, Instant::now());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(RADIUS_CONTROL))
                            .bg(tile_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(icon, 14., tint)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(toast.text.clone()),
                    );
                if undo {
                    let undo_hover = self.hover_value("notice:toast:undo");
                    toast_el = toast_el.child(
                        text_button(
                            &p,
                            "notice:toast:undo",
                            TextButtonKind::AccentSoft,
                            undo_hover,
                        )
                        .h(px(28.))
                        .px(px(10.))
                        .cursor_pointer()
                        .child(crate::i18n::t("撤销"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "notice:toast:undo",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.undo_from_toast(cx);
                        })),
                    );
                } else if resolved {
                    toast_el = toast_el.child(
                        div()
                            .h(px(24.))
                            .px(px(2.))
                            .flex()
                            .items_center()
                            .child(icon_el(IconName::Check, 13., p.accent)),
                    );
                }
                out.push(toast_el.into_any_element());
            }
        }

        if !self.notices.cards.is_empty() {
            let mut stack = v_flex()
                .absolute()
                .top(px(NOTICE_TOP))
                .right(px(16.))
                .w(px(NOTICE_W))
                .gap(px(8.));
            for card in self.notices.cards.iter().take(NOTICE_MAX).cloned() {
                let age = now.saturating_duration_since(card.shown_at).as_secs_f32();
                let enter = (age / 0.20).clamp(0.0, 1.0);
                let (icon, tint, tile_bg) = match card.tone {
                    Tone::Danger => (
                        IconName::CircleAlert,
                        p.danger,
                        alpha_mul(p.danger, 0.12),
                    ),
                    Tone::Success => (IconName::CircleCheck, p.accent, p.accent_soft),
                    Tone::Neutral => (IconName::Info, p.accent, p.accent_soft),
                };
                let action_label = match card.action.as_ref() {
                    Some(NoticeAction::RetryRescan) => Some(crate::i18n::t("重试扫描")),
                    Some(NoticeAction::OpenConnections) => Some(crate::i18n::t("连接设置")),
                    Some(NoticeAction::OpenExtension) => Some(crate::i18n::t("插件设置")),
                    Some(NoticeAction::OpenVideoSettings) => Some(crate::i18n::t("一键去安装")),
                    Some(NoticeAction::OpenLogFolder) => Some(crate::i18n::t("打开日志文件夹")),
                    Some(NoticeAction::CancelImport) => Some(crate::i18n::t("取消导入")),
                    Some(NoticeAction::RetryTagCleanup { .. }) => Some(crate::i18n::t("重试清理")),
                    None => None,
                };
                let card_id = card.id;
                let action = card.action.clone();
                let mut close_button = div()
                    .id(("notice-close", card_id))
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(RADIUS_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    // 探针是绝对定位画布：按钮自身必须是定位祖先，否则量到的是
                    // 整摞通知卡而不是这个 24×24 按钮（E2E 点击会点偏）。
                    .relative()
                    .hover(|s| s.bg(p.hover))
                    .child(icon_el(IconName::X, 12., p.text_tertiary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.notices.remove_card_id(card_id);
                        // 关闭也是一次界面状态变化：让 devtools 状态文件立刻反映
                        // 「卡片已消失、矩形探针为空」，E2E 才能拿到关闭后状态。
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }));
                #[cfg(feature = "devtools")]
                if probe_owner.is_some_and(|(id, _)| id == card_id) {
                    close_button = close_button.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.notice_close.clone(),
                    ));
                }
                let mut card_el = v_flex()
                    .id(("notice-card", card_id))
                    .w_full()
                    .p(px(12.))
                    .gap(px(6.))
                    .rounded(px(RADIUS_NOTIFICATION))
                    .bg(p.raised)
                    .border_1()
                    .border_color(mix(p.border, tint, 0.18))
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
                                    .bg(tile_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon_el(icon, 14., tint)),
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
                if let Some(label) = action_label {
                    let action_key = format!("notice:action:{card_id}");
                    let action_hover = self.hover_value(&action_key);
                    let mut action_button =
                        text_button(&p, &action_key, TextButtonKind::AccentSoft, action_hover)
                            .h(px(26.))
                            .px(px(10.))
                            .cursor_pointer()
                            // 同关闭按钮：动作探针按按钮自身矩形回填，E2E 才能点准。
                            .relative()
                            .child(label)
                            .on_hover(cx.listener({
                                let key = action_key.clone();
                                move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                // 取消导入是「进行中」的原地动作：卡片要留到后台确认完成。
                                if matches!(action.as_ref(), Some(NoticeAction::CancelImport)) {
                                    this.cancel_import(cx);
                                    return;
                                }
                                this.notices.remove_card_id(card_id);
                                #[cfg(feature = "devtools")]
                                {
                                    this.dev_dirty = true;
                                }
                                match action.clone() {
                                    Some(NoticeAction::RetryRescan) => {
                                        this.bg.send(Job::Rescan);
                                        this.show_notice(crate::i18n::t("正在重新扫描储存库…").into());
                                    }
                                    Some(NoticeAction::OpenConnections) => {
                                        this.open_settings(SettingsTab::Connections, cx);
                                    }
                                    Some(NoticeAction::OpenExtension) => {
                                        this.open_settings(SettingsTab::Extension, cx);
                                    }
                                    Some(NoticeAction::OpenVideoSettings) => {
                                        this.open_settings(SettingsTab::Advanced, cx);
                                    }
                                    Some(NoticeAction::OpenLogFolder) => {
                                        this.open_log_folder(cx);
                                    }
                                    Some(NoticeAction::RetryTagCleanup {
                                        library_root,
                                        name,
                                        delete_id,
                                    }) => {
                                        this.retry_tag_cleanup_action(
                                            library_root,
                                            name,
                                            delete_id,
                                        );
                                    }
                                    Some(NoticeAction::CancelImport) | None => {}
                                }
                                cx.notify();
                            }));
                    #[cfg(feature = "devtools")]
                    if probe_owner.is_some_and(|(id, has_action)| id == card_id && has_action) {
                        action_button = action_button.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.notice_action.clone(),
                        ));
                    }
                    card_el = card_el.child(
                        h_flex().justify_end().pt(px(2.)).child(action_button),
                    );
                }
                stack = stack.child(card_el);
            }
            out.push(stack.into_any_element());
        }

        out
    }
}
