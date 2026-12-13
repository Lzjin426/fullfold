//! Quiet export options.

use super::*;

impl AppView {
    pub(super) fn render_quiet_options_card(
        &mut self,
        show_highlights: bool,
        batch: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let q = self.quiet_integration.quiet_dialog.as_ref()?;
        let p = self.palette;
        let exporting = q.exporting;
        let include_hl = q.include_highlights;
        let open_after = q.open_after;

        let mut section = v_flex().flex_shrink_0();
        section = section.child(
            div()
                .pb(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child("导出选项"),
        );

        if show_highlights {
            let hl_h = self.hover_value("qd:opt-hl");
            let row = h_flex()
                .id("qd:opt-hl")
                .relative()
                .h(px(34.))
                .justify_between()
                .items_center()
                .gap(px(12.))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, hl_h))
                .when(!exporting, |d| d.cursor_pointer())
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .items_baseline()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child("附带划词高亮与批注"),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child("在文首汇总，正文保持原样"),
                        ),
                )
                .child(toggle_switch(&p, include_hl))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:opt-hl", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                        if qd.exporting {
                            return;
                        }
                        qd.include_highlights = !qd.include_highlights;
                    }
                    cx.notify();
                }));
            #[cfg(feature = "devtools")]
            let row = row.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_opt_hl.clone(),
            ));
            section = section.child(row).child(sep(&p));
        }

        let open_h = self.hover_value("qd:opt-open");
        let open_sub = if batch {
            "批量导出时自动打开最后成功的一篇"
        } else {
            "导入完成后自动打开"
        };
        let row = h_flex()
            .id("qd:opt-open")
            .relative()
            .h(px(34.))
            .justify_between()
            .items_center()
            .gap(px(12.))
            .rounded(px(RADIUS_CONTROL))
            .bg(alpha_mul(p.hover, open_h))
            .when(!exporting, |d| d.cursor_pointer())
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("导出后在 Quiet 中打开"),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(open_sub),
                    ),
            )
            .child(toggle_switch(&p, open_after))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qd:opt-open", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                    if qd.exporting {
                        return;
                    }
                    qd.open_after = !qd.open_after;
                }
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        let row = row.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.quiet_opt_open.clone(),
        ));
        section = section.child(row);

        Some(section)
    }

    /// 已关联状态卡：只做「在 Quiet 打开 / 解除关联」；失联时把主操作换成「重新关联」。
    pub(super) fn render_quiet_linked_dialog(&mut self, doc: crate::api::QuietDoc, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let lost = self
            .quiet_integration.quiet_dialog
            .as_ref()
            .map(|q| q.lost)
            .unwrap_or(false);
        let has_cli = self
            .quiet_integration.quiet_dialog
            .as_ref()
            .and_then(|q| q.cli_bin.as_ref())
            .is_some();
        let pending = doc.pending.len();
        let amber = hsla(38. / 360., 0.85, 0.50, 1.);

        // ---- 顶栏 ----
        let close_hover = self.hover_value("ql:close");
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
                            .child(if lost {
                                "Quiet 文档已失联"
                            } else {
                                "已在 Quiet 中"
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(doc.path.clone()),
                    ),
            )
            .child(
                div()
                    .id("ql:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 14., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("ql:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_export_dialog();
                        cx.notify();
                    })),
            );

        // ---- 状态卡 ----
        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(24.))
            .py(px(16.))
            .gap(px(10.));
        if lost {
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
                            .child("Quiet 里的这篇文档已被删除或改名。你可以重新关联一篇新文档，或解除关联。"),
                    ),
            );
        }
        let mut card = v_flex()
            .w_full()
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(icon_el(IconName::FolderOpen, 14., p.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(doc.library.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(if doc.last_synced_at > 0 {
                                format!(
                                    "上次同步 {}",
                                    crate::ui::quiet_versions_modal::fmt_stamp(doc.last_synced_at)
                                )
                            } else {
                                "尚未存档版本".to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.5))
                    .text_color(p.text_tertiary)
                    .child(if has_cli {
                        "Quiet 是正文编辑场：在这里修改正文或批注后，Fullfold 启动时会把新版本存档到本条剪藏。"
                    } else {
                        CLI_MISSING_HELP
                    }),
            );
        if pending > 0 {
            card = card.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(IconName::CircleAlert, 12., amber))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(amber)
                            .child(format!("{pending} 条批注待推送，下次启动会重试")),
                    ),
            );
        }
        body = body.child(card);

        // ---- 底栏 ----
        let unlink_hover = self.hover_value("ql:unlink");
        let open_hover = self.hover_value("ql:open");
        let cancel_hover = self.hover_value("ql:cancel");
        let relink_hover = self.hover_value("ql:relink");
        let footer = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .py(px(12.))
            .border_t_1()
            .border_color(p.divider)
            .justify_between()
            .items_center()
            .gap(px(10.))
            .child(
                quiet_button(&p, "ql:unlink", "解除关联", false, unlink_hover)
                    .text_color(p.danger)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("ql:unlink", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.unlink_quiet_doc(cx);
                    })),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        quiet_button(&p, "ql:cancel", "关闭", false, cancel_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:cancel", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_quiet_export_dialog();
                                cx.notify();
                            })),
                    )
                    .child(if lost {
                        quiet_button(&p, "ql:relink", "重新关联", true, relink_hover)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:relink", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.begin_quiet_relink(cx);
                            }))
                    } else {
                        let open = quiet_button(&p, "ql:open", "在 Quiet 打开", true, open_hover)
                            .when(!has_cli, |d| {
                                d.bg(p.hover).border_color(p.hover).text_color(p.text_tertiary)
                            })
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:open", if *h { 1. } else { 0. });
                                cx.notify();
                            }));
                        if has_cli {
                            open.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_linked_quiet_doc(cx);
                                this.close_quiet_export_dialog();
                                cx.notify();
                            }))
                        } else {
                            open
                        }
                    }),
            );

        // ---- 壳层 ----
        let shell_w = 560.0_f32.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 48.0).clamp(300.0, 380.0);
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
                    .child(
                        v_flex()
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
                            .capture_key_down(cx.listener(
                                |this, ev: &KeyDownEvent, _, cx| {
                                    if ev.keystroke.key == "escape" {
                                        this.close_quiet_export_dialog();
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                },
                            ))
                            .child(header)
                            .child(body)
                            .child(footer),
                    ),
            )
    }
}
