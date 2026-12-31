//! 旧剪藏按需重新抓取询问弹窗：极简苹果 Sheet 风格，展示核心变化与批注保留结论，
//! 由用户选择「新建剪藏」或「覆盖当前」。
//!
//! 复用 `modal_shell`、`SettingsStyle`、`button_shell`、`palette` 与 `metrics` 视觉原语。

use fullfold_core::recapture::{HighlightRetention, RecaptureChoice, RecapturePreview};

use super::*;
use crate::palette::{
    FOLDER_COLORS, RADIUS_CARD, RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_TROUGH,
};
use crate::ui::settings_modal::{button_shell, SettingsButtonKind, SettingsStyle};
use crate::ui::shared::modal_shell;

/// 根据差异预演生成简洁可读的一行变更摘要（供弹窗展示与单测核对）。
pub(crate) fn recapture_change_chips(preview: &RecapturePreview) -> Vec<String> {
    let mut parts = Vec::new();
    if preview.content_changed {
        let delta = preview.new_chars as isize - preview.old_chars as isize;
        let text = if delta > 0 {
            format!("正文更新（+{delta} 字）")
        } else if delta < 0 {
            format!("正文更新（{delta} 字）")
        } else {
            "正文有微调".to_string()
        };
        parts.push(text);
    } else {
        parts.push("正文完全一致".to_string());
    }
    if preview.title_changed {
        parts.push("标题更新".to_string());
    }
    if preview.author_changed {
        parts.push("作者更新".to_string());
    }
    if preview.published_at_changed {
        parts.push("补齐发布时间".to_string());
    }
    if preview.avatar_added {
        parts.push("补齐作者头像".to_string());
    }
    if preview.old_images != preview.new_images {
        parts.push(format!("配图 {} → {} 张", preview.old_images, preview.new_images));
    }
    if preview.old_videos != preview.new_videos {
        parts.push(format!("视频 {} → {} 个", preview.old_videos, preview.new_videos));
    }
    parts
}

/// 用户取消重新抓取时的桌面端提示：原剪藏与批注保持不动。
pub(crate) fn recapture_cancel_notice() -> &'static str {
    "已取消重新抓取，原剪藏保持不变"
}

/// 生成批注保留评估的一句话结论（返回：短结论、是否全部安全保留）。
pub(crate) fn recapture_highlight_headline(preview: &RecapturePreview) -> (String, bool) {
    let hl = &preview.highlights;
    if hl.total == 0 {
        return ("暂无批注".to_string(), true);
    }
    if !preview.content_changed {
        return ("原样保留，不受影响".to_string(), true);
    }
    if hl.all_anchored() {
        return (format!("全部 {} 条均可原位保留", hl.total), true);
    }
    (
        format!("{} 条原位保留 · {} 条转为独立批注", hl.anchored_count(), hl.detached),
        false,
    )
}

impl AppView {
    fn current_recapture_library_stamp(&self) -> Option<String> {
        self.lib.as_ref().map(crate::bg::library_stamp)
    }

    pub(crate) fn handle_recapture_prompt(
        &mut self,
        library_stamp: String,
        request_id: u64,
        item_version: String,
        item_id: crate::api::ItemId,
        item_title: String,
        payload: crate::api::CapturePayload,
        preview: RecapturePreview,
        cx: &mut Context<Self>,
    ) {
        let current = self.current_recapture_library_stamp();
        let accepted = self.modal.accept_recapture_prompt(
            current.as_deref(),
            crate::state::modal::RecapturePromptItem {
                library_stamp,
                request_id,
                item_version,
                item_id,
                item_title,
                payload,
                preview,
            },
        );
        if !accepted {
            return;
        }
        if self.modal.recapture_queue.len() > 1 {
            self.show_notice(format!(
                "已有 {} 篇旧剪藏等待确认覆盖或新建",
                self.modal.recapture_queue.len()
            ));
        }
        cx.notify();
    }

    pub(crate) fn handle_recapture_applied(
        &mut self,
        library_stamp: String,
        request_id: u64,
        item_id: crate::api::ItemId,
        choice: RecaptureChoice,
        result: std::result::Result<crate::api::CaptureReport, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.current_recapture_library_stamp();
        if !self
            .modal
            .finish_recapture(current.as_deref(), &library_stamp, request_id)
        {
            return;
        }
        match result {
            Ok(_) => {
                let msg = match choice {
                    RecaptureChoice::Overwrite => "已覆盖更新剪藏（已自动备份旧版并对齐批注）",
                    RecaptureChoice::CreateNew => "已另存为一条新剪藏，原剪藏与批注保持不变",
                };
                self.show_notice(msg.to_string());
                if choice == RecaptureChoice::Overwrite {
                    // 重抓覆盖可能替换封面文件/正文：清掉该条目全部尺寸缩略图索引与内存路径。
                    self.evict_item_thumbnails(&item_id, cx);
                }
                self.refresh_stats();
                self.request_query(false);
                self.refresh_clip_images_if_active(cx);
                if choice == RecaptureChoice::Overwrite {
                    // 覆盖已提交到磁盘：先定向释放本窗口头像缓存并重拉正文，
                    // 再广播给全部存活独立窗，让当前窗口与 popout 都立即显示新头像。
                    self.refresh_recaptured_reader(&item_id, window, cx);
                    self.broadcast_reader_event(
                        crate::ui::reader_popout::ReaderSyncEvent::Recaptured(item_id),
                        None,
                        cx,
                    );
                }
            }
            Err(err) => self.show_notice(format!("重新抓取未能应用：{err}")),
        }
        cx.notify();
    }

    pub(crate) fn dismiss_recapture_prompt(&mut self, cx: &mut Context<Self>) {
        if self.modal.recapture_busy {
            return;
        }
        if self.modal.recapture_queue.pop_front().is_some() {
            self.show_notice(recapture_cancel_notice().to_string());
        }
        cx.notify();
    }

    pub(crate) fn submit_recapture_choice(
        &mut self,
        choice: RecaptureChoice,
        cx: &mut Context<Self>,
    ) {
        if self.modal.recapture_busy {
            return;
        }
        let Some(front) = self.modal.recapture_queue.front().cloned() else {
            return;
        };
        self.modal.recapture_busy = true;
        self.bg.send(Job::ApplyRecapture {
            library_stamp: front.library_stamp,
            request_id: front.request_id,
            item_version: front.item_version,
            item_id: front.item_id,
            payload: front.payload,
            choice,
        });
        cx.notify();
    }

    pub fn render_recapture_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (item_title, preview) = {
            let front = self.modal.recapture_queue.front()?;
            (front.item_title.clone(), front.preview.clone())
        };
        let total_queued = self.modal.recapture_queue.len();
        let busy = self.modal.recapture_busy;
        let p = self.palette;
        let ms = SettingsStyle::for_palette(p.is_dark);
        let preview = &preview;

        let (title, primary_label) = if preview.content_changed {
            ("这篇剪藏有新变化", "覆盖当前")
        } else {
            ("可补齐缺失信息", "覆盖补齐")
        };
        let subtitle = if total_queued > 1 {
            format!("{item_title}（1 / {total_queued}）")
        } else {
            item_title
        };

        let change_summary = recapture_change_chips(preview).join(" · ");
        let (hl_summary, hl_ok) = recapture_highlight_headline(preview);
        let warn_dot: Hsla = rgb(FOLDER_COLORS[0]).into();
        let hl_dot_color = if preview.highlights.total == 0 {
            p.text_tertiary
        } else if hl_ok {
            p.success
        } else {
            warn_dot
        };

        let detached_entries: Vec<_> = preview
            .highlights
            .entries
            .iter()
            .filter(|entry| matches!(entry.status, HighlightRetention::Detached))
            .take(2)
            .collect();

        let mut hl_col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .items_end()
            .gap(px(6.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().w(px(7.)).h(px(7.)).rounded(px(999.)).bg(hl_dot_color))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ms.text_strong)
                            .child(hl_summary),
                    ),
            );

        for entry in detached_entries {
            let quote_preview: String = entry.quote.trim().chars().take(30).collect();
            let quote_text = format!("“{quote_preview}”");
            let hint = if entry.has_note {
                "对应段落已改写，覆盖时仍会保留原引文和你的笔记"
            } else {
                "对应段落已改写，覆盖时仍会保留原引文"
            };
            hl_col = hl_col.child(
                v_flex()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .gap(px(2.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(quote_text),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(hint),
                    ),
            );
        }

        let summary_list = v_flex()
            .w_full()
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(11.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child("内容变更"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_right()
                            .text_size(px(12.5))
                            .text_color(p.text)
                            .child(change_summary),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(11.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .flex_shrink_0()
                            .pt(px(1.))
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child("原有批注"),
                    )
                    .child(hl_col),
            );

        let cancel_key = "recap:cancel";
        let new_key = "recap:new";
        let overwrite_key = "recap:overwrite";
        let cancel_hover = self.hover_value(cancel_key);
        let new_hover = self.hover_value(new_key);
        let overwrite_hover = self.hover_value(overwrite_key);

        let cancel_btn = div()
            .id(cancel_key)
            .h(px(32.))
            .px(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .bg(alpha_mul(p.hover, if !busy { cancel_hover } else { 0. }))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if busy { p.text_tertiary } else { p.text_secondary })
            .child(crate::i18n::t("取消"))
            .when(!busy, |btn| {
                btn.cursor_pointer()
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(cancel_key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.dismiss_recapture_prompt(cx);
                    }))
            });

        let new_btn = button_shell(
            &ms,
            new_key,
            SettingsButtonKind::Secondary,
            if !busy { new_hover } else { 0. },
            !busy,
        )
        .child("新建剪藏")
        .when(!busy, |btn| {
            btn.cursor_pointer()
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(new_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.submit_recapture_choice(RecaptureChoice::CreateNew, cx);
                }))
        });

        let overwrite_btn = button_shell(
            &ms,
            overwrite_key,
            SettingsButtonKind::Primary,
            if !busy { overwrite_hover } else { 0. },
            !busy,
        )
        .child(if busy { "正在处理…" } else { primary_label })
        .when(!busy, |btn| {
            btn.cursor_pointer()
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target(overwrite_key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.submit_recapture_choice(RecaptureChoice::Overwrite, cx);
                }))
        });

        let card = v_flex()
            .id("recap:card")
            .w(px(440.))
            .max_w(px(460.))
            .rounded(px(RADIUS_DIALOG))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(22.))
                    .pt(px(20.))
                    .pb(px(14.))
                    .child(
                        div()
                            .w(px(36.))
                            .h(px(36.))
                            .flex_shrink_0()
                            .rounded(px(RADIUS_TROUGH))
                            .bg(p.subtle)
                            .border_1()
                            .border_color(p.divider)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_el(IconName::RefreshCw, 16., p.text)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ms.text_strong)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(ms.text2)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(subtitle),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .px(px(22.))
                    .pb(px(18.))
                    .gap(px(10.))
                    .child(summary_list)
                    .when(preview.content_changed, |col| {
                        col.child(
                            h_flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(2.))
                                .child(icon_el(IconName::Archive, 12., p.text_tertiary))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_tertiary)
                                        .child("覆盖前会自动备份旧版本，随时可找回"),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(10.))
                    .px(px(22.))
                    .py(px(13.))
                    .border_t_1()
                    .border_color(ms.divider)
                    .child(cancel_btn)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(new_btn)
                            .child(overwrite_btn),
                    ),
            );

        Some(
            modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_recapture_prompt(cx);
                    }),
                )
                .child(modal_shell::backdrop(hsla(
                    0.,
                    0.,
                    0.,
                    modal_shell::scrim_alpha(p.is_dark),
                )))
                .child(modal_shell::centered().child(card)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::recapture_cancel_notice;

    #[::core::prelude::v1::test]
    fn cancel_notice_states_original_clip_is_unchanged() {
        let text = recapture_cancel_notice();
        assert!(text.contains("取消"));
        assert!(text.contains("原剪藏保持不变"));
    }
}
