//! 浏览器扩展引导的配对连接阶段（连接等待、真实配对确认、6 位配对码、已拒绝、已连接）。

use super::*;

impl AppView {
    pub(super) fn render_guide_connect(
        &mut self,
        s: &SettingsStyle,
        lib_name: &str,
        done_label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.pair_connected {
            return self.render_guide_connected_view(s, lib_name, done_label, cx);
        }
        if let Some(prompt) = self.pair_prompt.clone() {
            let reject_id = prompt.request_id.clone();
            let accept_id = prompt.request_id.clone();
            let card = group_surface(s).p(px(16.)).gap(px(6.)).child(
                div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(s.text_strong).child(prompt.title),
            ).child(
                div().text_size(px(12.5)).line_height(relative(1.55)).text_color(s.text2).child(prompt.body),
            );
            let foot = h_flex()
                .w_full()
                .pt(px(2.))
                .items_center()
                .justify_between()
                .child(
                    self.guide_btn("extg:deny", crate::i18n::t("拒绝"), SettingsButtonKind::Ghost, None, None, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let result = match &this.bridge {
                                Some(handle) => handle.reject_pair_request(&reject_id),
                                None => Err(crate::i18n::t("本地桥未启动").to_string()),
                            };
                            let (rejected, notice) =
                                this.apply_pair_reject_result(&reject_id, result, cx);
                            this.show_notice(notice);
                            if rejected {
                                this.set_guide_stage(GuideStage::Denied, cx);
                            } else {
                                cx.notify();
                            }
                        })),
                )
                .child(
                    self.guide_btn("extg:allow", crate::i18n::t("允许连接"), SettingsButtonKind::Primary, None, None, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let result = match &this.bridge {
                                Some(handle) => handle.approve_pair_request(&accept_id),
                                None => Err(crate::i18n::t("本地桥未启动").to_string()),
                            };
                            let (_approved, notice) =
                                this.apply_pair_approve_result(&accept_id, result, cx);
                            this.show_notice(notice);
                            cx.notify();
                        })),
                );
            return v_flex()
                .w_full()
                .gap(px(10.))
                .child(card)
                .child(Self::guide_hint(s, crate::i18n::t("只允许你刚刚操作的浏览器连接。")))
                .child(foot);
        }

        if self.bridge.is_none() {
            let err = self.bridge_error.clone();
            let card = group_surface(s).p(px(16.)).gap(px(6.)).child(
                div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(s.text_strong)
                    .child(crate::i18n::t("插件连接服务未启动")),
            ).when_some(err, |d, msg| {
                d.child(div().text_size(px(12.)).text_color(s.danger).child(msg))
            });
            let foot = h_flex().w_full().pt(px(2.)).items_center().justify_between()
                .child(
                    self.guide_btn("extg:back-home", crate::i18n::t("返回"), SettingsButtonKind::Ghost, Some(IconName::ArrowLeft), None, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_guide_stage(GuideStage::Home, cx);
                        })),
                )
                .child(
                    self.guide_btn("extg:skip", crate::i18n::t("暂时跳过"), SettingsButtonKind::Secondary, None, None, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.finish_extension_guide(true);
                            cx.notify();
                        })),
                );
            return v_flex().w_full().gap(px(10.)).child(card).child(foot);
        }

        let card = group_surface(s).p(px(16.)).gap(px(6.)).child(
            div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(s.text_strong)
                .child(crate::i18n::t("在浏览器中打开 Fullfold 扩展")),
        ).child(
            div().text_size(px(12.5)).line_height(relative(1.55)).text_color(s.text2)
                .child(crate::i18n::t("点击工具栏里的 Fullfold 图标，选择「请求连接桌面端」。")),
        );
        let foot = h_flex()
            .w_full()
            .pt(px(2.))
            .items_center()
            .justify_between()
            .child(
                self.guide_btn("extg:use-code", crate::i18n::t("使用六位配对码"), SettingsButtonKind::Ghost, None, None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_guide_stage(GuideStage::Code, cx);
                    })),
            )
            .child(
                self.guide_btn("extg:check", crate::i18n::t("检测连接"), SettingsButtonKind::Secondary, Some(IconName::RefreshCw), None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.guide_check_connection(cx);
                    })),
            );
        v_flex()
            .w_full()
            .gap(px(10.))
            .child(card)
            .child(Self::guide_hint(s, crate::i18n::t("等待浏览器发来连接请求…")))
            .child(foot)
    }

    pub(super) fn render_guide_code(
        &mut self,
        s: &SettingsStyle,
        lib_name: &str,
        done_label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.pair_connected {
            return self.render_guide_connected_view(s, lib_name, done_label, cx);
        }
        let (code, expires_left, used) = match &self.bridge {
            Some(handle) => {
                let snap = handle.pair_code();
                (Some(snap.code), snap.expires_in.as_secs(), snap.used)
            }
            None => (None, 0, false),
        };
        let display = format_pair_code_display(code.as_deref());
        let countdown = if code.is_none() {
            crate::i18n::t("插件连接服务未启动").to_string()
        } else if used {
            crate::i18n::t("配对码已使用，重新生成可配对其他浏览器").to_string()
        } else if expires_left == 0 {
            crate::i18n::t("配对码已过期，请重新生成").to_string()
        } else {
            crate::i18n::tf(
                "有效期剩余 {0}:{1}",
                &[
                    ("0", format!("{}", expires_left / 60)),
                    ("1", format!("{:02}", expires_left % 60)),
                ],
            )
        };
        let code_for_copy = code.clone();
        let card = group_surface(s)
            .p(px(16.))
            .gap(px(10.))
            .items_center()
            .child(
                div()
                    .text_size(px(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(display),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(s.text2)
                    .child(crate::i18n::t("在浏览器扩展里输入这六位数字。")),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        self.guide_btn("extg:code-copy", crate::i18n::t("复制"), SettingsButtonKind::Secondary, Some(IconName::Copy), None, cx)
                            .h(px(26.))
                            .text_size(px(11.5))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(c) = &code_for_copy {
                                    cx.write_to_clipboard(ClipboardItem::new_string(c.clone()));
                                    this.show_notice(crate::i18n::t("已复制 6 位配对码").into());
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        self.guide_btn("extg:code-regen", crate::i18n::t("重新生成"), SettingsButtonKind::Ghost, Some(IconName::RotateCcw), None, cx)
                            .h(px(26.))
                            .text_size(px(11.5))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(handle) = &this.bridge {
                                    handle.refresh_pair_code();
                                    this.pair_conn_at = None;
                                    this.show_notice(crate::i18n::t("已刷新配对码").into());
                                    cx.notify();
                                }
                            })),
                    ),
            );
        let foot = h_flex()
            .w_full()
            .pt(px(2.))
            .items_center()
            .justify_between()
            .child(
                self.guide_btn("extg:back-connect", crate::i18n::t("返回"), SettingsButtonKind::Ghost, Some(IconName::ArrowLeft), None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_guide_stage(GuideStage::Connect, cx);
                    })),
            )
            .child(
                self.guide_btn("extg:code-check", crate::i18n::t("检测连接"), SettingsButtonKind::Secondary, Some(IconName::RefreshCw), None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.guide_check_connection(cx);
                    })),
            );
        v_flex()
            .w_full()
            .gap(px(10.))
            .child(card)
            .child(Self::guide_hint(s, countdown))
            .child(foot)
    }

    pub(super) fn render_guide_denied(
        &mut self,
        s: &SettingsStyle,
        done_label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let card = group_surface(s).p(px(16.)).child(
            div()
                .text_size(px(12.5))
                .line_height(relative(1.55))
                .text_color(s.text2)
                .child(crate::i18n::t("浏览器未连接。你可以重新请求，也可以稍后从设置里安装扩展。")),
        );
        let foot = h_flex()
            .w_full()
            .pt(px(2.))
            .items_center()
            .justify_between()
            .child(
                self.guide_btn("extg:done", done_label, SettingsButtonKind::Ghost, None, None, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.finish_extension_guide(true);
                        cx.notify();
                    })),
            )
            .child(
                self.guide_btn("extg:retry", crate::i18n::t("重新连接"), SettingsButtonKind::Primary, None, Some(IconName::ChevronRight), cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_guide_stage(GuideStage::Connect, cx);
                    })),
            );
        v_flex().w_full().gap(px(10.)).child(card).child(foot)
    }

    fn render_guide_connected_view(
        &mut self,
        s: &SettingsStyle,
        lib_name: &str,
        done_label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let card = group_surface(s)
            .p(px(16.))
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::CircleCheck, 16., s.ok_dot))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(crate::i18n::t("浏览器扩展已连接")),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(s.text2)
                    .child(crate::i18n::tf(
                        "可以把网页、图片和视频收藏到「{lib}」。",
                        &[("lib", lib_name.to_string())],
                    )),
            );
        let foot = h_flex().w_full().pt(px(2.)).justify_end().child(
            self.guide_btn("extg:finish", done_label, SettingsButtonKind::Primary, None, None, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.finish_extension_guide(false);
                    cx.notify();
                })),
        );
        v_flex().w_full().gap(px(10.)).child(card).child(foot)
    }
}
