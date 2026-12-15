//! 纯正 Quiet 风格旁浮边注：贴行右栏、无竖线、与正文共底。
//!
//! 边注卡只读正文首行矩形做锚点；布局由 `annotations::layout` 的纯函数
//! 裁决，激活卡优先钉在对应行，其余卡片向上/向下让开。收拢态改走手边
//! 轻预览与输入气泡，绝不把正文挤成细条。

use crate::palette::Palette;

use super::peek::small_button;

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
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let mut next = model;
                        next.click();
                        if let Some(clip) = &mut this.clip_reader {
                            if next.annotations_open != model.annotations_open {
                                clip.annotations_open = next.annotations_open;
                                clip.active_hl_pill_open = false;
                                clip.active_hl_pill_anchor = None;
                            }
                            if next.user_collapsed != model.user_collapsed {
                                clip.margin_user_collapsed = next.user_collapsed;
                                clip.active_hl_pill_open = false;
                            }
                        }
                        this.sync_clip_highlights(cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        }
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
        let is_dark = self.palette.is_dark;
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
        let tv = clip.tv_state.clone();
        let views = annotation_views(clip);
        if views.is_empty() {
            return None;
        }
        let (anchored_views, unanchored) = split_unanchored_views(views);
        let editing_id = clip
            .editing_hl
            .as_ref()
            .map(|(id, _, _)| id.clone());
        let active_id = editing_id.clone().or_else(|| clip.active_hl_id.clone());
        let hovered_id = clip.hovered_hl_id.clone();
        let (view_x, view_y, view_w, view_h) = self.reader_view_rect();
        let view_top = (view_y + MARGIN_SAFE_Y).max(60.0);
        let view_bottom = (view_y + view_h - MARGIN_SAFE_Y).min(self.viewport_h - 76.0);
        if view_bottom <= view_top {
            return None;
        }
        // 正文探针在首帧之前为空；用面板几何兜底，保证卡片仍落在阅读区。
        let _ = (view_x, view_w);

        let unanchored_rows: Vec<(AnnotationView, bool, f32)> = unanchored
            .iter()
            .map(|view| {
                let editing = editing_id.as_deref() == Some(view.id.as_str());
                let height = estimate_unanchored_height(&view.note, editing);
                (view.clone(), editing, height)
            })
            .collect();
        let section_h = if unanchored_rows.is_empty() {
            0.0
        } else {
            18.0
                + unanchored_rows
                    .iter()
                    .map(|(_, _, h)| *h + 6.0)
                    .sum::<f32>()
        };
        let cards_bottom = if unanchored_rows.is_empty() {
            view_bottom
        } else {
            (view_bottom - section_h - MARGIN_CARD_GAP).max(view_top)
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
                if bottom < view_top - 40.0 || top > cards_bottom + 40.0 {
                    continue;
                }
                let editing = editing_id.as_deref() == Some(view.id.as_str());
                let height = estimate_card_height(&view.note, &view.quote, editing);
                let index = cards.len();
                cards.push(margin_layout::MarginCard {
                    index,
                    anchor: top,
                    height,
                });
                metas.push((index, view.clone(), editing, height));
            }
        }
        if cards.is_empty() && unanchored_rows.is_empty() {
            return None;
        }
        let active_index = active_id.as_ref().and_then(|id| {
            metas
                .iter()
                .find(|(_, view, _, _)| &view.id == id)
                .map(|(index, _, _, _)| *index)
        });
        let placed = margin_layout::layout_margin_cards(
            &cards,
            active_index,
            view_top,
            cards_bottom,
            MARGIN_CARD_GAP,
        );
        let mut layer = div().absolute().inset_0();
        for (index, view, editing, height) in metas {
            let y = placed
                .iter()
                .find(|(ix, _)| *ix == index)
                .map(|(_, y)| *y)
                .unwrap_or(view_top);
            let active = active_id.as_deref() == Some(view.id.as_str());
            let hovered = hovered_id.as_deref() == Some(view.id.as_str());
            layer = layer.child(self.render_annotation_card(
                view, editing, active, hovered, y, height, is_dark, &p, cx, false,
            ));
        }
        if !unanchored_rows.is_empty() {
            let (pane_w, _, _, _, pane_x0) = self.reader_pane_geometry();
            let left = margin_layout::margin_card_left(pane_x0, pane_w);
            let mut y = (view_bottom - section_h).max(view_top);
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(y))
                    .w(px(MARGIN_NOTE_W))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::tf(
                        "仅网页快照标注 · {n}",
                        &[("n", format!("{}", unanchored_rows.len()))],
                    )),
            );
            y += 18.0;
            for (view, editing, height) in unanchored_rows {
                let active = active_id.as_deref() == Some(view.id.as_str());
                let hovered = hovered_id.as_deref() == Some(view.id.as_str());
                layer = layer.child(self.render_annotation_card(
                    view, editing, active, hovered, y, height, is_dark, &p, cx, true,
                ));
                y += height + 6.0;
            }
        }
        // 收拢态不应同时显示边注；渲染层只依据本层是否返回。
        let _ = window;
        Some(layer)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_annotation_card(
        &mut self,
        view: AnnotationView,
        editing: bool,
        active: bool,
        hovered: bool,
        y: f32,
        height: f32,
        is_dark: bool,
        p: &Palette,
        cx: &mut Context<Self>,
        unanchored: bool,
    ) -> AnyElement {
        let can_locate = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.snapshot.is_some());
        let left = {
            let (pane_w, _, _, _, pane_x0) = self.reader_pane_geometry();
            margin_layout::margin_card_left(pane_x0, pane_w)
        };
        let hl_id_hover = view.id.clone();
        let hl_id_click = view.id.clone();
        let hl_id_edit = view.id.clone();
        let hl_id_del = view.id.clone();
        let note = view.note.clone();
        let note_for_edit = note.clone();
        let quote = view.quote.clone();
        let dot = palette::dot(&view.color);
        let editing_input = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.editing_hl.as_ref().map(|(_, input, _)| input.clone()));
        let border = if active {
            transparent()
        } else {
            alpha_mul(p.border, 0.65)
        };

        let mut card = v_flex()
            .id(format!("anno:card:{}", view.id))
            .absolute()
            .left(px(left))
            .top(px(y))
            .w(px(MARGIN_NOTE_W))
            // 编辑态按内容自然贴合高度，绝不按固定估算高度硬撑出按钮下方空白。
            .when(!editing, |d| d.h(px(height)))
            .p(px(9.))
            .when(editing, |d| d.pb(px(10.)))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_CHIP + 2.0))
            .bg(p.raised)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .occlude()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
                this.set_annotation_hover(
                    if *is_hovered {
                        Some(hl_id_hover.clone())
                    } else {
                        None
                    },
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if this.clip_reader.as_ref().is_some_and(|clip| {
                        matches!(&clip.editing_hl, Some((eid, _, _)) if eid == &hl_id_click)
                    }) {
                        return;
                    }
                    if let Some(clip) = &mut this.clip_reader {
                        clip.active_hl_id = Some(hl_id_click.clone());
                        clip.active_hl_pill_open = false;
                    }
                    let note = this
                        .clip_reader
                        .as_ref()
                        .and_then(|clip| clip.item.as_ref())
                        .and_then(|item| {
                            item.highlights
                                .iter()
                                .find(|hl| hl.id == hl_id_click)
                                .map(|hl| hl.note.clone())
                        })
                        .unwrap_or_default();
                    this.begin_annotation_note_edit(&hl_id_click, note, window, cx);
                }),
            );
        if active {
            card = card.shadow(pill_shadow(is_dark));
        }

        let note_for_footer = note_for_edit.clone();
        let mut quote_row = h_flex()
            .w_full()
            .gap(px(6.))
            .items_center()
            .child(
                div()
                    .w(px(2.))
                    .h(px(16.))
                    .rounded(px(1.))
                    .bg(dot)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .line_height(relative(1.3))
                    .text_color(if active { p.text_secondary } else { p.text_tertiary })
                    .text_ellipsis()
                    .child(quote),
            );
        if !unanchored && (active || hovered) {
            quote_row = quote_row
                .child(
                    div()
                        .id(format!("anno:card-edit:{}", view.id))
                        .w(px(20.))
                        .h(px(20.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon_el(IconName::Pencil, 11.5, p.text_tertiary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.begin_annotation_note_edit(
                                    &hl_id_edit,
                                    note_for_edit.clone(),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(
                    div()
                        .id(format!("anno:card-del:{}", view.id))
                        .w(px(20.))
                        .h(px(20.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon_el(IconName::X, 11., p.text_tertiary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.delete_highlight(&hl_id_del, cx);
                            }),
                        ),
                );
        }
        card = card.child(quote_row);

        if unanchored && !editing {
            let id_locate = view.id.clone();
            let id_edit = view.id.clone();
            let id_del = view.id.clone();
            let note_init = note_for_footer.clone();
            let mut footer = h_flex()
                .w_full()
                .gap(px(2.))
                .items_center()
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("仅网页快照")),
                )
                .child(div().flex_1());
            if can_locate {
                footer = footer.child(
                    quiet_action(format!("anno:card-locate:{}", view.id), crate::i18n::t("定位"), p, false)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.set_reader_view_mode(ReaderViewMode::Snapshot, cx);
                                this.reveal_highlight(&id_locate, cx);
                            }),
                        ),
                );
            }
            footer = footer
                .child(
                    quiet_action(
                        format!("anno:card-note:{}", view.id),
                        if note.trim().is_empty() {
                            crate::i18n::t("批注")
                        } else {
                            crate::i18n::t("改批注")
                        },
                        p,
                        false,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.clip_reader.as_ref().is_some_and(|clip| {
                                matches!(&clip.editing_hl, Some((eid, _, _)) if eid == &id_edit)
                            }) {
                                return;
                            }
                            this.begin_annotation_note_edit(&id_edit, note_init.clone(), window, cx);
                        }),
                    ),
                )
                .child(
                    quiet_action(format!("anno:card-remove:{}", view.id), crate::i18n::t("删除"), p, true)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.delete_highlight(&id_del, cx);
                            }),
                        ),
                );
            card = card.child(footer);
        }

        if editing {
            if let Some(input) = editing_input {
                let shell = div()
                    .w_full()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.subtle)
                    .overflow_hidden()
                    .child(
                        Textarea::new(&input)
                            .appearance(false)
                            .h(px(58.)),
                    );
                card = card.child(shell).child(
                    h_flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            small_button(
                                format!("anno:card-cancel:{}", view.id),
                                crate::i18n::t("取消"),
                                p,
                                false,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.cancel_annotation_note_edit(cx);
                                }),
                            ),
                        )
                        .child(
                            small_button(
                                format!("anno:card-save:{}", view.id),
                                crate::i18n::t("保存"),
                                p,
                                true,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_active_annotation_note(cx);
                                }),
                            ),
                        ),
                );
            }
        } else if !note.trim().is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(p.text)
                    .line_clamp(4)
                    .child(note),
            );
        }
        card.into_any_element()
    }
}

/// 边注底部「仅网页快照」收纳区卡片高度：比常规卡多一行安静动作栏。
pub(crate) fn estimate_unanchored_height(note: &str, editing: bool) -> f32 {
    let base = estimate_card_height(note, "", editing);
    if editing { base } else { base + 22.0 }
}

/// 仅快照降级标注的安静文字按钮。
fn quiet_action(id: String, label: &str, p: &Palette, danger: bool) -> Stateful<Div> {
    let fg = if danger { p.danger } else { p.text_tertiary };
    div()
        .id(id)
        .h(px(20.))
        .px(px(4.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .flex()
        .items_center()
        .cursor_pointer()
        .text_size(px(10.5))
        .text_color(fg)
        .hover(move |s| s.bg(p.hover).text_color(if danger { p.danger } else { p.text }))
        .child(label.to_string())
}
