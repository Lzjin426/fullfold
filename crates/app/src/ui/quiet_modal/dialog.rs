//! Unified Quiet / Obsidian export dialog shell.

use super::fields::*;
use super::obsidian::attachment_hint;
use super::theme::ExportStyle;
use super::*;
use crate::palette::mix;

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
        let (ob_vault, ob_hint, export_done, export_total, export_current) = {
            let q = self.quiet_integration.quiet_dialog.as_ref()?;
            let vault = q.obsidian.selected_vault().cloned();
            (
                q.obsidian.selected_vault_root.clone(),
                attachment_hint(vault.as_ref(), &q.obsidian.selected_folder),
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

        // ---- 顶栏：标题 + 共享瓷片滑动分段目标切换（与「剪藏 | 图像」同源） ----
        let close_hover = self.hover_value("qd:close");
        let slide = self
            .presentation
            .export_target_slide
            .value(web_time::Instant::now())
            .clamp(0.0, 1.0);
        let mut seg = seg_trough_shell(&p)
            .flex_shrink_0()
            .w(px(220.))
            .h(px(30.));
        for (ix, (key, kind)) in [
            ("qd:target:quiet", ExportTarget::Quiet),
            ("qd:target:obsidian", ExportTarget::Obsidian),
        ]
        .into_iter()
        .enumerate()
        {
            let brand = match kind {
                ExportTarget::Quiet => s.quiet,
                ExportTarget::Obsidian => s.obsidian,
            };
            let icon_color = seg_label_tint(brand, alpha_mul(s.text3, 0.9), ix, slide, 2);
            let label_color = seg_label_tint(s.text, s.text2, ix, slide, 2);
            let mut tab = h_flex()
                .id(key)
                .relative()
                .flex_1()
                .h_full()
                .gap(px(crate::ui::metrics::SPACE_6))
                .items_center()
                .justify_center()
                .rounded(px(crate::palette::concentric_radius(
                    crate::palette::RADIUS_TROUGH,
                    2.0,
                )))
                .when(!locked, |d| d.cursor_pointer());
            // 滑块必须先于标签绘制，否则会盖住文字；百分比定位对齐等宽分段。
            if ix == 0 {
                tab = tab.child(seg_slide_thumb(
                    &p,
                    slide,
                    2,
                    2.0,
                    crate::palette::RADIUS_TROUGH,
                ));
            }
            tab = tab
                .child(brand_icon(kind, icon_color))
                .child(
                    div()
                        .text_size(px(crate::ui::metrics::TEXT_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(label_color)
                        .child(kind.label()),
                );
            if !locked {
                tab = tab.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.switch_export_target(kind, cx);
                }));
            }
            seg = seg.child(tab);
        }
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
                    .child(seg),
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
            .px(px(18.))
            .pt(px(16.))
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

        // 文档标题 / 批量摘要。
        let mut title_block = v_flex().w_full().flex_shrink_0().gap(px(7.));
        if single {
            title_block = title_block.child(field_meta(
                &s,
                crate::i18n::t("文档标题"),
                content_meta,
            ));
            let title_hover = self.hover_value("qd:title-input");
            let mut title_shell = title_input_shell(&s, title_focused, title_hover).on_hover(
                cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:title-input", if *h { 1. } else { 0. });
                    cx.notify();
                }),
            );
            if exporting {
                let title_now = title_input.read(cx).value().to_string();
                title_shell = title_shell.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.5))
                        .text_color(s.text)
                        .child(title_now),
                );
            } else {
                title_shell = title_shell.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.5))
                        .text_color(s.text)
                        .child(Input::new(&title_input).appearance(false)),
                );
            }
            title_block = title_block.child(title_shell);
        } else {
            title_block = title_block.child(field_meta(
                &s,
                crate::i18n::t("导出内容"),
                crate::i18n::t("均保留原文章标题").to_string(),
            ));
            let selected_label = crate::i18n::tf(
                "已选 {count} 篇网页剪藏",
                &[("count", format!("{}", ids.len()))],
            );
            let mut bar = batch_bar(&s).child(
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
            );
            if highlight_count > 0 {
                bar = bar.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .text_color(s.text3)
                        .child(crate::i18n::tf(
                            "含 {count} 条高亮",
                            &[("count", format!("{}", highlight_count))],
                        )),
                );
            }
            title_block = title_block.child(bar);
        }
        body = body.child(title_block);
        body = body.child(export_divider(&s, 15., 12.));

        match target {
            ExportTarget::Quiet => {
                if let Some(rows) = self.render_quiet_target_card(cx) {
                    body = body.child(rows);
                }
            }
            ExportTarget::Obsidian => {
                if let Some(rows) = self.render_obsidian_target_card(cx) {
                    body = body.child(rows);
                }
            }
        }
        body = body.child(export_divider(&s, 14., 4.));
        if let Some(options) = self.render_quiet_options_card(show_highlights, highlight_count, cx)
        {
            body = body.child(options);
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
            .rounded(px(14.))
            .bg(s.modal_bg)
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
