//! 窄屏与网页快照共用的标注面板：沿用新版边注卡样式与操作，不再维护旧抽屉。
//!
//! 宽屏时随文边注直接贴行显示；面板只在窄屏覆盖或快照并排时出现，窗口变宽后
//! 由布局归一回随文边注。面板内保留改色、编辑、删除、复制、草稿、未锚定仅快照、
//! 长文滚动与定位，所有操作复用同一张 `render_annotation_card`。

use super::card::CARD_PALETTE_EXTRA_H;
use super::layout::estimate_card_height;
use super::margin::estimate_unanchored_height;
use super::*;
use gpui_kit::component::scroll::ScrollableElement;

impl AppView {
    pub(crate) fn render_annotation_panel(
        &mut self,
        item: &Item,
        overlay: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let lib_root = self.current_library_root();
        let live_edit = self.active_editing_note_snapshot(cx);
        let live_ref = live_edit.as_ref().map(|(id, t)| (id.as_str(), t.as_str()));
        let draft_count = self
            .annotation_drafts
            .count_for_article(&lib_root, &item.id, &item.highlights, live_ref);
        let head_label = if draft_count > 0 {
            crate::i18n::tf(
                "划词标注（{n}）· {m} 条草稿",
                &[
                    ("n", item.highlights.len().to_string()),
                    ("m", draft_count.to_string()),
                ],
            )
        } else {
            crate::i18n::tf(
                "划词标注（{}）",
                &[("0", format!("{}", item.highlights.len()))],
            )
        };

        let mut panel = v_flex()
            .relative()
            .w(px(ANNO_DRAWER_W))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_l_1()
            .border_color(p.divider)
            .occlude()
            .overflow_hidden();
        if overlay {
            // 窄屏放不下并排时贴右缘覆盖为浮层，正文保持满宽；阴影沿用共享浮层 token。
            panel = panel
                .absolute()
                .top_0()
                .right_0()
                .shadow(pill_shadow(p.is_dark));
        }
        panel = panel.child(
            h_flex()
                .h(px(40.))
                .px(px(16.))
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.divider)
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(head_label),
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
            .px(px(20.))
            .py(px(12.))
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
            let max_card_h = (self.viewport_h - 196.0).max(160.0);
            let rows = {
                let Some(clip) = self.clip_reader.as_ref() else {
                    return panel;
                };
                let mut views = annotation_views(clip);
                if views.is_empty() {
                    // 正文尚未解析的短暂帧仍按原数据顺序展示，不让标注在面板里消失。
                    views = item
                        .highlights
                        .iter()
                        .map(|hl| AnnotationView {
                            id: hl.id.clone(),
                            display: None,
                            quote: hl.quote.clone(),
                            note: hl.note.clone(),
                            color: fullfold_core::highlight::normalize_color_key(&hl.color)
                                .to_string(),
                            style: hl.style,
                            snapshot_only: hl.start == hl.end,
                        })
                        .collect();
                }
                let editing_id = clip.editing_hl.as_ref().map(|(id, _, _)| id.clone());
                let palette_id = clip.anno_palette_id.clone();
                let (anchored, unanchored) = split_unanchored_views(views);
                let mut rows: Vec<(AnnotationView, bool, bool, f32, bool)> = Vec::new();
                let mut push_view = |mut view: AnnotationView, unanchored: bool| {
                    let editing = editing_id.as_deref() == Some(view.id.as_str());
                    let (eff, is_draft) = if let Some((ref lid, ref ltext)) = live_edit {
                        if lid == &view.id {
                            (ltext.clone(), ltext.trim() != view.note.trim())
                        } else if let Some(d) =
                            self.annotation_drafts.get(&lib_root, &item.id, &view.id)
                        {
                            if d.trim() != view.note.trim() {
                                (d.to_string(), true)
                            } else {
                                (view.note.clone(), false)
                            }
                        } else {
                            (view.note.clone(), false)
                        }
                    } else if let Some(d) =
                        self.annotation_drafts.get(&lib_root, &item.id, &view.id)
                    {
                        if d.trim() != view.note.trim() {
                            (d.to_string(), true)
                        } else {
                            (view.note.clone(), false)
                        }
                    } else {
                        (view.note.clone(), false)
                    };
                    let palette_open = palette_id.as_deref() == Some(view.id.as_str());
                    view.note = eff;
                    let base = if unanchored {
                        estimate_unanchored_height(&view.note, editing)
                    } else {
                        estimate_card_height(&view.note, &view.quote, editing)
                    };
                    let height = base
                        + if !editing && palette_open {
                            CARD_PALETTE_EXTRA_H
                        } else {
                            0.0
                        };
                    rows.push((view, editing, is_draft, height, unanchored));
                };
                for view in anchored {
                    push_view(view, false);
                }
                for view in unanchored {
                    push_view(view, true);
                }
                rows
            };

            let active_id = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.active_hl_id.clone())
                .or_else(|| {
                    self.clip_reader
                        .as_ref()
                        .and_then(|c| c.editing_hl.as_ref().map(|(id, _, _)| id.clone()))
                });
            let hovered_id = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.hovered_hl_id.clone());
            let palette_id = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.anno_palette_id.clone());
            let unanchored_count = rows.iter().filter(|r| r.4).count();
            let mut unanchored_header_shown = false;
            for (view, editing, is_draft, height, unanchored) in rows {
                if unanchored && !unanchored_header_shown {
                    unanchored_header_shown = true;
                    list = list.child(
                        div()
                            .w_full()
                            .h(px(16.))
                            .flex()
                            .items_center()
                            .text_size(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::tf(
                                "仅网页快照标注 · {n}",
                                &[("n", format!("{}", unanchored_count))],
                            )),
                    );
                }
                let active = active_id.as_deref() == Some(view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(view.id.as_str());
                let palette_open = palette_id.as_deref() == Some(view.id.as_str());
                let card = self.render_annotation_card(
                    view,
                    editing,
                    is_draft,
                    active,
                    hovered,
                    unanchored,
                    true,
                    palette_open,
                    height,
                    max_card_h,
                    cx,
                );
                list = list.child(card.flex_shrink_0());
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
