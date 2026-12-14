//! Quiet export dialog.

use super::*;

impl AppView {
    pub fn render_quiet_export_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        // 已关联：状态卡（在 Quiet 打开 / 解除关联 / 失联时重新关联）。
        // 双向同步关闭时状态卡整体隐藏，直接走下面的普通单向导出表单。
        let linked_doc = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.linked.clone());
        if quiet_linked_status_visible(QUIET_TWO_WAY_SYNC_ENABLED, linked_doc.is_some()) {
            if let Some(doc) = linked_doc {
                return Some(self.render_quiet_linked_dialog(doc, cx));
            }
        }
        let q = self.quiet_integration.quiet_dialog.as_ref()?;
        let p = self.palette;

        let ids = q.ids.clone();
        let single = ids.len() == 1;
        let batch = !single;
        let title_input = q.title_input.clone();
        let loading = q.loading_libs || q.loading_folders;
        let exporting = q.exporting;
        let creating = q.creating_folder;
        let has_cli = q.cli_bin.is_some();
        let error = q.error.clone();
        let selected_lib = q.selected_lib.clone();
        let selected_folder = q.selected_folder.clone();
        let new_folder_open = q.new_folder_input.is_some();
        let locked = exporting;

        let kinds = self.quiet_selection_kinds();
        let linked_count = self.quiet_selection_linked_count();
        let export_done = q.export_done;
        let export_total = q.export_total;
        let export_current = q.export_current.clone();
        let show_highlights = show_highlight_option(&kinds);
        let first_item = ids
            .first()
            .and_then(|id| self.collection.items.iter().find(|item| &item.id == id))
            .cloned();

        // ---- 导出内容：一行卡片，标题 + 来源/时长全部弱化 ----
        let content_meta = if single {
            first_item
                .as_ref()
                .map(|item| source_label(item.source_url.as_deref(), item.kind, item.reading_min))
                .unwrap_or_default()
        } else {
            let mut meta = batch_summary(&kinds)
                .trim_start_matches("已选 ")
                .to_string();
            if linked_count > 0 {
                meta.push_str(&format!(" · 其中 {linked_count} 篇已关联将跳过"));
            }
            meta
        };
        let mut content_row = h_flex()
            .h(px(42.))
            .px(px(12.))
            .gap(px(12.))
            .items_center()
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider);
        if single {
            // 导出进行中锁定标题框：只读展示已提交的标题，避免中途改动造成误解。
            if exporting {
                let title_now = title_input.read(cx).value().to_string();
                content_row = content_row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(title_now),
                );
            } else {
                content_row = content_row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(&title_input).appearance(false)),
                );
            }
        } else {
            content_row = content_row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(format!("批量导出 {} 条", ids.len())),
            );
        }
        content_row = content_row.child(
            div()
                .flex_shrink_0()
                .text_size(px(11.5))
                .text_color(p.text_tertiary)
                .child(content_meta),
        );
        let content_section = v_flex()
            .flex_shrink_0()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child("导出内容"),
            )
            .child(content_row);

        // ---- 正文 ----
        let mut body = v_flex()
            .id("qd:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(24.))
            .pt(px(14.))
            .pb(px(18.))
            .gap(px(14.));

        if let Some(err) = error.filter(|_| has_cli) {
            body = body.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.32))
                    .child(icon_el(IconName::CircleAlert, 14., p.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child(err),
                    ),
            );
        }

        body = body.child(content_section);
        if let Some(target) = self.render_quiet_target_card(cx) {
            body = body.child(target);
        }
        if let Some(options) = self.render_quiet_options_card(show_highlights, batch, cx) {
            body = body.child(options);
        }

        // ---- 固定底栏 ----
        let can_export = has_cli
            && !selected_lib.is_empty()
            && !selected_folder.is_empty()
            && !loading
            && !locked
            && !creating
            && !new_folder_open;
        let submit_hover = self.hover_value("qd:submit");
        let cancel_hover = self.hover_value("qd:cancel");
        let xml_hover = self.hover_value("qd:xml");
        let close_hover = self.hover_value("qd:close");

        let mut footer_left = h_flex().items_center();
        if exporting && export_total > 0 {
            footer_left = footer_left.child(
                div()
                    .max_w(px(300.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(format!(
                        "第 {export_done} / {export_total} 篇 · {export_current}"
                    )),
            );
        }
        if show_xml_fallback(ids.len(), &kinds) {
            let fid = ids[0].clone();
            let xml_link = div()
                .id("qd:xml")
                .relative()
                .h(px(30.))
                .px(px(2.))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, xml_hover))
                .flex()
                .items_center()
                .text_size(px(11.5))
                .text_color(if locked {
                    p.text_tertiary
                } else if xml_hover > 0.01 {
                    p.text_secondary
                } else {
                    p.text_tertiary
                })
                .when(!locked, |d| d.cursor_pointer())
                .child("另存为 Quiet 导入文件…")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:xml", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.quiet_integration.quiet_dialog.as_ref().is_some_and(|q| q.exporting) {
                        return;
                    }
                    this.close_quiet_export_dialog();
                    this.export_quiet_xml_file(fid.clone(), cx);
                }));
            #[cfg(feature = "devtools")]
            let xml_link = xml_link.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_xml.clone(),
            ));
            footer_left = footer_left.child(xml_link);
        }

        let footer = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .py(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .justify_between()
            .items_center()
            .gap(px(10.))
            .child(footer_left)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child({
                        let cancel = text_button(
                            &p,
                            "qd:cancel",
                            TextButtonKind::Secondary,
                            if locked { 0. } else { cancel_hover },
                        )
                        .relative()
                        .when(locked, |d| d.text_color(p.text_tertiary))
                        .when(!locked, |d| d.cursor_pointer())
                        .child("取消")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:cancel", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this
                                .quiet_integration.quiet_dialog
                                .as_ref()
                                .is_some_and(|q| q.exporting)
                            {
                                return;
                            }
                            this.close_quiet_export_dialog();
                            cx.notify();
                        }));
                        #[cfg(feature = "devtools")]
                        let cancel = cancel.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_cancel.clone(),
                        ));
                        cancel
                    })
                    .child({
                        let submit = text_button(
                            &p,
                            "qd:submit",
                            TextButtonKind::Primary,
                            if can_export { submit_hover } else { 0. },
                        )
                        .relative()
                        .px(px(16.))
                        .when(can_export, |d| d.cursor_pointer())
                        .when(!can_export, |d| {
                            d.bg(p.hover)
                                .border_color(p.hover)
                                .text_color(p.text_tertiary)
                        })
                        .when(exporting, |d| {
                            d.child(icon_el(IconName::LoaderCircle, 12., p.text_tertiary))
                        })
                        .child(if exporting {
                            if export_total > 0 {
                                format!("正在导入 {export_done} / {export_total}…")
                            } else {
                                "正在导入 Quiet…".to_string()
                            }
                        } else {
                            "导出到 Quiet".to_string()
                        })
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:submit", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.submit_quiet_export(window, cx);
                        }));
                        #[cfg(feature = "devtools")]
                        let submit = submit.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_submit.clone(),
                        ));
                        submit
                    }),
            );

        // ---- 壳层：圆角 20 + 固定顶栏 + 滚动正文 + 固定底栏 ----
        let shell_w = DIALOG_W.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 48.0).clamp(DIALOG_MIN_H, DIALOG_H);

        let header = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("导出到 Quiet"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("以富文本文档导入到本地 Quiet 知识库"),
                    ),
            )
            .child({
                let close = div()
                    .id("qd:close")
                    .relative()
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::X,
                        14.,
                        if locked {
                            p.text_tertiary
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_export_dialog();
                        cx.notify();
                    }));
                #[cfg(feature = "devtools")]
                let close = close.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_close.clone(),
                ));
                close
            });

        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .h(px(shell_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            // 捕获阶段：输入框会吞掉 Esc/Enter，这里先于输入框拿到按键。
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                let cmd = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
                if this.handle_quiet_dialog_key(key, cmd, window, cx) {
                    cx.stop_propagation();
                }
            }));
        #[cfg(feature = "devtools")]
        {
            shell = shell.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_dialog.clone(),
            ));
        }
        shell = shell.child(header).child(body).child(footer);

        Some(
            crate::ui::shared::modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_quiet_export_dialog();
                        cx.notify();
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0.04, 0.48)))
                .child(
                    crate::ui::shared::modal_shell::centered()
                        .child(shell),
                ),
        )
    }
}
