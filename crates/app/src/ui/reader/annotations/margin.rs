//! Quiet 风格随文边注：与正文共用画布，卡片贴在对应段落右侧留白并随文滚动。
//!
//! 宽屏放得下时按锚点对齐、防重叠推挤；窄窗不收进正文底部也不新开右栏，
//! 默认收拢为行侧标记，点击顶栏「标注 (N)」或正文高亮后从右侧滑出抽屉。

use gpui_kit::component::scroll::Scrollbar;

use super::*;
use super::layout::{
    self as margin_layout, estimate_card_height, estimate_unanchored_height, MarginCard,
    MARGIN_CARD_GAP, MARGIN_NOTE_W, MARGIN_SAFE_Y,
};

/// 顶栏「标注 (N)」入口是否出现：文章（纯净阅读与网页快照）常驻显示。
pub(crate) fn margin_toggle_visible(is_article: bool, _snapshot_mode: bool, _hl_count: usize) -> bool {
    is_article
}

impl AppView {
    /// 阅读顶栏标注入口：宽裕时「标注 (N)」文字胶囊，窄窗按布局计划退化为纯图标
    /// 按钮；激活态与标注层开合同源，槽宽与悬停气泡偏移共用同一份计划。
    pub(crate) fn render_margin_toggle(
        &mut self,
        is_article: bool,
        snapshot_mode: bool,
        hl_count: usize,
        annotations_label: &str,
        plan: &crate::ui::reader_pane::header_layout::ReaderHeaderPlan,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use crate::ui::reader_pane::header_layout::AnnotationToggleMode;
        if !self.settings.reader_show_annotations {
            return None;
        }
        if !margin_toggle_visible(is_article, snapshot_mode, hl_count) {
            return None;
        }
        let active = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| c.annotations_open);
        let btn = if plan.annotation_mode == AnnotationToggleMode::Icon {
            let badge = (hl_count > 0).then(|| format!("{hl_count}"));
            self.reader_tool_btn(
                "rp:annotations",
                IconName::Highlighter,
                "",
                active,
                None,
                badge,
                plan.btn_w,
            )
        } else {
            let p = self.palette;
            let hover = self.hover_value("rp:annotations");
            let bg = if active {
                p.accent_soft
            } else if hover > 0.001 {
                alpha_mul(p.hover, hover)
            } else {
                transparent()
            };
            let fg = if active { p.accent } else { p.text_secondary };
            h_flex()
                .id("rp:annotations")
                .flex_shrink_0()
                .w(px(plan.annotation_w))
                .h(px(crate::ui::metrics::TOOLBAR_PILL_BTN_H))
                .px(px(9.))
                .rounded(px(crate::palette::RADIUS_CONTROL))
                .bg(bg)
                .gap(px(5.))
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(IconName::Highlighter, 14., fg))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(relative(1.2))
                        .text_color(fg)
                        .child(annotations_label.to_string()),
                )
        };
        let btn = btn.relative().child(
            crate::ui::shared::tile_rects::tile_rect_probe(
                &self.navigation.tile_rects,
                "rp:annotations".into(),
            ),
        );
        Some(
            btn.on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:annotations", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:annotations");
                } else {
                    this.tip_leave("reader-top", "rp:annotations");
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:annotations");
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_reader_annotations(cx);
            }))
            .into_any_element(),
        )
    }

    /// 所有标注入口共用的上下文：(是否文章、是否快照态、标注数)。
    fn annotation_visibility_context(&self) -> (bool, bool, usize) {
        let clip = self.clip_reader.as_ref();
        let is_article = clip
            .and_then(|c| c.item.as_ref())
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(true);
        let snapshot_mode = is_article
            && clip.is_some_and(|c| {
                c.snapshot.is_some() && c.view_mode == ReaderViewMode::Snapshot
            });
        let hl_count = clip
            .and_then(|c| c.item.as_ref())
            .map(|i| i.highlights.len())
            .unwrap_or(0);
        (is_article, snapshot_mode, hl_count)
    }

    /// 顶栏按钮 / 快捷键 / devtools 的唯一开合入口。
    pub(crate) fn toggle_reader_annotations(&mut self, cx: &mut Context<Self>) {
        if self.space != crate::AppSpace::Clips {
            return;
        }
        let (is_article, snapshot_mode, hl_count) = self.annotation_visibility_context();
        if !is_article {
            return;
        }
        let Some(open) = self.clip_reader.as_ref().map(|c| c.annotations_open) else {
            return;
        };
        if !margin_toggle_visible(is_article, snapshot_mode, hl_count) && !open {
            return;
        }
        self.set_reader_annotations_visible(!open, cx);
    }

    /// 显式开合（顶栏按钮 / 标题栏收起 / devtools 同一语义）。
    pub(crate) fn set_reader_annotations_visible(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.space != crate::AppSpace::Clips {
            return;
        }
        let (is_article, _snapshot_mode, _hl_count) = self.annotation_visibility_context();
        if !is_article {
            return;
        }
        let Some(current_open) = self.clip_reader.as_ref().map(|c| c.annotations_open) else {
            return;
        };
        if current_open == open {
            return;
        }
        self.stash_active_annotation_draft(cx);
        let narrow = !self.margin_notes_fit_here();
        let reduce_motion = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        if let Some(clip) = &mut self.clip_reader {
            clip.annotations_open = open;
            clip.anno_palette_id = None;
            clip.active_hl_pill_open = false;
            clip.peek_hl_id = None;
            clip.cancel_annotation_hover_wait();
            clip.margin_scrolled_active_id = None;
            clip.anno_sheet_scrolled_active_id = None;
            if open && narrow && !reduce_motion {
                clip.anno_drawer_anim.retarget(
                    1.0,
                    layout::DRAWER_SLIDE_MS,
                    crate::motion::Curve::EaseOut,
                    Instant::now(),
                );
            } else if open {
                clip.anno_drawer_anim.jump(1.0);
            } else {
                clip.anno_drawer_anim.jump(0.0);
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 右侧标注抽屉当前是否真正渲染（pane 渲染与 Esc / 遮罩 / 关闭共用同一判定）。
    /// 与宽屏边注互斥：`margin_notes_visible_for` 为真时走透明留白边注面板（含 0 标注），
    /// 仅窄窗放不下时打开态才显示可关闭的抽屉；切回宽窗后自动恢复边注。
    pub(crate) fn annotation_drawer_visible(&self) -> bool {
        if self.space != crate::AppSpace::Clips || !self.settings.reader_show_annotations {
            return false;
        }
        let Some(clip) = self.clip_reader.as_ref() else {
            return false;
        };
        let Some(item) = clip.item.as_ref() else {
            return false;
        };
        let is_article = item.kind == ItemKind::Article;
        let margin_notes_on = self.margin_notes_visible_for(self.reader_pane_base_width());
        clip.view_mode == ReaderViewMode::Clean
            && margin_layout::annotation_drawer_needed(
                clip.annotations_open,
                is_article,
                false,
                margin_notes_on,
            )
    }

    /// 当前面板是否放得下随文边注（不依赖标注是否打开）。
    pub(crate) fn margin_notes_fit_here(&self) -> bool {
        let pane_w = self.reader_pane_base_width();
        margin_layout::margin_notes_fit(pane_w, self.reader_max_w(), reader_side_pad(pane_w))
    }

    /// 当前是否展示随文边注：标注层已打开、纯净阅读且右侧留白放得下。
    /// 0 条标注同样走宽屏透明留白面板（显示淡灰提示），绝不退化成灰暗遮罩 + 白底抽屉。
    pub(crate) fn margin_notes_visible_for(&self, pane_w: f32) -> bool {
        if !self.settings.reader_show_annotations {
            return false;
        }
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        let Some(item) = clip.item.as_ref() else {
            return false;
        };
        item.kind == ItemKind::Article
            && clip.view_mode == ReaderViewMode::Clean
            && clip.annotations_open
            && margin_layout::margin_notes_fit(pane_w, self.reader_max_w(), reader_side_pad(pane_w))
    }

    /// 水平取当帧分栏几何（已扣除信息栏弹簧宽度），纵向跟随正文裁切探针。
    pub(crate) fn reader_view_rect(&self) -> crate::overlay_pos::Rect {
        let (pane_w, _, _, _, pane_x0) = self.reader_pane_geometry();
        let probe = self.video.scroll_rect_probe.get();
        let header_h = crate::ui::reader_pane::header_layout::READER_HEADER_H;
        let (y, h) = if probe.size.1 > 2.0 {
            (probe.origin.1, probe.size.1)
        } else {
            (header_h, (self.viewport_h - header_h - 72.0).max(1.0))
        };
        crate::overlay_pos::Rect::new(pane_x0, y, pane_w, h)
    }

    /// 随文边注层 / 窄窗行侧标记。宽屏放得下时画同画布上的边注卡；
    /// 窄窗关闭态画行侧轻标记；放不下且已打开时由右侧标注抽屉接手，这里返回 None。
    pub(crate) fn render_annotation_margin(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        if !self.settings.reader_show_annotations {
            return None;
        }
        if self.space != crate::AppSpace::Clips {
            return None;
        }
        let (pane_w, _, _, _, pane_x0) = self.reader_pane_geometry();
        {
            let clip = self.clip_reader.as_ref()?;
            let item = clip.item.as_ref()?;
            if clip.view_mode != ReaderViewMode::Clean
                || item.kind != ItemKind::Article
                || item.highlights.is_empty()
            {
                return None;
            }
        }
        let fits = margin_layout::margin_notes_fit(
            pane_w,
            self.reader_max_w(),
            reader_side_pad(pane_w),
        );
        if !fits {
            let annotations_open = self
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.annotations_open);
            if !margin_layout::annotation_fold_marks_visible(annotations_open, fits, true) {
                return None;
            }
            return self.render_annotation_fold_marks(pane_x0, pane_w, cx);
        }
        let margin_visible = self.margin_notes_visible_for(pane_w);
        let clip = self.clip_reader.as_ref()?;
        if !margin_layout::margin_layer_should_render(
            margin_visible,
            clip.find.open,
            clip.typography_open,
        ) {
            return None;
        }
        let item = clip.item.as_ref()?;
        let article_id = item.id.clone();
        let live_edit = self.active_editing_note_snapshot(cx);
        let tv = clip.tv_state.clone();
        let views = annotation_views(clip);
        if views.is_empty() {
            return None;
        }
        let lib_root = self.current_library_root();
        let resolve_draft = |view: &AnnotationView| -> (String, bool) {
            if let Some((ref lid, ref ltext)) = live_edit {
                if lid == &view.id {
                    return (ltext.clone(), ltext.trim() != view.note.trim());
                }
            }
            if let Some(d) = self.annotation_drafts.get(&lib_root, &article_id, &view.id) {
                if d.trim() != view.note.trim() {
                    return (d.to_string(), true);
                }
            }
            (view.note.clone(), false)
        };
        let (anchored_views, unanchored) = split_unanchored_views(views);
        let editing_id = clip.editing_hl.as_ref().map(|(id, _, _)| id.clone());
        let active_id = editing_id.clone().or_else(|| clip.active_hl_id.clone());
        let hovered_id = clip.hovered_hl_id.clone();
        let palette_id = clip.anno_palette_id.clone();
        let panel_geo = margin_layout::margin_panel_geometry(pane_w, self.viewport_h);
        let reader_view = self.reader_view_rect();
        // 卡片区从内容区面板顶条下方起始：不与顶栏/面板顶条重叠；锚点仍按正文真实行框跟随。
        let view_top = (reader_view.y + MARGIN_SAFE_Y).max(panel_geo.cards_top);
        let view_bottom = (reader_view.y + reader_view.h - MARGIN_SAFE_Y)
            .min(panel_geo.rect.bottom() - MARGIN_SAFE_Y)
            .max(view_top);

        let unanchored_rows: Vec<(AnnotationView, bool, bool, f32)> = unanchored
            .into_iter()
            .map(|mut view| {
                let editing = editing_id.as_deref() == Some(view.id.as_str());
                let (eff, is_draft) = resolve_draft(&view);
                view.note = eff;
                let height = estimate_unanchored_height(&view.note, editing);
                (view, editing, is_draft, height)
            })
            .collect();
        let section_h = if unanchored_rows.is_empty() {
            0.0
        } else {
            18.0 + unanchored_rows.iter().map(|(_, _, _, h)| *h + 6.0).sum::<f32>()
        };

        let mut cards = Vec::new();
        let mut metas = Vec::new();
        if let Some(tv) = tv.as_ref() {
            for view in &anchored_views {
                let Some(display) = view.display.as_ref() else {
                    continue;
                };
                let Some(bounds) = highlight_bounds(tv, display, cx) else {
                    continue;
                };
                let top = bounds.top().as_f32();
                let bottom = bounds.bottom().as_f32();
                if bottom < view_top - 40.0 || top > view_bottom + 40.0 {
                    continue;
                }
                let editing = editing_id.as_deref() == Some(view.id.as_str());
                let mut view = view.clone();
                let (eff, is_draft) = resolve_draft(&view);
                view.note = eff;
                let height = estimate_card_height(&view.note, &view.quote, editing);
                let index = cards.len();
                cards.push(MarginCard {
                    index,
                    anchor: top,
                    height,
                });
                metas.push((index, view, editing, is_draft, height));
            }
        }
        if cards.is_empty() && unanchored_rows.is_empty() {
            return None;
        }
        let budgets = margin_layout::compute_margin_budgets(
            view_top,
            view_bottom,
            !cards.is_empty(),
            section_h,
            MARGIN_CARD_GAP,
        );
        let left = margin_layout::margin_card_left(pane_x0, pane_w);
        let active_index = active_id.as_ref().and_then(|id| {
            metas
                .iter()
                .find(|(_, view, _, _, _)| &view.id == id)
                .map(|(index, _, _, _, _)| *index)
        });
        let (anchored_handle, unanchored_handle, active_changed) = {
            let clip = self.clip_reader.as_mut()?;
            let changed = clip.margin_scrolled_active_id != active_id;
            if changed {
                clip.margin_scrolled_active_id = active_id.clone();
            }
            (
                clip.margin_anchored_scroll.clone(),
                clip.margin_unanchored_scroll.clone(),
                changed,
            )
        };
        let cur_scroll = (-anchored_handle.offset().y.as_f32()).max(0.0);
        let plan = margin_layout::build_margin_scroll_plan(
            &cards,
            active_index,
            view_top,
            budgets.anchored_bottom,
            MARGIN_CARD_GAP,
            cur_scroll,
        );
        if let Some(target) = plan.target_scroll
            && (active_changed || cur_scroll > plan.max_scroll + 0.5)
        {
            anchored_handle.set_offset(point(px(0.), px(-target)));
        }
        let mut layer = div().absolute().inset_0();
        if !metas.is_empty() {
            let anchored_h = (budgets.anchored_bottom - view_top).max(0.0);
            let mut spacer =
                div().relative().w_full().h(px(plan.content_height)).flex_shrink_0();
            for (index, view, editing, is_draft, _height) in metas {
                let y = plan
                    .items
                    .iter()
                    .find(|(ix, _)| *ix == index)
                    .map(|(_, y)| *y)
                    .unwrap_or(0.0);
                let active = active_id.as_deref() == Some(view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(view.id.as_str());
                let card = self.render_annotation_card(
                    view, editing, is_draft, active, hovered, false, true, cx,
                );
                spacer = spacer.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(y))
                        .w(px(MARGIN_NOTE_W))
                        .child(card),
                );
            }
            let can_scroll = plan.max_scroll > 0.5;
            let scroller = div()
                .id("anno:anchored-scroll")
                .size_full()
                .flex()
                .flex_col()
                .when(can_scroll, |d| d.overflow_y_scroll())
                .track_scroll(&anchored_handle)
                .child(spacer);
            let mut inner = div().relative().size_full().child(scroller);
            if can_scroll {
                inner = inner.child(Scrollbar::vertical(&anchored_handle).viewport_from_layout());
            }
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(view_top))
                    .w(px(MARGIN_NOTE_W))
                    .h(px(anchored_h))
                    .overflow_hidden()
                    .child(inner),
            );
        }
        if !unanchored_rows.is_empty() {
            let unanchored_h = (view_bottom - budgets.unanchored_top).max(0.0);
            let mut y = 18.0_f32;
            let mut row_els = Vec::with_capacity(unanchored_rows.len());
            let mut content_h = 18.0_f32;
            for (view, editing, is_draft, height) in unanchored_rows {
                let active = active_id.as_deref() == Some(view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(view.id.as_str());
                let card = self.render_annotation_card(
                    view, editing, is_draft, active, hovered, true, true, cx,
                );
                row_els.push(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(y))
                        .w(px(MARGIN_NOTE_W))
                        .child(card)
                        .into_any_element(),
                );
                y += height + 6.0;
                content_h = y.max(content_h);
            }
            let can_scroll = content_h > unanchored_h + 0.5;
            let mut spacer = div()
                .relative()
                .w_full()
                .h(px(content_h))
                .flex_shrink_0()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(MARGIN_NOTE_W))
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::tf(
                            "仅网页快照标注 · {n}",
                            &[("n", format!("{}", row_els.len()))],
                        )),
                );
            for el in row_els {
                spacer = spacer.child(el);
            }
            let scroller = div()
                .id("anno:unanchored-scroll")
                .size_full()
                .flex()
                .flex_col()
                .when(can_scroll, |d| d.overflow_y_scroll())
                .track_scroll(&unanchored_handle)
                .child(spacer);
            let mut inner = div().relative().size_full().child(scroller);
            if can_scroll {
                inner = inner.child(Scrollbar::vertical(&unanchored_handle).viewport_from_layout());
            }
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(budgets.unanchored_top))
                    .w(px(MARGIN_NOTE_W))
                    .h(px(unanchored_h))
                    .overflow_hidden()
                    .child(inner),
            );
        }
        let _ = window;
        Some(layer)
    }

    /// 窄窗收拢态：每段划线所在行右侧留一枚轻量数量标记，点击展开右侧标注抽屉。
    fn render_annotation_fold_marks(
        &mut self,
        pane_x0: f32,
        pane_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        let tv = clip.tv_state.clone()?;
        let views = annotation_views(clip);
        let (anchored, _) = split_unanchored_views(views);
        let mut groups: Vec<(f32, Vec<AnnotationView>)> = Vec::new();
        for view in anchored {
            let Some(display) = view.display.as_ref() else {
                continue;
            };
            let Some(bounds) = highlight_bounds(&tv, display, cx) else {
                continue;
            };
            let top = bounds.top().as_f32();
            let header_h = crate::ui::reader_pane::header_layout::READER_HEADER_H;
            if top < header_h || top > self.viewport_h - 60.0 {
                continue;
            }
            if let Some((_, group)) = groups.iter_mut().find(|(y, _)| (y - top).abs() < 4.0) {
                group.push(view);
            } else {
                groups.push((top, vec![view]));
            }
        }
        if groups.is_empty() {
            return None;
        }
        let left = margin_layout::fold_mark_left(pane_x0, pane_w);
        let mut layer = div().absolute().inset_0();
        for (top, mut views) in groups {
            let first = views.remove(0);
            let count = 1 + views.len();
            let color_dot = palette::dot(&first.color);
            let bg = palette::halo(&first.color, p.is_dark);
            let click_id = first.id.clone();
            let mark = div()
                .id(format!("anno:fold-mark:{}", first.id))
                .absolute()
                .left(px(left))
                .top(px(top - 1.0))
                .h(px(18.))
                .min_w(px(20.))
                .px(px(5.))
                .rounded(px(5.))
                .bg(bg)
                .border_1()
                .border_color(alpha_mul(color_dot, 0.35))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_secondary)
                .hover(|s| s.bg(p.hover))
                .occlude()
                .child(count.to_string())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_annotation_drawer_at(&click_id, cx);
                }));
            layer = layer.child(mark);
        }
        Some(layer)
    }

    /// 展开窄窗右侧标注抽屉并定位到指定标注（行侧标记点击路径）。
    pub(crate) fn open_annotation_drawer_at(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let reduce_motion = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        if let Some(clip) = &mut self.clip_reader {
            clip.annotations_open = true;
            clip.active_hl_id = Some(hl_id.to_string());
            clip.active_hl_pill_open = false;
            clip.anno_palette_id = None;
            clip.peek_hl_id = None;
            clip.cancel_annotation_hover_wait();
            clip.anno_sheet_scrolled_active_id = None;
            if reduce_motion {
                clip.anno_drawer_anim.jump(1.0);
            } else {
                clip.anno_drawer_anim.retarget(
                    1.0,
                    layout::DRAWER_SLIDE_MS,
                    crate::motion::Curve::EaseOut,
                    Instant::now(),
                );
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 设置正文/标注卡联动悬停的标注，并按需重画柔和轻晕。
    pub(crate) fn set_annotation_hover(
        &mut self,
        id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let changed = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.hovered_hl_id != id);
        if !changed {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.hovered_hl_id = id.clone();
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 指针在正文移动：原生 hit-test 反查标注，悬停约 300ms 后浮出轻预览；
    /// 标注层打开时仍保持正文 ↔ 卡片双向高亮，但不再叠加手边轻预览。
    pub(crate) fn handle_annotation_hover(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let busy = clip.annotations_open || clip.active_hl_pill_open
            || clip.editing_hl.is_some() || clip.pending_sel.is_some();
        let Some(tv) = clip.tv_state.clone() else {
            return;
        };
        let views = annotation_views(clip);
        let ranges = anchored_ranges(&views);
        let hit = hit_at_point(&tv, &ranges, position, cx);
        let suppress = busy || tv.read(cx).is_selecting() || hit.as_ref().is_some_and(|id| {
            let article = clip.displayed_item_id().map(String::as_str).unwrap_or("");
            views.iter().find(|v| &v.id == id).is_none_or(|v| {
                self.stored_annotation_note(article, id, &v.note).0.trim().is_empty()
            })
        });
        self.set_annotation_hover(hit.clone(), cx);
        use crate::ui::reader_pane::AnnotationHoverWait;
        let desired = if suppress {
            AnnotationHoverWait::Idle
        } else if let Some(id) = hit.as_ref() {
            let already_peeking = self
                .clip_reader
                .as_ref()
                .is_some_and(|clip| clip.peek_hl_id.as_deref() == Some(id.as_str()));
            if already_peeking {
                AnnotationHoverWait::Idle
            } else {
                AnnotationHoverWait::ShowPeek(id.clone())
            }
        } else if self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.peek_hl_id.is_some())
        {
            AnnotationHoverWait::HidePeek
        } else {
            AnnotationHoverWait::Idle
        };
        let timer = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.advance_annotation_hover_wait(desired.clone())
        };
        if suppress {
            if let Some(clip) = &mut self.clip_reader {
                clip.peek_hl_id = None;
            }
            cx.notify();
            return;
        }
        if hit.is_none() {
            if let Some(generation) = timer {
                // 从划线句移向轻预览卡会经过小间隙：宽限 240ms 再收起。
                let bg = cx.background_executor().clone();
                let task = cx.spawn(async move |this, cx| {
                    bg.timer(std::time::Duration::from_millis(240)).await;
                    let _ = this.update(cx, |this, cx| {
                        let Some(clip) = &mut this.clip_reader else {
                            return;
                        };
                        if clip.hover_gen != generation
                            || clip.hover_wait != AnnotationHoverWait::HidePeek
                            || clip.hovered_hl_id.is_some()
                            || clip.annotations_open
                        {
                            return;
                        }
                        clip.hover_wait = AnnotationHoverWait::Idle;
                        if clip.peek_hl_id.take().is_some() {
                            cx.notify();
                        }
                    });
                });
                task.detach();
            }
            cx.notify();
            return;
        }
        let id = hit.unwrap();
        if let Some(generation) = timer {
            let bg = cx.background_executor().clone();
            let wait_id = id.clone();
            let task = cx.spawn(async move |this, cx| {
                bg.timer(std::time::Duration::from_millis(300)).await;
                let _ = this.update(cx, |this, cx| {
                    let Some(clip) = &mut this.clip_reader else {
                        return;
                    };
                    if clip.active_hl_pill_open || clip.editing_hl.is_some() || clip.pending_sel.is_some()
                        || clip.hover_gen != generation
                        || clip.hover_wait != AnnotationHoverWait::ShowPeek(wait_id.clone())
                        || clip.hovered_hl_id.as_deref() != Some(wait_id.as_str())
                        || clip.annotations_open
                    {
                        return;
                    }
                    clip.peek_hl_id = Some(wait_id.clone());
                    cx.notify();
                });
            });
            task.detach();
        }
        cx.notify();
    }
}
