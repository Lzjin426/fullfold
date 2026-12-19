//! 纯正 Quiet 风格旁浮边注：贴行右栏、无竖线、与正文共底。
//!
//! 边注卡只读正文首行矩形做锚点；布局由 `annotations::layout` 的纯函数
//! 裁决，激活卡优先钉在对应行，其余卡片向上/向下让开。收拢态改走手边
//! 轻预览与输入气泡，绝不把正文挤成细条。

use gpui_kit::component::scroll::Scrollbar;

use super::card::CARD_PALETTE_EXTRA_H;

use super::*;
use crate::ui::reader_pane::annotations::layout::{
    self as margin_layout, estimate_card_height, MARGIN_CARD_GAP, MARGIN_NOTE_W, MARGIN_SAFE_Y,
};

/// 顶栏唯一标注/边注入口的纯状态机：快照态与窄屏走抽屉，宽屏走边注收起/展开。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MarginToggleState {
    pub snapshot_mode: bool,
    pub fits: bool,
    pub annotations_open: bool,
    pub user_collapsed: bool,
}

impl MarginToggleState {
    pub(crate) fn margin_visible(&self) -> bool {
        !self.snapshot_mode && self.fits && !self.annotations_open && !self.user_collapsed
    }

    pub(crate) fn active(&self) -> bool {
        if self.snapshot_mode || !self.fits || self.annotations_open {
            self.annotations_open
        } else {
            self.margin_visible()
        }
    }

    /// 点击顶栏入口：展开 ↔ 收起往返翻转。
    pub(crate) fn click(&mut self) {
        if self.snapshot_mode || !self.fits || self.annotations_open {
            self.annotations_open = !self.annotations_open;
        } else {
            self.user_collapsed = !self.user_collapsed;
        }
    }
}

/// 顶栏唯一标注入口是否出现：文章快照态恒保留，纯净阅读有标注才出现。
pub(crate) fn margin_toggle_visible(is_article: bool, snapshot_mode: bool, hl_count: usize) -> bool {
    is_article && (snapshot_mode || hl_count > 0)
}

/// 窗口变宽后自动把窄屏/快照抽屉归一为宽屏随文边注，避免停留在旧浮层或保持隐藏。
pub(crate) fn normalize_annotation_state(
    snapshot_mode: bool,
    fits: bool,
    annotations_open: bool,
    user_collapsed: bool,
) -> (bool, bool) {
    if !snapshot_mode && fits && annotations_open {
        (false, false)
    } else {
        (annotations_open, user_collapsed)
    }
}

impl AppView {

    /// 阅读顶栏「收起/展开边注」开关：宽屏原地切换，窄屏退化为打开批注总览。
    pub(crate) fn render_margin_toggle(
        &mut self,
        is_article: bool,
        snapshot_mode: bool,
        hl_count: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette;
        if !self.settings.reader_show_annotations {
            return None;
        }
        if !margin_toggle_visible(is_article, snapshot_mode, hl_count) {
            return None;
        }
        {
            let pane_body_w = self.reader_pane_base_width();
            let fits = snapshot_mode
                || super::layout::margin_notes_fit(
                    pane_body_w,
                    self.reader_max_w(),
                    reader_side_pad(pane_body_w),
                );
            let (annotations_open, user_collapsed) = self
                .clip_reader
                .as_ref()
                .map(|c| (c.annotations_open, c.margin_user_collapsed))
                .unwrap_or((false, false));
            let model = MarginToggleState {
                snapshot_mode,
                fits,
                annotations_open,
                user_collapsed,
            };
            let active = model.active();
            let label = if active {
                crate::i18n::tf("收起边注 · {n}", &[("n", format!("{hl_count}"))])
            } else if fits {
                crate::i18n::tf("展开边注 · {n}", &[("n", format!("{hl_count}"))])
            } else {
                crate::i18n::tf("边注 · {n}", &[("n", format!("{hl_count}"))])
            };
            Some(
                div()
                    .id("rp:margin-toggle")
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(if active {
                        alpha_mul(p.hover, 0.7)
                    } else {
                        transparent()
                    })
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(label)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_reader_annotations(cx);
                    }))
                    .into_any_element(),
            )
        }
    }

    /// 所有标注入口共用的布局快照：(是否文章、是否快照态、是否放得下随文边注、标注数)。
    fn annotation_visibility_context(&self) -> (bool, bool, bool, usize) {
        let clip = self.clip_reader.as_ref();
        let is_article = clip
            .and_then(|c| c.item.as_ref())
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(true);
        let has_snapshot = clip.is_some_and(|c| c.snapshot.is_some());
        let snapshot_mode = is_article
            && has_snapshot
            && clip.is_some_and(|c| c.view_mode == ReaderViewMode::Snapshot);
        let pane_w = self.reader_pane_base_width();
        let fits = snapshot_mode
            || margin_layout::margin_notes_fit(
                pane_w,
                self.reader_max_w(),
                reader_side_pad(pane_w),
            );
        let hl_count = clip
            .and_then(|c| c.item.as_ref())
            .map(|i| i.highlights.len())
            .unwrap_or(0);
        (is_article, snapshot_mode, fits, hl_count)
    }

    fn apply_annotation_visibility(
        &mut self,
        model: MarginToggleState,
        next: MarginToggleState,
        snapshot_mode: bool,
        cx: &mut Context<Self>,
    ) {
        self.stash_active_annotation_draft(cx);
        if let Some(clip) = &mut self.clip_reader {
            if next.annotations_open != model.annotations_open {
                clip.annotations_open = next.annotations_open;
                if !next.annotations_open {
                    clip.anno_mode = None;
                    clip.anno_palette_id = None;
                }
                clip.active_hl_pill_open = false;
                clip.active_hl_pill_anchor = None;
                clip.peek_hl_id = None;
            }
            if next.user_collapsed != model.user_collapsed {
                clip.margin_user_collapsed = next.user_collapsed;
                clip.active_hl_pill_open = false;
                clip.peek_hl_id = None;
                clip.anno_palette_id = None;
            }
            clip.anno_mode = super::super::annotation_panel_mode(clip.annotations_open);
        }
        // 标注面板与信息栏共用同一右栏：打开标注面板时收起信息栏，避免双栏并排挤碎正文。
        if next.annotations_open && !self.chrome.inspector_state.collapsed() {
            self.set_inspector_open(false);
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 顶栏按钮 / 快捷键 / devtools 的唯一开合入口：宽屏控制随文边注，窄屏与快照控制统一面板。
    pub(crate) fn toggle_reader_annotations(&mut self, cx: &mut Context<Self>) {
        if self.space != crate::AppSpace::Clips {
            return;
        }
        let (is_article, snapshot_mode, fits, hl_count) = self.annotation_visibility_context();
        let Some((annotations_open, user_collapsed)) = self
            .clip_reader
            .as_ref()
            .map(|c| (c.annotations_open, c.margin_user_collapsed))
        else {
            return;
        };
        if !is_article {
            return;
        }
        if !margin_toggle_visible(is_article, snapshot_mode, hl_count) && !annotations_open {
            return;
        }
        let model = MarginToggleState {
            snapshot_mode,
            fits,
            annotations_open,
            user_collapsed,
        };
        let mut next = model;
        next.click();
        self.apply_annotation_visibility(model, next, snapshot_mode, cx);
    }

    /// 显式开合（devtools / 自动化路径）：语义与顶栏按钮一致，绝不绕过宽屏归一。
    pub(crate) fn set_reader_annotations_visible(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.space != crate::AppSpace::Clips {
            return;
        }
        let (is_article, snapshot_mode, fits, hl_count) = self.annotation_visibility_context();
        if !is_article {
            return;
        }
        let Some((annotations_open, user_collapsed)) = self
            .clip_reader
            .as_ref()
            .map(|c| (c.annotations_open, c.margin_user_collapsed))
        else {
            return;
        };
        if !snapshot_mode && hl_count == 0 {
            if open {
                return;
            }
            if !annotations_open {
                return;
            }
        }
        let model = MarginToggleState {
            snapshot_mode,
            fits,
            annotations_open,
            user_collapsed,
        };
        let mut next = model;
        if snapshot_mode || !fits {
            next.annotations_open = open;
            if open {
                next.user_collapsed = false;
            }
        } else {
            next.annotations_open = false;
            next.user_collapsed = !open;
        }
        self.apply_annotation_visibility(model, next, snapshot_mode, cx);
    }

    /// 设置正文/边注卡联动悬停的标注，并按需重画柔和轻晕。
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

    /// 指针在正文移动：原生 hit-test 反查标注，悬停约 300ms 后在收拢态浮出轻预览。
    pub(crate) fn handle_annotation_hover(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let (pane_w, _, _, _, _) = self.reader_pane_geometry();
        let margin_visible = self.margin_notes_visible_for(pane_w);
        let Some(tv) = clip.tv_state.clone() else {
            return;
        };
        let views = annotation_views(clip);
        let ranges = anchored_ranges(&views);
        let hit = hit_at_point(&tv, &ranges, position, cx);
        self.set_annotation_hover(hit.clone(), cx);
        let generation = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.hover_gen = clip.hover_gen.wrapping_add(1);
            clip.hover_gen
        };
        if hit.is_none() || margin_visible {
            let pending_peek = self
                .clip_reader
                .as_ref()
                .is_some_and(|clip| clip.peek_hl_id.is_some());
            if margin_visible {
                if let Some(clip) = &mut self.clip_reader {
                    clip.peek_hl_id = None;
                }
                cx.notify();
                return;
            }
            if pending_peek {
                // 从划线句移向轻预览卡会经过 8px 间隙：宽限 240ms 再收起，
                // 指针进入卡片会刷新 generation 取消这次清除。
                let bg = cx.background_executor().clone();
                let task = cx.spawn(async move |this, cx| {
                    bg.timer(std::time::Duration::from_millis(240)).await;
                    let _ = this.update(cx, |this, cx| {
                        let Some(clip) = &mut this.clip_reader else {
                            return;
                        };
                        if clip.hover_gen != generation
                            || clip.hovered_hl_id.is_some()
                            || clip.margin_visible
                        {
                            return;
                        }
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
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            bg.timer(std::time::Duration::from_millis(300)).await;
            let _ = this.update(cx, |this, cx| {
                let Some(clip) = &mut this.clip_reader else {
                    return;
                };
                if clip.hover_gen != generation
                    || clip.hovered_hl_id.as_deref() != Some(id.as_str())
                    || clip.margin_visible
                {
                    return;
                }
                clip.peek_hl_id = Some(id.clone());
                cx.notify();
            });
        });
        task.detach();
    }

    /// 当前是否展示旁浮边注：用户未收起、确有标注、当前面板放得下。
    pub(crate) fn margin_notes_visible_for(&self, pane_w: f32) -> bool {
        if !self.settings.reader_show_annotations {
            return false;
        }
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        if clip.annotations_open
            || clip.view_mode == ReaderViewMode::Snapshot
            || clip.margin_user_collapsed
        {
            return false;
        }
        if clip
            .item
            .as_ref()
            .map(|item| item.highlights.is_empty())
            .unwrap_or(true)
        {
            return false;
        }
        margin_layout::margin_notes_fit(pane_w, self.reader_max_w(), reader_side_pad(pane_w))
    }

    /// 阅读区可视矩形（窗口坐标）：正文探针优先，未绘制时退化为面板几何。
    fn reader_view_rect(&self) -> (f32, f32, f32, f32) {
        let probe = self.video.scroll_rect_probe.get();
        if probe.size.0 > 2.0 && probe.size.1 > 2.0 {
            return (probe.origin.0, probe.origin.1, probe.size.0, probe.size.1);
        }
        let (pane_w, _, _, _, pane_x0) = self.reader_pane_geometry();
        (pane_x0, 52.0, pane_w.max(1.0), (self.viewport_h - 52.0 - 72.0).max(1.0))
    }

    /// 旁浮边注层。返回 `None` 表示当前应收拢（窄屏、用户收起或没有标注）。
    pub(crate) fn render_annotation_margin(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let (pane_w, _, _, _, _) = self.reader_pane_geometry();
        if !self.margin_notes_visible_for(pane_w) {
            return None;
        }
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != ReaderViewMode::Clean {
            return None;
        }
        let item = clip.item.as_ref()?;
        if item.kind != ItemKind::Article {
            return None;
        }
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
        let editing_id = clip
            .editing_hl
            .as_ref()
            .map(|(id, _, _)| id.clone());
        let active_id = editing_id.clone().or_else(|| clip.active_hl_id.clone());
        let hovered_id = clip.hovered_hl_id.clone();
        let palette_id = clip.anno_palette_id.clone();
        let (view_x, view_y, view_w, view_h) = self.reader_view_rect();
        let view_top = (view_y + MARGIN_SAFE_Y).max(60.0);
        let view_bottom = (view_y + view_h - MARGIN_SAFE_Y).min(self.viewport_h - 76.0);
        if view_bottom <= view_top {
            return None;
        }
        // 正文探针在首帧之前为空；用面板几何兜底，保证卡片仍落在阅读区。
        let _ = (view_x, view_w);

        let unanchored_rows: Vec<(AnnotationView, bool, bool, f32)> = unanchored
            .into_iter()
            .map(|mut view| {
                let editing = editing_id.as_deref() == Some(view.id.as_str());
                let (eff, is_draft) = resolve_draft(&view);
                let palette_open = palette_id.as_deref() == Some(view.id.as_str());
                view.note = eff;
                let height = estimate_unanchored_height(&view.note, editing)
                    + if !editing && palette_open {
                        CARD_PALETTE_EXTRA_H
                    } else {
                        0.0
                    };
                (view, editing, is_draft, height)
            })
            .collect();
        let section_h = if unanchored_rows.is_empty() {
            0.0
        } else {
            18.0
                + unanchored_rows
                    .iter()
                    .map(|(_, _, _, h)| *h + 6.0)
                    .sum::<f32>()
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
                let palette_open = palette_id.as_deref() == Some(view.id.as_str());
                view.note = eff;
                let height = estimate_card_height(&view.note, &view.quote, editing)
                    + if !editing && palette_open {
                        CARD_PALETTE_EXTRA_H
                    } else {
                        0.0
                    };
                let index = cards.len();
                cards.push(margin_layout::MarginCard {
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
        for (card, meta) in cards.iter_mut().zip(metas.iter_mut()) {
            if !meta.2 {
                let capped = card.height.min(budgets.anchored_max_card_h);
                card.height = capped;
                meta.4 = capped;
            }
        }
        let (pane_w, _, _, _, pane_x0) = self.reader_pane_geometry();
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
            if changed { clip.margin_scrolled_active_id = active_id.clone(); }
            (clip.margin_anchored_scroll.clone(), clip.margin_unanchored_scroll.clone(), changed)
        };
        let cur_scroll = (-anchored_handle.offset().y.as_f32()).max(0.0);
        let plan = margin_layout::build_margin_scroll_plan(&cards, active_index, view_top, budgets.anchored_bottom, MARGIN_CARD_GAP, cur_scroll);
        if let Some(target) = plan.target_scroll && (active_changed || cur_scroll > plan.max_scroll + 0.5) {
            anchored_handle.set_offset(point(px(0.), px(-target)));
        }
        let mut layer = div().absolute().inset_0();
        if !metas.is_empty() {
            let anchored_h = (budgets.anchored_bottom - view_top).max(0.0);
            let mut spacer = div().relative().w_full().h(px(plan.content_height)).flex_shrink_0();
            for (index, view, editing, is_draft, height) in metas {
                let y = plan.items.iter().find(|(ix, _)| *ix == index).map(|(_, y)| *y).unwrap_or(0.0);
                let active = active_id.as_deref() == Some(view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(view.id.as_str());
                let palette_open = palette_id.as_deref() == Some(view.id.as_str());
                spacer = spacer.child(
                    self.render_annotation_card(
                        view,
                        editing,
                        is_draft,
                        active,
                        hovered,
                        false,
                        false,
                        palette_open,
                        height,
                        budgets.anchored_max_card_h,
                        cx,
                    )
                    .absolute()
                    .left_0()
                    .top(px(y)),
                );
            }
            let can_scroll = plan.max_scroll > 0.5;
            let scroller = div().id("anno:anchored-scroll").size_full().flex().flex_col().when(can_scroll, |d| d.overflow_y_scroll()).track_scroll(&anchored_handle).child(spacer);
            let mut inner = div().relative().size_full().child(scroller);
            if can_scroll { inner = inner.child(Scrollbar::vertical(&anchored_handle).viewport_from_layout()); }
            layer = layer.child(div().absolute().left(px(left)).top(px(view_top)).w(px(MARGIN_NOTE_W)).h(px(anchored_h)).overflow_hidden().child(inner));
        }
        if !unanchored_rows.is_empty() {
            let unanchored_h = (view_bottom - budgets.unanchored_top).max(0.0);
            let mut y = 0.0_f32;
            let mut row_els = Vec::with_capacity(unanchored_rows.len());
            y += 18.0;
            for (view, editing, is_draft, height) in unanchored_rows {
                let capped = if editing { height } else { height.min(budgets.unanchored_max_card_h) };
                let active = active_id.as_deref() == Some(view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(view.id.as_str());
                let palette_open = palette_id.as_deref() == Some(view.id.as_str());
                row_els.push(
                    self.render_annotation_card(
                        view,
                        editing,
                        is_draft,
                        active,
                        hovered,
                        true,
                        false,
                        palette_open,
                        capped,
                        budgets.unanchored_max_card_h,
                        cx,
                    )
                    .absolute()
                    .left_0()
                    .top(px(y))
                    .into_any_element(),
                );
                y += capped + 6.0;
            }
            let content_h = y.max(unanchored_h);
            let can_scroll = content_h > unanchored_h + 0.5;
            let mut spacer = div().relative().w_full().h(px(content_h)).flex_shrink_0().child(
                div().absolute().left_0().top_0().w(px(MARGIN_NOTE_W)).h(px(16.)).flex().items_center().text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(p.text_tertiary)
                    .child(crate::i18n::tf("仅网页快照标注 · {n}", &[("n", format!("{}", row_els.len()))])),
            );
            for el in row_els { spacer = spacer.child(el); }
            let scroller = div().id("anno:unanchored-scroll").size_full().flex().flex_col().when(can_scroll, |d| d.overflow_y_scroll()).track_scroll(&unanchored_handle).child(spacer);
            let mut inner = div().relative().size_full().child(scroller);
            if can_scroll { inner = inner.child(Scrollbar::vertical(&unanchored_handle).viewport_from_layout()); }
            layer = layer.child(div().absolute().left(px(left)).top(px(budgets.unanchored_top)).w(px(MARGIN_NOTE_W)).h(px(unanchored_h)).overflow_hidden().child(inner));
        }
        // 收拢态不应同时显示边注；渲染层只依据本层是否返回。
        let _ = window;
        Some(layer)
    }


}

/// 边注底部「仅网页快照」收纳区卡片高度：比常规卡多一行安静动作栏。
pub(crate) fn estimate_unanchored_height(note: &str, editing: bool) -> f32 {
    let base = estimate_card_height(note, "", editing);
    if editing { base } else { base + 22.0 }
}
