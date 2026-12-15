//! Unified Quiet / Obsidian export dialog shell.

use super::*;

/// 目标切换按钮（极轻无槽文字轻选）。
pub(crate) fn target_switch_button(
    p: &Palette,
    key: &str,
    target: ExportTarget,
    active: bool,
    hover: f32,
) -> Stateful<Div> {
    let obsidian_color: gpui_kit::Hsla = gpui_kit::rgb(0x8b5cf6).into();
    let color = match target {
        ExportTarget::Quiet => {
            if active {
                p.accent
            } else {
                p.text_secondary
            }
        }
        ExportTarget::Obsidian => {
            if active {
                obsidian_color
            } else if hover > 0.01 {
                p.text_secondary
            } else {
                p.text_tertiary
            }
        }
    };
    let icon: AnyElement = match target {
        ExportTarget::Quiet => quiet_icon_el(14., color).into_any_element(),
        ExportTarget::Obsidian => obsidian_icon(13., color).into_any_element(),
    };
    let bg = if active {
        p.accent_soft
    } else {
        alpha_mul(p.hover, hover)
    };
    h_flex()
        .id(key.to_string())
        .h(px(28.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(px(RADIUS_CONTROL))
        .bg(bg)
        .items_center()
        .cursor_pointer()
        .child(icon)
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { p.text } else { p.text_secondary })
                .child(target.label()),
        )
}

impl AppView {
    pub fn render_quiet_export_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        // 已关联：状态卡（仅 Quiet 目标；双向同步关闭时直接走普通单向导出表单）。
        let linked_doc = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .filter(|q| q.target == ExportTarget::Quiet)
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
        let target = q.target;
        let title_input = q.title_input.clone();
        let loading_quiet = q.loading_libs || q.loading_folders;
        let loading_ob = q.obsidian.loading_vaults || q.obsidian.loading_folders;
        let exporting = q.exporting;
        let creating = q.creating_folder || q.obsidian.creating_folder;
        let has_cli = q.cli_bin.is_some();
        let error = q.error.clone();
        let selected_lib = q.selected_lib.clone();
        let selected_folder = q.selected_folder.clone();
        let new_folder_open =
            q.new_folder_input.is_some() || q.obsidian.new_folder_input.is_some();
        let ob_vault = q.obsidian.selected_vault_root.clone();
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

        let content_meta = if single {
            first_item
                .as_ref()
                .map(|item| source_label(item.source_url.as_deref(), item.kind, item.reading_min))
                .unwrap_or_default()
        } else {
            let mut meta = batch_summary(&kinds)
                .trim_start_matches(crate::i18n::t("已选 "))
                .to_string();
            if linked_count > 0 {
                meta.push_str(&crate::i18n::tf(" · 其中 {linked_count} 篇已关联将跳过", &[("linked_count", format!("{}", linked_count))]));
            }
            meta
        };

        // ---- 顶部：极轻无槽目标切换 + 关闭 ----
        let close_hover = self.hover_value("qd:close");
        let header = h_flex()
            .flex_shrink_0()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(10.))
            .gap(px(8.))
            .items_center()
            .justify_between()
            .child({
                let q_hover = self.hover_value("qd:target:quiet");
                let o_hover = self.hover_value("qd:target:obsidian");
                let mut switch = h_flex().gap(px(2.)).items_center();
                for (key, kind) in [
                    ("qd:target:quiet", ExportTarget::Quiet),
                    ("qd:target:obsidian", ExportTarget::Obsidian),
                ] {
                    let active = target == kind;
                    let hover = if kind == ExportTarget::Quiet {
                        q_hover
                    } else {
                        o_hover
                    };
                    let btn = target_switch_button(&p, key, kind, active, hover)
                        .when(!locked && !active, |d| {
                            d.on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.switch_export_target(kind, cx);
                            }))
                        });
                    switch = switch.child(btn);
                }
                switch
            })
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
                    .when(!locked, |d| d.cursor_pointer())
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

        // ---- 正文 ----
        let mut body = v_flex()
            .id("qd:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(18.))
            .pt(px(2.))
            .pb(px(14.))
            .gap(px(12.));

        let show_error = if target == ExportTarget::Obsidian || has_cli {
            error
        } else {
            None
        };
        if let Some(err) = show_error {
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

        // 文档标题 / 批量摘要。
        let mut content = v_flex().flex_shrink_0().gap(px(6.));
        content = content.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child(if single { crate::i18n::t("文档标题") } else { crate::i18n::t("导出内容") }),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(content_meta),
                ),
        );
        let mut content_row = h_flex()
            .h(px(38.))
            .px(px(11.))
            .gap(px(10.))
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider);
        if single {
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
                    .child(crate::i18n::tf("批量导出 {} 条", &[("0", format!("{}", ids.len()))])),
            );
        }
        content = content.child(content_row);
        body = body.child(content);

        match target {
            ExportTarget::Quiet => {
                if let Some(card) = self.render_quiet_target_card(cx) {
                    body = body.child(card);
                }
            }
            ExportTarget::Obsidian => {
                if let Some(card) = self.render_obsidian_target_card(cx) {
                    body = body.child(card);
                }
            }
        }
        if let Some(options) = self.render_quiet_options_card(show_highlights, batch, cx) {
            body = body.child(options);
        }

        // ---- 底栏：极简方式提示 + 取消 / 导出 ----
        let can_export = match target {
            ExportTarget::Quiet => {
                has_cli
                    && !selected_lib.is_empty()
                    && !selected_folder.is_empty()
                    && !loading_quiet
                    && !locked
                    && !creating
                    && !new_folder_open
            }
            ExportTarget::Obsidian => {
                !ob_vault.is_empty()
                    && !loading_ob
                    && !locked
                    && !creating
                    && !new_folder_open
            }
        };
        let submit_hover = self.hover_value("qd:submit");
        let cancel_hover = self.hover_value("qd:cancel");
        let hint = match target {
            ExportTarget::Obsidian => crate::i18n::t("优先通过 Obsidian 官方 CLI 写入，未开启时自动直写仓库"),
            ExportTarget::Quiet => crate::i18n::t("以富文本文档导入到本地 Quiet 知识库"),
        };
        // Quiet 多一行「另存为 XML」兜底；给左右页签同一最小高度，切页签时弹窗不跳动。
        let mut footer_left = v_flex()
            .min_w(px(0.))
            .min_h(px(40.))
            .flex_1()
            .justify_center()
            .gap(px(2.))
            .child(
            div()
                .max_w(px(330.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(10.8))
                .text_color(p.text_tertiary)
                .child(if exporting && export_total > 0 {
                    crate::i18n::tf("第 {export_done} / {export_total} 篇 · {export_current}", &[("export_done", format!("{}", export_done)), ("export_total", format!("{}", export_total)), ("export_current", format!("{}", export_current))])
                } else {
                    hint.to_string()
                }),
        );
        if target == ExportTarget::Quiet && show_xml_fallback(ids.len(), &kinds) {
            let fid = ids[0].clone();
            let xml_hover = self.hover_value("qd:xml");
            let xml_link = div()
                .id("qd:xml")
                .relative()
                .h(px(20.))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, xml_hover))
                .flex()
                .items_center()
                .text_size(px(10.8))
                .text_color(if locked {
                    p.text_tertiary
                } else if xml_hover > 0.01 {
                    p.text_secondary
                } else {
                    p.text_tertiary
                })
                .when(!locked, |d| d.cursor_pointer())
                .child(crate::i18n::t("另存为 Quiet 导入文件…"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:xml", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this
                        .quiet_integration
                        .quiet_dialog
                        .as_ref()
                        .is_some_and(|q| q.exporting)
                    {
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
            .px(px(18.))
            .py(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .justify_between()
            .items_center()
            .gap(px(10.))
            .child(footer_left)
            .child(
                h_flex()
                    .flex_shrink_0()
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
                        .child(crate::i18n::t("取消"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:cancel", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this
                                .quiet_integration
                                .quiet_dialog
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
                        .when(can_export || exporting, |d| d.cursor_pointer())
                        .when(!can_export && !exporting, |d| {
                            d.bg(p.hover)
                                .border_color(p.hover)
                                .text_color(p.text_tertiary)
                        })
                        .when(exporting, |d| {
                            d.child(icon_el(IconName::LoaderCircle, 12., p.text_tertiary))
                        })
                        .child(if exporting {
                            if export_total > 0 {
                                crate::i18n::tf("正在导出 {export_done} / {export_total}…", &[("export_done", format!("{}", export_done)), ("export_total", format!("{}", export_total))])
                            } else {
                                crate::i18n::t("正在导出…").to_string()
                            }
                        } else {
                            crate::i18n::t("导出").to_string()
                        })
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:submit", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.submit_active_export(window, cx);
                        }));
                        #[cfg(feature = "devtools")]
                        let submit = submit.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_submit.clone(),
                        ));
                        submit
                    }),
            );

        // ---- 壳层 ----
        let shell_w = 460.0_f32.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 56.0).clamp(340.0, 680.0);

        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .max_h(px(shell_h))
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
                .child(crate::ui::shared::modal_shell::centered().child(shell)),
        )
    }
}
