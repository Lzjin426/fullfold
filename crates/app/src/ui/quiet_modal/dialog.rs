//! Unified Quiet / Obsidian export dialog shell.

use super::fields::*;
use super::obsidian::attachment_hint;
use super::theme::ExportStyle;
use super::*;
use crate::palette::{mix, transparent};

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
        let (ids, single, target, title_input, title_focused, loading_quiet, loading_ob) = {
            let q = self.quiet_integration.quiet_dialog.as_ref()?;
            let ids = q.ids.clone();
            let single = ids.len() == 1;
            (
                ids.clone(),
                single,
                q.target,
                q.title_input.clone(),
                q.title_focused,
                q.loading_libs || q.loading_folders,
                q.obsidian.loading_vaults || q.obsidian.loading_folders,
            )
        };
        let (exporting, creating, has_cli, error, selected_lib, selected_folder, new_folder_open) = {
            let q = self.quiet_integration.quiet_dialog.as_ref()?;
            (
                q.exporting,
                q.creating_folder || q.obsidian.creating_folder,
                q.cli_bin.is_some(),
                q.error.clone(),
                q.selected_lib.clone(),
                q.selected_folder.clone(),
                q.new_folder_input.is_some() || q.obsidian.new_folder_input.is_some(),
            )
        };
        let (ob_vault, ob_hint, has_folder_dir, export_done, export_total, export_current) = {
            let q = self.quiet_integration.quiet_dialog.as_ref()?;
            let vault = q.obsidian.selected_vault().cloned();
            (
                q.obsidian.selected_vault_root.clone(),
                attachment_hint(vault.as_ref(), &q.obsidian.selected_folder),
                q.folder_dir.is_some(),
                q.export_done,
                q.export_total,
                q.export_current.clone(),
            )
        };
        let s = ExportStyle::for_palette(self.palette.is_dark);
        let p = self.palette;
        let locked = exporting;

        let kinds = self.quiet_selection_kinds();
        let export_done_total = export_total;
        let export_done_now = export_done;
        let show_highlights = show_highlight_option(&kinds);
        let highlight_count: usize = ids
            .iter()
            .map(|id| {
                self.collection
                    .items
                    .iter()
                    .find(|item| &item.id == id)
                    .map(|item| item.highlight_count)
                    .unwrap_or(0)
            })
            .sum();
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
            String::new()
        };

        // ---- 顶栏：标题 + v9 三图标目标切换轨（轻叠 → 悬停展开 → 选后收回并保留名称） ----
        let close_hover = self.hover_value("qd:close");
        let now = web_time::Instant::now();
        let (ribbon_open, ribbon_w, ribbon_xs) = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| {
                (
                    q.target_ribbon_open,
                    q.target_ribbon_w.value(now),
                    [
                        q.target_ribbon_x[0].value(now),
                        q.target_ribbon_x[1].value(now),
                        q.target_ribbon_x[2].value(now),
                    ],
                )
            })
            .unwrap_or_else(|| {
                let (w, xs) = export_ribbon_layout(target.index(), false);
                (false, w, xs)
            });
        let expanded = !locked && ribbon_open;
        let items = [
            ("qd:target:quiet", ExportTarget::Quiet, "Quiet"),
            ("qd:target:obsidian", ExportTarget::Obsidian, "Obsidian"),
            ("qd:target:folder", ExportTarget::Folder, crate::i18n::t("自选文件夹")),
        ];
        let selected_ix = target.index();
        let mut order = [0usize; 3];
        let mut pos = 0;
        for i in 0..3 {
            if i != selected_ix {
                order[pos] = i;
                pos += 1;
            }
        }
        order[2] = selected_ix;
        let mut ribbon = div()
            .id("qd:ribbon")
            .relative()
            .flex_shrink_0()
            .w(px(ribbon_w))
            .h(px(36.))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                let now = web_time::Instant::now();
                let leave_seq = {
                    let Some(q) = &mut this.quiet_integration.quiet_dialog else {
                        return;
                    };
                    let (need_retarget, seq) = export_ribbon_on_hover(
                        &mut q.target_ribbon_open,
                        &mut q.target_ribbon_locked,
                        &mut q.target_ribbon_leave_seq,
                        q.exporting,
                        *h,
                    );
                    if need_retarget {
                        q.retarget_export_ribbon(rm, now);
                    }
                    seq
                };
                if let Some(seq) = leave_seq {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(
                                crate::motion::EXPORT_RIBBON_FOLD_DELAY_MS,
                            ))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                if export_ribbon_on_leave_timer(
                                    &mut q.target_ribbon_open,
                                    q.target_ribbon_leave_seq,
                                    seq,
                                ) {
                                    q.retarget_export_ribbon(rm, web_time::Instant::now());
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .detach();
                }
                cx.notify();
            }));
        let mut hovered_tip: Option<(f32, &str)> = None;
        for i in order {
            let (key, kind, label) = items[i];
            let selected = i == selected_ix;
            let hover = self.hover_value(key);
            let x = ribbon_xs[i];
            if let Some(tip) = export_ribbon_tooltip(expanded, locked, x, hover, label) {
                hovered_tip = Some(tip);
            }
            let brand = match kind {
                ExportTarget::Quiet => s.quiet,
                ExportTarget::Obsidian => s.obsidian,
                ExportTarget::Folder => s.folder,
            };
            let icon_color = if selected || expanded {
                brand
            } else {
                mix(alpha_mul(brand, 0.72), brand, hover)
            };
            let bg = if !selected && hover > 0.01 && !locked {
                mix(s.modal_bg, s.surface, hover * 0.5)
            } else {
                s.modal_bg
            };
            let border = if selected { brand } else { s.border_soft };
            let mut tile = div()
                .id(key)
                .absolute()
                .left(px(x))
                .top(px(if hover > 0.01 && expanded { 0. } else { 1. }))
                .w(px(34.))
                .h(px(34.))
                .rounded(px(9.))
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |d| d.shadow(pill_shadow(p.is_dark)))
                .when(!locked, |d| {
                    let key_s = key.to_string();
                    d.cursor_pointer()
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key_s, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                            this.switch_export_target(kind, window, cx);
                            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                export_ribbon_on_select(
                                    &mut q.target_ribbon_open,
                                    &mut q.target_ribbon_locked,
                                    &mut q.target_ribbon_leave_seq,
                                );
                                q.retarget_export_ribbon(rm, web_time::Instant::now());
                            }
                            cx.notify();
                        }))
                })
                .child(brand_icon(kind, icon_color));
            if !selected && !expanded {
                tile = tile.opacity(0.84 + 0.16 * hover);
            }
            ribbon = ribbon.child(tile);
        }
        if let Some((tip_cx, tip_label)) = hovered_tip {
            let tip_w = (tip_label.chars().count() as f32 * 10.0 + 16.0).max(46.0);
            ribbon = ribbon.child(
                div()
                    .absolute()
                    .left(px((tip_cx - tip_w * 0.5).max(-4.0)))
                    .top(px(-24.))
                    .h(px(20.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .bg(p.text)
                    .text_color(p.canvas)
                    .text_size(px(10.5))
                    .whitespace_nowrap()
                    .flex()
                    .items_center()
                    .justify_center()
                    .shadow(popup_shadow(p.is_dark))
                    .child(tip_label.to_string()),
            );
        }
        let target_track = h_flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(10.))
            .child(ribbon)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(target.label()),
            );
        let header = h_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(18.))
            .pt(px(15.))
            .pb(px(13.))
            .gap(px(12.))
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(s.divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(12.))
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text)
                            .child(crate::i18n::t("导出到")),
                    )
                    .child(target_track),
            )
            .child({
                let close = div()
                    .id("qd:close")
                    .relative()
                    .w(px(28.))
                    .h(px(28.))
                    .rounded(px(7.))
                    .bg(alpha_mul(s.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!locked, |d| d.cursor_pointer())
                    .child(icon_el(
                        IconName::X,
                        15.,
                        mix(s.text3, s.text, close_hover),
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
            .px(px(12.))
            .pt(px(12.))
            .pb(px(8.));

        let show_error = if target == ExportTarget::Quiet && has_cli {
            error
        } else {
            None
        };
        if let Some(err) = show_error {
            body = body.child(
                h_flex()
                    .w_full()
                    .mb(px(12.))
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(9.))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.28))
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

        // ---- 共用白色分组：标题 / 批量摘要与目标、目录同一分组、细线分隔 ----
        let title_row = if single {
            let mut row = h_flex()
                .w_full()
                .flex_shrink_0()
                .min_h(px(FORM_ROW_H))
                .items_center()
                .gap(px(FORM_KEY_GAP))
                .child(form_label(&s, crate::i18n::t("文档标题"), TITLE_KEY_W));
            if exporting {
                let title_now = title_input.read(cx).value().to_string();
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.))
                        .text_color(s.text)
                        .child(title_now),
                );
            } else {
                row = row.child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .pb(px(2.))
                                .border_b_1()
                                .border_color(if title_focused {
                                    p.accent
                                } else {
                                    transparent()
                                })
                                .text_size(px(13.))
                                .text_color(s.text)
                                .child(
                                    Input::new(&title_input)
                                        .appearance(false)
                                        .px(px(0.))
                                        .text_size(px(13.)),
                                ),
                        )
                        .when(!content_meta.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(px(120.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(11.5))
                                    .text_color(s.text3)
                                    .child(content_meta.clone()),
                            )
                        }),
                );
            }
            let pencil_color = if title_focused { p.accent } else { s.text3 };
            let hover_bg = s.hover;
            row = row.child(
                div()
                    .id("qd:title-edit")
                    .flex_shrink_0()
                    .w(px(15.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .when(!exporting, |d| {
                        d.cursor_pointer()
                            .hover(move |st| st.bg(hover_bg))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                if let Some(q) = &this.quiet_integration.quiet_dialog {
                                    if q.exporting {
                                        return;
                                    }
                                    let fh = q.title_input.read(cx).focus_handle(cx);
                                    fh.focus(window, cx);
                                }
                                cx.notify();
                            }))
                    })
                    .child(icon_el(IconName::Pencil, 13., pencil_color)),
            );
            row
        } else {
            let selected_label = crate::i18n::tf(
                "已选 {count} 篇网页剪藏",
                &[("count", format!("{}", ids.len()))],
            );
            h_flex()
                .w_full()
                .flex_shrink_0()
                .min_h(px(FORM_ROW_H))
                .items_center()
                .gap(px(FORM_KEY_GAP))
                .child(form_label(&s, crate::i18n::t("导出内容"), TITLE_KEY_W))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(s.text)
                                .child(selected_label),
                        )
                        .when(highlight_count > 0, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(11.5))
                                    .text_color(s.text3)
                                    .child(crate::i18n::tf(
                                        "含 {count} 条高亮",
                                        &[("count", format!("{}", highlight_count))],
                                    )),
                            )
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .text_color(s.text3)
                                .child(crate::i18n::t("均保留原文章标题")),
                        ),
                )
        };

        let mut group = export_group(&s).child(title_row);
        match target {
            ExportTarget::Quiet => {
                if let Some(rows) = self.render_quiet_target_card(cx) {
                    group = group.child(rows);
                }
            }
            ExportTarget::Obsidian => {
                if let Some(rows) = self.render_obsidian_target_card(cx) {
                    group = group.child(rows);
                }
            }
            ExportTarget::Folder => {
                if let Some(rows) = self.render_folder_target_card(cx) {
                    group = group.child(rows);
                }
            }
        }
        body = body.child(group);
        if let Some(options) = self.render_quiet_options_card(show_highlights, highlight_count, cx)
        {
            body = body.child(div().px(px(8.)).pt(px(8.)).child(options));
        }

        // ---- 底栏：单行安静辅助信息 + 轻描边取消 / 纯黑白主按钮 ----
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
            ExportTarget::Folder => has_folder_dir && !locked,
        };
        let submit_hover = self.hover_value("qd:submit");
        let cancel_hover = self.hover_value("qd:cancel");
        let xml_hover = self.hover_value("qd:xml");

        let mut footer_left = h_flex().flex_1().min_w(px(0.)).items_center();
        if exporting && export_total > 0 {
            footer_left = footer_left.child(aux_text(
                &s,
                crate::i18n::tf(
                    "第 {export_done} / {export_total} 篇 · {export_current}",
                    &[
                        ("export_done", format!("{}", export_done_now)),
                        ("export_total", format!("{}", export_done_total)),
                        ("export_current", format!("{}", export_current)),
                    ],
                ),
            ));
        } else if target == ExportTarget::Obsidian {
            footer_left = footer_left.child(aux_text(&s, ob_hint));
        } else if target == ExportTarget::Folder {
            footer_left = footer_left.child(aux_text(
                &s,
                crate::i18n::tf("配图自动存入 {rel}/", &[("rel", "assets".to_string())]),
            ));
        } else if show_xml_fallback(ids.len(), &kinds) {
            let fid = ids[0].clone();
            let mut xml_link = aux_link(&s, "qd:xml", xml_hover, !locked)
                .child(crate::i18n::t("另存为导入文件…"))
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
            {
                xml_link = xml_link.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_xml.clone(),
                ));
            }
            footer_left = footer_left.child(xml_link);
        }

        let footer = h_flex()
            .flex_shrink_0()
            .w_full()
            .mt(px(4.))
            .px(px(18.))
            .pt(px(13.))
            .pb(px(15.))
            .border_t_1()
            .border_color(s.divider)
            .justify_between()
            .items_center()
            .gap(px(12.))
            .child(footer_left)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .items_center()
                    .child({
                        let mut cancel = secondary_button(
                            &s,
                            "qd:cancel",
                            if locked { 0. } else { cancel_hover },
                            !locked,
                        )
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
                        {
                            cancel = cancel.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.quiet_cancel.clone(),
                            ));
                        }
                        cancel
                    })
                    .child({
                        let submit_label = if exporting {
                            if export_total > 0 {
                                crate::i18n::tf(
                                    "正在导出 {export_done} / {export_total}…",
                                    &[
                                        ("export_done", format!("{}", export_done_now)),
                                        ("export_total", format!("{}", export_done_total)),
                                    ],
                                )
                            } else {
                                crate::i18n::t("正在导出…").to_string()
                            }
                        } else {
                            crate::i18n::t("导出").to_string()
                        };
                        let mut submit = primary_button(
                            &s,
                            "qd:submit",
                            if can_export { submit_hover } else { 0. },
                            can_export || exporting,
                        )
                        .when(exporting, |d| {
                            d.child(icon_el(IconName::LoaderCircle, 12., s.ink_fg))
                        })
                        .child(submit_label)
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:submit", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.submit_active_export(window, cx);
                        }));
                        #[cfg(feature = "devtools")]
                        {
                            submit = submit.child(crate::devtools::rect_probe(
                                self.devtools_hub.rects.quiet_submit.clone(),
                            ));
                        }
                        submit
                    }),
            );

        // ---- 壳层 ----
        let shell_w = 452.0_f32.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 56.0).clamp(340.0, 680.0);

        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .max_h(px(shell_h))
            .rounded(px(16.))
            .bg(s.surface)
            .shadow(s.dialog_shadow.clone())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if this.close_export_popovers() {
                        cx.notify();
                    }
                }),
            )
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

        let modal_top = export_modal_top_px(self.viewport_h);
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
                .child(crate::ui::shared::modal_shell::backdrop(s.scrim))
                .child(crate::ui::shared::modal_shell::top_centered(modal_top).child(shell)),
        )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_export_ribbon_tests.rs"]
mod ribbon_tests;
