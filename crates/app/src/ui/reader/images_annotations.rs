//! Reader pane images annotations.

use super::*;

impl AppView {
    pub(super) fn render_clipped_image_body(&mut self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        // 动图（GIF/WebP/APNG/AVIF）大图页只用静态 1024 首帧缩略图，避免 GPUI 全帧解码。
        let original = if crate::is_animated_ext(&item.ext) {
            None
        } else {
            self.original_for_preview(&item.id)
        };
        let orig = preferred_reader_image(
            &item.ext,
            original,
            self.thumb_for(&item.id, 1024),
            self.thumb_for(&item.id, 512),
        );
        let source_url = item.source_url.clone();
        let id = item.id.clone();

        let mut col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p(px(28.))
            .gap(px(14.))
            .items_center()
            .overflow_y_scrollbar();

        // 标题与来源
        let mut head = v_flex()
            .w_full()
            .max_w(px(780.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );
        if let Some(url) = source_url {
            let site = site_name(Some(&url)).unwrap_or_else(|| url.clone());
            head = head.child(
                h_flex()
                    .id("rp:img-origin")
                    .gap(px(5.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(p.accent)
                    .child(site)
                    .child(icon_el(IconName::ExternalLink, 11., p.accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(url.clone()));
                        cx.notify();
                    })),
            );
        }
        col = col.child(head);

        // 图片本体（点击或按空格进全屏缩放灯箱）
        let img_box = div()
            .id("rp:img-preview")
            .w_full()
            .max_w(px(780.))
            .min_h(px(240.))
            .max_h(px(560.))
            .rounded(px(12.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(ix) = this.collection.items.iter().position(|i| i.id == id) {
                    this.open_preview_with_window(ix, window);
                    cx.notify();
                }
            }))
            .children(orig.map(|path| {
                crate::ui::widgets::asset_img(path)
                    .max_w_full()
                    .max_h(px(540.))
                    .rounded(px(12.))
                    .object_fit(ObjectFit::Contain)
            }));
        col = col.child(img_box);

        if !item.note.trim().is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(780.))
                    .p(px(12.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.subtle)
                    .text_size(px(13.))
                    .line_height(relative(1.6))
                    .text_color(p.text_secondary)
                    .child(item.note.clone()),
            );
        }

        col.into_any_element()
    }

    pub(super) fn render_annotations_sidebar(
        &mut self,
        item: &Item,
        overlay: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let editing_id = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.editing_hl.as_ref().map(|(id, _, _)| id.clone()));
        let editing_input = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.editing_hl.as_ref().map(|(_, inp, _)| inp.clone()));

        let mut panel = v_flex()
            .relative()
            .w(px(ANNO_DRAWER_W))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_l_1()
            .border_color(p.divider)
            .overflow_hidden();
        if overlay {
            // 窗口放不下「可读正文 + 并排抽屉」：贴右缘覆盖为浮层，
            // 阴影沿用现有浮层 token，正文保持满宽、不再被挤压。
            panel = panel
                .absolute()
                .top_0()
                .right_0()
                .shadow(pill_shadow(p.is_dark));
        }

        panel = panel.child(
            h_flex()
                .h(px(40.))
                .px(px(12.))
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.divider)
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::tf("划词标注（{}）", &[("0", format!("{}", item.highlights.len()))])),
                )
                .child(
                    div()
                        .id("rp:anno-copy-all")
                        .px(px(7.))
                        .h(px(22.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.hover)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("复制全部"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.copy_all_highlights_md(cx);
                        })),
                ),
        );

        let mut list = v_flex()
            .id("rp:anno-list")
            .flex_1()
            .min_h(px(0.))
            .p(px(10.))
            .gap(px(8.))
            .overflow_y_scrollbar();

        if item.highlights.is_empty() {
            list = list.child(
                div()
                    .pt(px(24.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("在左侧正文中拖动选中任意文字，松手即可选择颜色高亮并添加批注。")),
            );
        } else {
            for hl in &item.highlights {
                let hl_id = hl.id.clone();
                let hl_id_click = hl.id.clone();
                let hl_id_edit = hl.id.clone();
                let hl_id_del = hl.id.clone();
                let hl_note_init = hl.note.clone();
                let is_editing = editing_id.as_deref() == Some(hl.id.as_str());
                let dot = highlight_dot_hsla(&hl.color);

                let mut card = v_flex()
                    .id(format!("rp:hl-card:{hl_id}"))
                    .p(px(10.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        h_flex()
                            .id(format!("rp:hl-jump:{hl_id}"))
                            .gap(px(6.))
                            .items_start()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.reveal_highlight(&hl_id_click, cx);
                            }))
                            .child(
                                div()
                                    .mt(px(3.))
                                    .w(px(3.))
                                    .h(px(24.))
                                    .rounded(px(2.))
                                    .bg(dot)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    // 抽屉是固定宽度：引文必须能在卡内换行，不能把卡片撑出面板。
                                    .min_w(px(0.))
                                    .text_size(px(12.5))
                                    .line_height(relative(1.5))
                                    .text_color(p.text)
                                    .child(hl.quote.clone()),
                            ),
                    );

                if is_editing {
                    if let Some(inp) = &editing_input {
                        card = card.child(
                            div()
                                .w_full()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.border)
                                .bg(p.subtle)
                                .overflow_hidden()
                                .child(
                                    Textarea::new(inp)
                                        .appearance(false)
                                        .h(px(56.)),
                                ),
                        );
                    }
                } else if !hl.note.trim().is_empty() {
                    card = card.child(
                        div()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .bg(p.subtle)
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(hl.note.clone()),
                    );
                }

                if hl.start == hl.end {
                    card = card.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("仅网页快照")),
                    );
                }

                // 底部操作行：8 色点 + 批注 + 删除
                let mut actions = h_flex().gap(px(6.)).items_center().justify_between();
                let mut dots = h_flex().gap(px(5.)).items_center();
                for spec in super::annotations::palette::colors() {
                    let ckey = spec.key;
                    let hid = hl.id.clone();
                    let active = hl.color == ckey;
                    dots = dots.child(
                        div()
                            .id(format!("rp:hl-recolor:{hid}:{ckey}"))
                            .w(px(12.))
                            .h(px(12.))
                            .rounded(px(6.))
                            .bg(super::annotations::palette::dot(ckey))
                            .when(active, |d| d.border_2().border_color(p.text))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.update_highlight_color(&hid, ckey, cx);
                            })),
                    );
                }
                actions = actions.child(dots).child(
                    h_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .id(format!("rp:hl-edit:{hl_id}"))
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .hover(|s| s.text_color(p.accent))
                                .cursor_pointer()
                                .child(if hl.note.is_empty() { crate::i18n::t("批注") } else { crate::i18n::t("改批注") })
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.start_edit_highlight_note(
                                        hl_id_edit.clone(),
                                        hl_note_init.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .id(format!("rp:hl-del:{hl_id}"))
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .hover(|s| s.text_color(p.danger))
                                .cursor_pointer()
                                .child(crate::i18n::t("删除"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.delete_highlight(&hl_id_del, cx);
                                })),
                        ),
                );
                card = card.child(actions);
                list = list.child(card);
            }
        }

        let mut panel = panel.child(list);
        #[cfg(feature = "devtools")]
        {
            panel = panel.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_anno_drawer.clone(),
            ));
        }
        panel
    }
}
