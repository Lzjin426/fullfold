//! 标注层的轻量页内控件：宽屏右侧随文边注面板与窄窗右侧滑出抽屉。
//!
//! 宽屏卡片直接贴在正文右侧留白（见 `margin.rs`），面板头部与左侧 1px 分隔线
//! 只在顶栏底线以下展开；窄窗与网页快照用右侧抽屉承接全部卡片，带轻遮罩与独立
//! 滚动，保留改色、编辑、删除、复制、定位、草稿、未锚定仅快照与长文滚动能力。

use crate::palette::Palette;
use gpui_kit::component::scroll::Scrollbar;

use super::drafts;
use super::layout::{estimate_card_height, estimate_unanchored_height};
use super::*;

fn panel_head_icon(id: &'static str, icon: IconName, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(24.))
        .h(px(24.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(icon_el(icon, 14., p.text_secondary))
}

fn head_title_and_count(
    count: usize,
    draft_count: usize,
    p: &Palette,
) -> Vec<AnyElement> {
    let mut out = Vec::with_capacity(2);
    out.push(
        div()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .child(crate::i18n::tf(
                "标注 ({n})",
                &[("n", count.to_string())],
            ))
            .into_any_element(),
    );
    if draft_count > 0 {
        out.push(
            div()
                .text_size(px(11.))
                .text_color(p.text_tertiary)
                .child(crate::i18n::tf(
                    "{n} 条草稿",
                    &[("n", draft_count.to_string())],
                ))
                .into_any_element(),
        );
    }
    out
}

struct DrawerRow {
    view: AnnotationView,
    editing: bool,
    is_draft: bool,
    unanchored: bool,
    height: f32,
}

impl AppView {
    /// 右侧标注面板共用顶条：标题+计数/草稿、复制全部、关闭。
    /// 位于顶栏底线以下的内容区，不与顶栏「标注 (N)」入口同一行撞车。
    #[allow(clippy::too_many_arguments)]
    fn render_annotation_panel_head(
        &mut self,
        count: usize,
        draft_count: usize,
        copy_id: &'static str,
        close_id: &'static str,
        pad_l: f32,
        pad_r: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        h_flex()
            .h(px(super::layout::PANEL_HEAD_H))
            .w_full()
            .flex_shrink_0()
            .pl(px(pad_l))
            .pr(px(pad_r))
            .gap(px(5.))
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .children(head_title_and_count(count, draft_count, &p))
            .child(div().flex_1())
            .child(
                panel_head_icon(copy_id, IconName::Copy, &p).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.copy_all_highlights_md(cx);
                    }),
                ),
            )
            .child(
                panel_head_icon(close_id, IconName::X, &p).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_reader_annotations_visible(false, cx);
                    }),
                ),
            )
    }

    /// 宽屏随文边注面板外壳：只在顶栏底线以下的内容区展开，左缘 1px 语义分隔线，
    /// 内部顶条与窄窗抽屉同源；卡片由根层边注层按正文锚点绘制在顶条下方。
    pub(crate) fn render_annotation_margin_panel(
        &mut self,
        item: &Item,
        pane_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette;
        if !self.settings.reader_show_annotations {
            return None;
        }
        let (visible, find_open, typography_open) = {
            let clip = self.clip_reader.as_ref()?;
            (
                clip.view_mode == ReaderViewMode::Clean
                    && item.kind == ItemKind::Article
                    && !item.highlights.is_empty(),
                clip.find.open,
                clip.typography_open,
            )
        };
        if !visible
            || !super::layout::margin_layer_should_render(true, find_open, typography_open)
        {
            return None;
        }
        let geo = super::layout::margin_panel_geometry(pane_w, self.viewport_h);
        if geo.rect.h <= 0.5 || geo.rect.w <= 0.5 {
            return None;
        }
        let lib_root = self.current_library_root();
        let live_edit = self.active_editing_note_snapshot(cx);
        let live_ref = live_edit.as_ref().map(|(id, t)| (id.as_str(), t.as_str()));
        let draft_count = self.annotation_drafts.count_for_article(
            &lib_root,
            &item.id,
            &item.highlights,
            live_ref,
        );
        let head = self.render_annotation_panel_head(
            item.highlights.len(),
            draft_count,
            "anno:margin-copy",
            "anno:margin-close",
            super::layout::MARGIN_PANEL_PAD_L,
            super::layout::SCROLLBAR_GUTTER,
            cx,
        );
        let mut panel = v_flex()
            .id("anno:margin-panel")
            .absolute()
            .left(px(geo.rect.x))
            .top(px(geo.rect.y))
            .w(px(geo.rect.w))
            .h(px(geo.rect.h))
            .border_l_1()
            .border_color(p.divider)
            .bg(p.canvas)
            .occlude()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head);
        #[cfg(feature = "devtools")]
        {
            panel = panel.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_anno_panel.clone(),
            ));
        }
        Some(panel.into_any_element())
    }

    /// 窄窗右侧滑出抽屉：覆盖正文右侧 + 轻遮罩，点击外部或 Esc 关闭。
    /// 返回 `None` 表示当前不在抽屉形态（宽窗已有随文边注或非纯净文章）。
    pub(crate) fn render_annotation_drawer(
        &mut self,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette;
        let pane_w = self.reader_pane_base_width();
        let drawer_w = super::layout::annotation_drawer_width(pane_w);
        const HEAD_H: f32 = super::layout::PANEL_HEAD_H;
        let now = Instant::now();
        let reduce_motion = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        let progress = {
            let clip = self.clip_reader.as_mut()?;
            if reduce_motion {
                clip.anno_drawer_anim.jump(1.0);
                1.0
            } else {
                if clip.anno_drawer_anim.done(now)
                    && (clip.anno_drawer_anim.value(now) - 1.0).abs() > 0.001
                {
                    clip.anno_drawer_anim.retarget(
                        1.0,
                        super::layout::DRAWER_SLIDE_MS,
                        crate::motion::Curve::EaseOut,
                        now,
                    );
                }
                clip.anno_drawer_anim.value(now).clamp(0.0, 1.0)
            }
        };
        let lib_root = self.current_library_root();
        let live_edit = self.active_editing_note_snapshot(cx);
        let live_ref = live_edit.as_ref().map(|(id, t)| (id.as_str(), t.as_str()));
        let draft_count = self
            .annotation_drafts
            .count_for_article(&lib_root, &item.id, &item.highlights, live_ref);
        let count = item.highlights.len();

        let head = self.render_annotation_panel_head(
            count,
            draft_count,
            "anno:drawer-copy",
            "anno:drawer-close",
            16.0,
            16.0,
            cx,
        );

        let mut rows: Vec<DrawerRow> = Vec::new();
        let mut active_id: Option<String> = None;
        let mut hovered_id: Option<String> = None;
        let mut list_scroll = ScrollHandle::new();
        if let Some(clip) = self.clip_reader.as_ref() {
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
            active_id = clip.active_hl_id.clone().or_else(|| editing_id.clone());
            hovered_id = clip.hovered_hl_id.clone();
            list_scroll = clip.anno_sheet_scroll.clone();
            let live_ref = live_edit.as_ref().map(|(id, t)| (id.as_str(), t.as_str()));
            let mut push_view = |mut view: AnnotationView, unanchored: bool| {
                let editing = editing_id.as_deref() == Some(view.id.as_str());
                let (eff, is_draft) = drafts::resolve_draft_text(
                    &self.annotation_drafts,
                    &lib_root,
                    &item.id,
                    &view,
                    live_ref,
                )
                .unwrap_or_else(|| (view.note.clone(), false));
                view.note = eff;
                let height = if unanchored {
                    estimate_unanchored_height(&view.note, editing)
                } else {
                    estimate_card_height(&view.note, &view.quote, editing)
                };
                rows.push(DrawerRow {
                    view,
                    editing,
                    is_draft,
                    unanchored,
                    height,
                });
            };
            let (anchored, unanchored) = split_unanchored_views(views);
            for view in anchored {
                push_view(view, false);
            }
            for view in unanchored {
                push_view(view, true);
            }
        }

        // 估算内容高度并给激活卡做一次自动滚入（不每帧打断用户手动滚动）。
        let list_h = (self.viewport_h
            - crate::ui::reader_pane::header_layout::READER_HEADER_H
            - READER_BOTTOM_BAR_H
            - HEAD_H
            - 20.0)
            .max(120.0);
        let mut y = 10.0_f32;
        let mut active_top: Option<f32> = None;
        let mut active_h = 0.0_f32;
        let mut seen_unanchored = false;
        for row in &rows {
            if row.unanchored && !seen_unanchored {
                seen_unanchored = true;
                y += 22.0;
            }
            if active_id.as_deref() == Some(row.view.id.as_str()) {
                active_top = Some(y);
                active_h = row.height;
            }
            y += row.height + 10.0;
        }
        let content_h = (y + 16.0).max(list_h);
        let can_scroll = content_h > list_h + 0.5;
        let stored = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.anno_sheet_scrolled_active_id.clone());
        if stored != active_id {
            if let Some(top) = active_top {
                let cur = (-list_scroll.offset().y.as_f32()).max(0.0);
                let max_scroll = (content_h - list_h).max(0.0);
                let cur = cur.clamp(0.0, max_scroll);
                let desired = if top < cur {
                    top
                } else if top + active_h > cur + list_h {
                    (top + active_h - list_h).min(top)
                } else {
                    cur
                }
                .clamp(0.0, max_scroll);
                if (desired - cur).abs() > 0.5 {
                    list_scroll.set_offset(point(px(0.), px(-desired)));
                }
            }
            if let Some(clip) = &mut self.clip_reader {
                clip.anno_sheet_scrolled_active_id = active_id.clone();
            }
        }

        let mut content_col = v_flex()
            .w_full()
            .px(px(16.))
            .pt(px(10.))
            .pb(px(16.))
            .gap(px(10.));
        if rows.is_empty() {
            content_col = content_col.child(
                div()
                    .pt(px(12.))
                    .px(px(4.))
                    .text_size(px(12.))
                    .line_height(relative(1.6))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t(
                        "在左侧正文中拖动选中任意文字，松手即可选择颜色高亮并添加批注。",
                    )),
            );
        } else {
            let unanchored_count = rows.iter().filter(|r| r.unanchored).count();
            let mut unanchored_header_shown = false;
            for row in rows {
                if row.unanchored && !unanchored_header_shown {
                    unanchored_header_shown = true;
                    content_col = content_col.child(
                        div()
                            .w_full()
                            .h(px(12.))
                            .flex()
                            .items_center()
                            .text_size(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::tf(
                                "仅网页快照标注 · {n}",
                                &[("n", format!("{unanchored_count}"))],
                            )),
                    );
                }
                let active = active_id.as_deref() == Some(row.view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(row.view.id.as_str());
                let card = self.render_annotation_card(
                    row.view,
                    row.editing,
                    row.is_draft,
                    active,
                    hovered,
                    row.unanchored,
                    true,
                    cx,
                );
                content_col = content_col.child(card.flex_shrink_0());
            }
        }

        let scroller = div()
            .id("anno:drawer-scroll")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&list_scroll)
            .child(content_col);
        let mut list_wrap = div().relative().w_full().flex_1().min_h(px(0.));
        list_wrap = list_wrap.child(scroller);
        if can_scroll {
            list_wrap = list_wrap.child(Scrollbar::vertical(&list_scroll).viewport_from_layout());
        }

        let slide = super::layout::annotation_drawer_slide_offset(drawer_w, progress);
        let scrim_alpha =
            super::layout::annotation_drawer_scrim_alpha(p.is_dark) * progress;
        let scrim = crate::ui::shared::modal_shell::backdrop(crate::palette::with_alpha(
            0x000000,
            scrim_alpha,
        ))
        .id("anno:drawer-scrim")
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.set_reader_annotations_visible(false, cx);
            }),
        );

        let mut drawer = v_flex()
            .id("anno:drawer")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-slide))
            .w(px(drawer_w))
            .bg(p.raised)
            .border_l_1()
            .border_color(p.divider)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(list_wrap);
        #[cfg(feature = "devtools")]
        {
            drawer = drawer.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_anno_drawer.clone(),
            ));
        }

        Some(
            div()
                .id("anno:drawer-layer")
                .absolute()
                .inset_0()
                .size_full()
                .child(scrim)
                .child(drawer)
                .into_any_element(),
        )
    }
}
