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
        let target = q.target;

        let mut section = v_flex().flex_shrink_0();
        section = section.child(
            div()
                .pb(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("导出选项")),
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
                                .child(crate::i18n::t("附带划词高亮与批注")),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child(match (target, QUIET_TWO_WAY_SYNC_ENABLED) {
                                    (ExportTarget::Obsidian, _) => {
                                        crate::i18n::t("在文首汇总四色高亮引用与批注（Obsidian callout）")
                                    }
                                    (ExportTarget::Quiet, true) => {
                                        crate::i18n::t("嵌入正文对应段落，未匹配项汇总在文首；导出后仍保持关联同步")
                                    }
                                    // 单向导出：导出后不再保持任何同步关系。
                                    (ExportTarget::Quiet, false) => {
                                        crate::i18n::t("嵌入正文对应段落，未匹配项汇总在文首")
                                    }
                                }),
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
        let open_sub = match (batch, target) {
            (true, ExportTarget::Quiet) => crate::i18n::t("批量导出时自动打开最后成功的一篇").to_string(),
            (false, ExportTarget::Quiet) => crate::i18n::t("导入完成后自动打开").to_string(),
            (true, ExportTarget::Obsidian) => crate::i18n::t("批量导出时自动打开最后成功的一篇").to_string(),
            (false, ExportTarget::Obsidian) => crate::i18n::t("写入后自动打开该笔记").to_string(),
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
                            .child(match target {
                                ExportTarget::Quiet => crate::i18n::t("导出后在 Quiet 中打开"),
                                ExportTarget::Obsidian => crate::i18n::t("导出后在 Obsidian 中打开"),
                            }),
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
    pub(super) fn render_quiet_linked_dialog(
        &mut self,
        doc: crate::api::QuietDoc,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let lost = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.lost)
            .unwrap_or(false);
        let link_existing = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.link_existing)
            .unwrap_or(false);
        let link_input = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.link_input.as_ref().map(|(input, _)| input.clone()));
        let link_loading = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.link_loading)
            .unwrap_or(false);
        let link_results = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.link_results.clone())
            .unwrap_or_default();
        let link_error = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.link_error.clone());
        let link_ambiguous = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.link_ambiguous.clone());
        let link_query_empty = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.link_query.trim().is_empty())
            .unwrap_or(true);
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
                                crate::i18n::t("Quiet 文档已失联")
                            } else {
                                crate::i18n::t("已在 Quiet 中")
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
                            .child(crate::i18n::t("Quiet 里的这篇文档已被删除或改名。你可以找回已有文档重新指定，或新建一份副本再关联。")),
                    ),
            );
        }
        if lost && link_existing {
            let search_h = self.hover_value("ql:link-search");
            let mut panel = v_flex()
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider)
                .p(px(12.))
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(crate::i18n::t("搜索并指定已有 Quiet 文档")),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(relative(1.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("输入标题或正文关键词，按回车搜索；选中后只把本条剪藏重新关联过去，不改文档内容。")),
                );
            if let Some(input) = &link_input {
                panel = panel.child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(div().flex_1().min_w(px(0.)).child(Input::new(input).small()))
                        .child(
                            quiet_button(&p, "ql:link-search", crate::i18n::t("搜索"), false, search_h)
                                .h(px(28.))
                                .px(px(11.))
                                .when(!link_loading, |d| d.cursor_pointer())
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("ql:link-search", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.search_quiet_docs(cx);
                                })),
                        ),
                );
            }
            if link_loading {
                panel = panel.child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(icon_el(IconName::LoaderCircle, 13., p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("正在搜索…")),
                        ),
                );
            } else if let Some((hit, candidates)) = link_ambiguous {
                let mut rows = v_flex().w_full().gap(px(4.));
                if let Some(err) = link_error {
                    rows = rows.child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child(err),
                    );
                }
                for (ix, cand) in candidates.iter().enumerate() {
                    let key = format!("ql:ambig:{ix}");
                    let hover = self.hover_value(&key);
                    let hit2 = hit.clone();
                    let root = cand.path.clone();
                    let tail = short_library_suffix(&candidates, cand)
                        .unwrap_or_else(|| cand.path.clone());
                    rows = rows.child(
                        h_flex()
                            .id(key.clone())
                            .w_full()
                            .px(px(8.))
                            .py(px(6.))
                            .gap(px(8.))
                            .rounded(px(RADIUS_CHIP))
                            .bg(alpha_mul(p.hover, hover))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, 13., p.accent))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(format!("{} · {tail}", cand.name)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.text_tertiary)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(cand.path.clone()),
                                    ),
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.link_quiet_doc_hit_with_root(hit2.clone(), root.clone(), cx);
                            })),
                    );
                }
                panel = panel.child(rows);
            } else if let Some(err) = link_error {
                panel = panel.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(p.danger)
                        .child(err),
                );
            } else if !link_results.is_empty() {
                let mut rows = v_flex().w_full().gap(px(2.));
                for hit in link_results {
                    let key = format!("ql:link:{}", hit.path);
                    let hover = self.hover_value(&key);
                    let hit2 = hit.clone();
                    rows = rows.child(
                        h_flex()
                            .id(key.clone())
                            .w_full()
                            .px(px(8.))
                            .py(px(6.))
                            .gap(px(8.))
                            .rounded(px(RADIUS_CHIP))
                            .bg(alpha_mul(p.hover, hover))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::FileText, 13., p.text_secondary))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(if hit.title.is_empty() {
                                                hit.path.clone()
                                            } else {
                                                hit.title.clone()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.text_tertiary)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(hit.path.clone()),
                                    ),
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.link_quiet_doc_hit(hit2.clone(), cx);
                            })),
                    );
                }
                panel = panel.child(rows);
            } else if !link_query_empty {
                panel = panel.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("没有找到匹配的文档")),
                );
            }
            body = body.child(panel);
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
                                crate::i18n::tf("上次同步 {}", &[("0", format!("{}", crate::ui::quiet_versions_modal::fmt_stamp(doc.last_synced_at)))])
                            } else {
                                crate::i18n::t("尚未存档版本").to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.5))
                    .text_color(p.text_tertiary)
                    .child(if has_cli {
                        crate::i18n::t("Quiet 是正文编辑场：在 Quiet 里改正文或批注后，回到 Fullfold 会提示「Quiet 中有新改动」，由你把最新内容更新到本文。")
                    } else {
                        cli_missing_help()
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
                            .child(crate::i18n::tf("{pending} 条批注待推送，点「立即同步」会重试", &[("pending", format!("{}", pending))])),
                    ),
            );
        }
        if !(lost && link_existing) {
            body = body.child(card);
        }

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
                quiet_button(&p, "ql:unlink", crate::i18n::t("解除关联"), false, unlink_hover)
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
                        quiet_button(&p, "ql:cancel", crate::i18n::t("关闭"), false, cancel_hover)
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
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                quiet_button(&p, "ql:relink-copy", crate::i18n::t("新建副本并重新关联"), false, relink_hover)
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("ql:relink-copy", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.begin_quiet_relink(cx);
                                    })),
                            )
                            .child({
                                let h = self.hover_value("ql:relink");
                                quiet_button(&p, "ql:relink", crate::i18n::t("重新指定已有文档"), true, h)
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("ql:relink", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.begin_quiet_link_existing(window, cx);
                                    }))
                            })
                    } else {
                        h_flex().gap(px(8.)).items_center().child({
                            let sync_hover = self.hover_value("ql:sync");
                            let sync_id = self
                                .quiet_integration
                                .quiet_dialog
                                .as_ref()
                                .and_then(|q| q.ids.first().cloned());
                            let sync = quiet_button(&p, "ql:sync", crate::i18n::t("立即同步"), false, sync_hover)
                                .when(sync_id.is_none() || !has_cli, |d| {
                                    d.bg(p.hover).border_color(p.hover).text_color(p.text_tertiary)
                                })
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("ql:sync", if *h { 1. } else { 0. });
                                    cx.notify();
                                }));
                            if let (Some(id), true) = (sync_id, has_cli) {
                                sync.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let sync_gen = this.quiet_integration.begin_sync(true);
                                    this.bg.send(Job::QuietSyncDoc {
                                        id: id.clone(),
                                        manual: true,
                                        sync_gen,
                                    });
                                    this.show_notice(crate::i18n::t("正在与 Quiet 同步…").to_string());
                                    cx.notify();
                                }))
                            } else {
                                sync
                            }
                        }).child({
                            let open = quiet_button(&p, "ql:open", crate::i18n::t("在 Quiet 打开"), true, open_hover)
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
                        })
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
