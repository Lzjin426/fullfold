//! 标注层的轻量页内控件：宽屏右侧随文浮动边注面板与窄窗右侧滑出抽屉。
//!
//! 宽屏面板无边框、无分割线、无子顶条、透明融入画布；卡片仅保留圆角与细描边，
//! 无外扩阴影，0 标注时只在留白上方轻放一句淡灰提示。窄窗与网页快照用右侧抽屉
//! 承接全部卡片，带轻遮罩与独立滚动；关闭走阅读顶栏「标注 (N)」按钮，复制全部在
//! 「··· 更多」菜单。

use gpui_kit::component::scroll::Scrollbar;

use super::drafts;
use super::layout::{estimate_card_height, estimate_unanchored_height};
use super::*;

struct DrawerRow {
    view: AnnotationView,
    editing: bool,
    is_draft: bool,
    unanchored: bool,
    height: f32,
}

impl AppView {
    /// 宽屏随文边注面板外壳：只在顶栏底线以下的内容区展开，无边框、无分割线、
    /// 无子顶条、透明融入阅读画布；卡片由根层边注层按正文锚点绘制。
    /// 0 条标注时只在留白上方轻放一句淡灰提示，不显示重复标题或孤立图标。
    pub(crate) fn render_annotation_margin_panel(
        &mut self,
        item: &Item,
        panel_plan: &crate::ui::reader_pane::header_layout::MarginPanelPlan,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let geo = panel_plan.geometry;
        if geo.rect.h <= 0.5 || geo.rect.w <= 0.5 {
            return None;
        }
        let p = self.palette;
        let mut panel = v_flex()
            .id("anno:margin-panel")
            .absolute()
            .left(px(geo.rect.x))
            .top(px(geo.rect.y))
            .w(px(geo.rect.w))
            .h(px(geo.rect.h))
            .occlude()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if item.highlights.is_empty() {
            panel = panel.child(
                div()
                    .w_full()
                    .pt(px(super::layout::MARGIN_SAFE_Y))
                    .pl(px(super::layout::MARGIN_PANEL_PAD_L))
                    .pr(px(super::layout::MARGIN_PANEL_PAD_R))
                    .text_size(px(crate::ui::empty_state::COMPACT_EMPTY_DESC_SIZE))
                    .line_height(relative(crate::ui::empty_state::COMPACT_EMPTY_LINE_HEIGHT))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("在左侧选中文字，即可高亮并添加批注")),
            );
        }
        #[cfg(feature = "devtools")]
        {
            panel = panel.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_anno_panel.clone(),
            ));
        }
        Some(panel.into_any_element())
    }

    /// 窄窗右侧滑出抽屉：覆盖正文右侧 + 轻遮罩，无左边线，以抬起底色与柔和阴影
    /// 保持克制浮动浮层质感；点击外部或 Esc 关闭。
    /// 返回 `None` 表示当前不在抽屉形态（宽窗已有随文边注或非纯净文章）。
    pub(crate) fn render_annotation_drawer(
        &mut self,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette;
        let pane_w = self.reader_pane_base_width();
        let drawer_w = super::layout::annotation_drawer_width(pane_w);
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
        let empty_rows = rows.is_empty();
        if !empty_rows {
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
        if empty_rows {
            list_wrap = list_wrap.child(crate::ui::empty_state::empty_page_frame(
                0.0,
                crate::ui::empty_state::PAGE_EMPTY_GLYPH_BOX,
                crate::ui::empty_state::empty_icon_glyph(IconName::Highlighter, &p),
                crate::ui::empty_state::empty_page_text(
                    &p,
                    crate::i18n::t("当前文章还没有高亮标注").to_string(),
                    crate::i18n::t("在左侧选中文字，即可高亮并添加批注").to_string(),
                    p.text_secondary,
                ),
            ));
        } else {
            list_wrap = list_wrap.child(scroller);
            if can_scroll {
                list_wrap = list_wrap.child(Scrollbar::vertical(&list_scroll).viewport_from_layout());
            }
        }

        let slide = super::layout::annotation_drawer_slide_offset(drawer_w, progress);
        let scrim_alpha =
            super::layout::annotation_drawer_scrim_alpha(p.is_dark) * progress;
        let scrim = crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0., scrim_alpha))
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
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
