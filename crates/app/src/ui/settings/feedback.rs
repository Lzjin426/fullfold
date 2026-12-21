//! 设置 → 意见反馈：提交表单、成功回执与「我的反馈」列表（状态标签 / 官方回复 / 截图）。

use std::sync::Arc;

use super::rows::*;
use super::*;
use crate::feedback::{FeedbackDetail, FeedbackKind, MAX_DESCRIPTION_CHARS, MAX_SCREENSHOTS};
use crate::palette::Palette;
use crate::state::feedback::{FeedbackDetailState, FeedbackSubmitState, error_message};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::{Entity, Image};

/// 反馈时间戳精简成「YYYY-MM-DD HH:MM」；无法解析时原样截断。
fn format_feedback_time(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized = trimmed.replace('T', " ");
    normalized
        .split('.')
        .next()
        .unwrap_or(&normalized)
        .chars()
        .take(16)
        .collect()
}

impl AppView {
    pub(super) fn render_settings_feedback(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let input = self.ensure_feedback_input(window, cx);
        let success = self
            .feedback
            .submit
            .success()
            .map(|(number, tracking)| (number, tracking.to_string()));
        let submit_section = match success {
            Some((number, tracking)) => {
                self.render_feedback_success(&s, number, &tracking, cx)
            }
            None => self.render_feedback_form(&s, &input, cx),
        };
        let list_section = self.render_feedback_list(&s, cx);
        v_flex()
            .gap(px(SECTION_GAP))
            .child(submit_section)
            .child(list_section)
    }

    fn render_feedback_form(
        &mut self,
        s: &SettingsStyle,
        input: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let kind = self.feedback.kind;
        let desc_error = self.feedback.description_error;
        let desc_len = self.feedback.description.chars().count();
        let over_limit = desc_len > MAX_DESCRIPTION_CHARS;
        let attachment_error = self.feedback.attachment_error;
        let attachment_busy = self.feedback.attachment_busy;
        let attachments: Vec<(Option<Arc<Image>>, String, String)> = self
            .feedback
            .attachments
            .iter()
            .map(|item| {
                (
                    item.preview.clone(),
                    item.kind.mime().to_string(),
                    item.size_label(),
                )
            })
            .collect();
        let attachment_count = attachments.len();
        let include_diagnostics = self.feedback.include_diagnostics;
        let submit_state = self.feedback.submit.clone();
        let submitting = submit_state.is_submitting();
        let endpoint_configured = crate::feedback::configured_endpoint().is_some();

        // ---- 反馈类型 ----
        let mut kind_seg = neutral_seg(s);
        for option in FeedbackKind::ALL {
            let key = format!("set:fb:kind:{}", option.as_str());
            let active = kind == option;
            let hover = self.hover_value(&key);
            let hover_key = key.clone();
            kind_seg = kind_seg.child(
                neutral_seg_option(s, key, crate::i18n::t(option.label_key()), active, hover)
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.feedback_set_kind(option, cx);
                    })),
            );
        }
        let kind_row = setting_row_custom(
            s,
            row_info(s, crate::i18n::t("反馈类型"), None),
            kind_seg,
        );

        // ---- 问题描述（必填，行内校验） ----
        let desc_border = if desc_error.is_some() {
            s.danger
        } else {
            s.border_soft
        };
        let counter_color = if over_limit { s.danger } else { s.text3 };
        let mut desc_block = v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(crate::i18n::t("问题描述")),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(s.danger)
                                    .child("*"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(counter_color)
                            .child(format!("{desc_len} / {MAX_DESCRIPTION_CHARS}")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(desc_border)
                    .bg(s.control_bg)
                    .px(px(8.))
                    .py(px(6.))
                    .child(
                        Textarea::new(input)
                            .appearance(false)
                            .bordered(false)
                            .readonly(submitting)
                            .w_full()
                            .text_size(px(CONTROL_FONT_SIZE))
                            .text_color(s.text),
                    ),
            );
        if let Some(key) = desc_error {
            desc_block = desc_block.child(
                div()
                    .text_size(px(11.5))
                    .text_color(s.danger)
                    .child(crate::i18n::t(key)),
            );
        }

        // ---- 截图（拖拽传图：0～3 张，超限拦截；子区域 on_drop 阻止冒泡到根窗口） ----
        let at_limit = attachment_count >= MAX_SCREENSHOTS;
        let drop_enabled = !at_limit && !attachment_busy && !submitting;
        let accent = p.accent;
        let accent_soft = p.accent_soft;
        let drop_title = if attachment_busy {
            crate::i18n::t("读取中…").to_string()
        } else if at_limit {
            crate::i18n::t("最多上传 3 张截图").to_string()
        } else {
            crate::i18n::t("拖拽截图到这里").to_string()
        };
        let drop_hint = if attachment_busy {
            crate::i18n::t("正在读取并校验图片…").to_string()
        } else if at_limit {
            crate::i18n::t("可移除一张后继续拖入").to_string()
        } else {
            crate::i18n::t("支持 PNG、JPEG、WebP、GIF；可从文件管理器或浏览器拖入").to_string()
        };
        let drop_icon_color = if drop_enabled { accent } else { s.text3 };
        let drop_zone = v_flex()
            .id("set:fb:drop")
            .w_full()
            .min_h(px(94.))
            .px(px(14.))
            .py(px(14.))
            .gap(px(4.))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_dashed()
            .border_color(if drop_enabled { s.border_focus } else { s.border_soft })
            .bg(if drop_enabled {
                s.control_bg
            } else {
                crate::palette::alpha_mul(s.control_bg, 0.55)
            })
            .items_center()
            .justify_center()
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                if drop_enabled {
                    style.bg(accent_soft).border_color(accent)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, _window, cx| {
                // 阻止事件冒泡到根窗口，避免把反馈截图误导入图库。
                cx.stop_propagation();
                this.interaction.drag_count = 0;
                let paths = paths.paths().to_vec();
                this.feedback_add_dropped_screenshots(paths, cx);
            }))
            .child(icon_el(IconName::ImageUp, 20., drop_icon_color))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if drop_enabled { s.text_strong } else { s.text2 })
                    .child(drop_title),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.36))
                    .text_color(s.text2)
                    .text_center()
                    .child(drop_hint),
            );
        let mut attach_block = v_flex()
            .w_full()
            .gap(px(8.))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("截图")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.36))
                            .text_color(s.text2)
                            .child(crate::i18n::tf(
                                "可选，最多 {max} 张；单张不超过 5 MB",
                                &[("max", MAX_SCREENSHOTS.to_string())],
                            )),
                    ),
            )
            .child(drop_zone);
        for (index, (preview, mime, size)) in attachments.into_iter().enumerate() {
            let remove_key = format!("set:fb:remove:{index}");
            let remove_hover = self.hover_value(&remove_key);
            let remove_fg = crate::palette::mix(s.text2, s.text_strong, remove_hover);
            let hover_id = remove_key.clone();
            let tag = crate::i18n::tf("截图 {index}", &[("index", format!("{}", index + 1))]);
            let mut tile = h_flex()
                .w_full()
                .items_center()
                .gap(px(10.))
                .rounded(px(CONTROL_RADIUS))
                .border_1()
                .border_color(s.border_soft)
                .bg(s.control_bg)
                .p(px(7.));
            if let Some(image) = preview {
                tile = tile.child(
                    div()
                        .w(px(72.))
                        .h(px(52.))
                        .flex_shrink_0()
                        .rounded(px(7.))
                        .overflow_hidden()
                        .child(
                            img(image)
                                .size_full()
                                .rounded(px(crate::palette::inner_border_radius(7., 1.)))
                                .object_fit(ObjectFit::Cover),
                        ),
                );
            }
            tile = tile
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(1.))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text)
                                .child(tag),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(s.text3)
                                .child(format!("{mime} · {size}")),
                        ),
                )
                .child(
                    button_shell(
                        s,
                        &remove_key,
                        SettingsButtonKind::Ghost,
                        remove_hover,
                        !submitting,
                    )
                    .child(icon_el(IconName::Trash, 12., remove_fg))
                    .child(crate::i18n::t("移除截图"))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&hover_id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.feedback_remove_attachment(index, cx);
                    })),
                );
            attach_block = attach_block.child(tile);
        }
        if let Some(key) = attachment_error {
            attach_block = attach_block.child(
                div()
                    .text_size(px(11.5))
                    .text_color(s.danger)
                    .child(crate::i18n::t(key)),
            );
        }

        // ---- 诊断信息开关（默认勾选，可由用户显式关闭）与隐私说明 ----
        // 说明较长，允许换行完整展示，避免窄窗或英文被单行省略号截断关键隐私承诺。
        let diag_info = h_flex()
            .flex_1()
            .min_w(px(0.))
            .items_start()
            .gap(px(11.))
            .child(app_tile(s, IconName::Shield))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text_strong)
                            .child(crate::i18n::t("附带诊断信息")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.36))
                            .text_color(s.text2)
                            .child(crate::i18n::t(
                                "软件版本、系统版本与最近脱敏日志，用于更快定位问题；不含图库内容、剪藏正文或本地路径",
                            )),
                    ),
            );
        let diag_row = setting_row_clickable_custom(
            s,
            "set:fb:diag",
            diag_info,
            ink_switch(s, include_diagnostics),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.feedback_toggle_diagnostics(cx);
        }));
        let privacy = muted_note(
            s,
            crate::i18n::t(
                "仅上传你填写的内容、所选截图，以及勾选时附带的脱敏诊断信息；不会上传图库内容、剪藏正文或本地文件路径。",
            ),
        );

        // ---- 提交按钮 / 失败重试 ----
        let failed = match &submit_state {
            FeedbackSubmitState::Failed { error } => Some(error_message(error)),
            _ => None,
        };
        // 读取附件期间禁止提交，避免提交快照与异步读取完成竞态。
        let submit_enabled = submit_state.allows_submit() && !attachment_busy;
        let submit_hover = self.hover_value("set:fb:submit");
        let submit_label = if submitting {
            crate::i18n::t("提交中…")
        } else if failed.is_some() {
            crate::i18n::t("重新提交")
        } else {
            crate::i18n::t("提交反馈")
        };
        let submit_button = button_shell(
            s,
            "set:fb:submit",
            SettingsButtonKind::Primary,
            submit_hover,
            submit_enabled,
        )
        .child(submit_label)
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:fb:submit", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.feedback_submit(window, cx);
        }));
        let mut footer = v_flex().w_full().gap(px(8.)).pt(px(2.));
        if let Some(message) = failed {
            footer = footer.child(
                div()
                    .w_full()
                    .text_size(px(12.))
                    .line_height(relative(1.45))
                    .text_color(s.danger)
                    .child(message),
            );
        }
        footer = footer.child(h_flex().w_full().justify_end().child(submit_button));

        let mut form_body = v_flex()
            .w_full()
            .gap(px(12.))
            .py(px(8.))
            .child(div().w_full().child(kind_row))
            .child(desc_block)
            .child(attach_block)
            .child(div().w_full().child(diag_row))
            .child(privacy);
        if !endpoint_configured {
            form_body = form_body.child(
                div()
                    .w_full()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.warn_text)
                    .child(crate::i18n::t("反馈服务暂未配置，暂时无法提交或同步")),
            );
        }
        form_body = form_body.child(footer);

        section(
            crate::i18n::t("提交反馈"),
            s,
            vec![div().w_full().child(form_body)],
        )
    }

    fn render_feedback_success(
        &mut self,
        s: &SettingsStyle,
        _number: u64,
        tracking: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let continue_hover = self.hover_value("set:fb:continue");
        let continue_button = button_shell(
            s,
            "set:fb:continue",
            SettingsButtonKind::Secondary,
            continue_hover,
            true,
        )
        .child(crate::i18n::t("继续反馈"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:fb:continue", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.feedback_continue(cx);
        }));
        let receipt = v_flex()
            .w_full()
            .gap(px(9.))
            .py(px(14.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::Check, 16., ok_text(s)))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(crate::i18n::t("反馈已提交")),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::tf(
                        "追踪编号：{tracking}",
                        &[("tracking", tracking.to_string())],
                    )),
            )
            .child(muted_note(
                s,
                crate::i18n::t("可在下方「我的反馈」查看处理状态与官方回复；关闭重启后仍会保留。"),
            ))
            .child(h_flex().w_full().justify_end().child(continue_button));
        section(
            crate::i18n::t("提交反馈"),
            s,
            vec![div().w_full().child(receipt)],
        )
    }

    fn render_feedback_list(&mut self, s: &SettingsStyle, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let records = self.feedback.records.clone();
        let pending = self.feedback.refresh_pending;
        let refresh_hover = self.hover_value("set:fb:refresh");
        let refresh_fg = crate::palette::mix(s.text2, s.text_strong, refresh_hover);
        let refresh_button = button_shell(
            s,
            "set:fb:refresh",
            SettingsButtonKind::Secondary,
            refresh_hover,
            !pending,
        )
        .child(icon_el(IconName::RefreshCw, 11.5, refresh_fg))
        .child(if pending {
            crate::i18n::t("同步中…")
        } else {
            crate::i18n::t("刷新")
        })
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:fb:refresh", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.feedback_refresh_all(cx);
        }));
        let header = setting_row_custom(
            s,
            row_info(
                s,
                crate::i18n::t("我的反馈"),
                Some(crate::i18n::t("仅保存在本机，免登录；状态与官方回复来自反馈仓库").to_string()),
            ),
            refresh_button,
        );
        let mut rows: Vec<Div> = vec![header];
        if records.is_empty() {
            rows.push(
                div()
                    .w_full()
                    .py(px(16.))
                    .child(muted_note(s, crate::i18n::t("还没有提交过反馈。"))),
            );
        } else {
            for record in records {
                let number = record.number;
                let state = self.feedback.details.get(&number);
                rows.push(self.render_feedback_record(s, &p, number, state, cx));
            }
        }
        section(crate::i18n::t("我的反馈"), s, rows)
    }

    fn render_feedback_record(
        &self,
        s: &SettingsStyle,
        p: &Palette,
        number: u64,
        state: Option<&FeedbackDetailState>,
        cx: &mut Context<Self>,
    ) -> Div {
        let retry_key = format!("set:fb:retry:{number}");
        let retry_hover = self.hover_value(&retry_key);
        let mut col = v_flex().w_full().gap(px(6.)).py(px(10.));
        match state {
            Some(FeedbackDetailState::Loaded { detail, previews }) => {
                let status = detail.resolved_status();
                col = col.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(s.text_strong)
                                .child(format!("#{number}")),
                        )
                        .child(pill(crate::i18n::t(status.label()), p)),
                );
                if !detail.title.trim().is_empty() {
                    col = col.child(
                        div()
                            .w_full()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(detail.title.clone()),
                    );
                }
                if let Some(time) = detail.created_at.as_deref().map(format_feedback_time)
                    && !time.is_empty()
                {
                    col = col.child(div().text_size(px(11.)).text_color(s.text3).child(time));
                }
                col = col.child(render_feedback_replies(s, detail));
                col = col.child(render_feedback_previews(s, previews));
            }
            Some(FeedbackDetailState::Failed { error }) => {
                let hover_id = retry_key.clone();
                let retry_button = button_shell(
                    s,
                    &retry_key,
                    SettingsButtonKind::Ghost,
                    retry_hover,
                    true,
                )
                .child(crate::i18n::t("重试"))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(&hover_id, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.feedback_refresh_all(cx);
                }));
                col = col
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.text_strong)
                                    .child(format!("#{number}")),
                            )
                            .child(pill(crate::i18n::t("同步失败"), p)),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(12.))
                            .line_height(relative(1.45))
                            .text_color(s.text2)
                            .child(error_message(error)),
                    )
                    .child(h_flex().w_full().justify_end().child(retry_button));
            }
            None | Some(FeedbackDetailState::Loading) => {
                col = col
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.text_strong)
                                    .child(format!("#{number}")),
                            )
                            .child(pill(crate::i18n::t("同步中…"), p)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(s.text3)
                            .child(crate::i18n::t("正在同步状态…")),
                    );
            }
        }
        col
    }
}

fn render_feedback_replies(s: &SettingsStyle, detail: &FeedbackDetail) -> Div {
    if detail.replies.is_empty() {
        return div();
    }
    let mut replies = v_flex()
        .w_full()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text2)
                .child(crate::i18n::t("官方回复")),
        );
    for reply in &detail.replies {
        let mut entry = v_flex()
            .w_full()
            .gap(px(3.))
            .rounded(px(8.))
            .border_1()
            .border_color(s.border_soft)
            .bg(s.control_bg)
            .px(px(10.))
            .py(px(8.))
            .child(
                div()
                    .w_full()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.text)
                    .child(reply.body.clone()),
            );
        if let Some(time) = reply.created_at.as_deref().map(format_feedback_time)
            && !time.is_empty()
        {
            entry = entry.child(div().text_size(px(10.5)).text_color(s.text3).child(time));
        }
        replies = replies.child(entry);
    }
    replies
}

fn render_feedback_previews(s: &SettingsStyle, previews: &[Option<Arc<Image>>]) -> Div {
    let mut row = h_flex().w_full().flex_wrap().items_center().gap(px(8.));
    let mut any = false;
    for preview in previews {
        let Some(image) = preview else { continue };
        any = true;
        row = row.child(
            div()
                .w(px(128.))
                .h(px(92.))
                .flex_shrink_0()
                .rounded(px(8.))
                .border_1()
                .border_color(s.border_soft)
                .overflow_hidden()
                .child(
                    img(image.clone())
                        .size_full()
                        .rounded(px(crate::palette::inner_border_radius(8., 1.)))
                        .object_fit(ObjectFit::Cover),
                ),
        );
    }
    if any { row } else { div() }
}
