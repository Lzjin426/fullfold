//! 单行极清悬浮工具条：新建与点击已有标注共用同一条胶囊。
//!
//! 既有标注右侧直接删除。位置始终来自展示文本的真实行框。

use super::*;
use crate::overlay_pos::{Rect, SAFE_MARGIN};
use crate::ui::metrics;
use fullfold_core::highlight::HighlightStyle;

const SELECTION_GAP: f32 = 10.0;
const PILL_H: f32 = metrics::TOOLBAR_PILL_H;
const PILL_W: f32 = 288.0;

/// 先尝试首行上方，再尝试末行下方。跨屏选区两侧均无空间时停靠阅读区边缘。
pub(crate) fn toolbar_rect(lines: overlay::SelectionBounds, view: Rect) -> Rect {
    let safe = view.inset(SAFE_MARGIN);
    let w = PILL_W.min(safe.w);
    let x = (lines.anchor(view).center().0 - w * 0.5).clamp(safe.x, safe.x + (safe.w - w));
    let last_y = (view.bottom() - PILL_H).max(view.y);
    let above = lines.top.map(|y| y - SELECTION_GAP - PILL_H);
    let below = lines.bottom.map(|y| y + SELECTION_GAP);
    let y = above
        .filter(|&y| y >= view.y)
        .or_else(|| below.filter(|&y| y <= last_y))
        .unwrap_or(if lines.top.is_none() { view.y } else { last_y })
        .clamp(view.y, last_y);
    Rect::new(x, y, w, PILL_H)
}

/// 样例浮条只提供高亮 / 下划线两种样式；旧数据里的波浪样式仍照常读取渲染。
const TOOLBAR_STYLES: [HighlightStyle; 2] = [HighlightStyle::Highlight, HighlightStyle::Underline];

impl AppView {
    /// 窗口根层单行浮条。返回 `None` 表示没有选区、也没有激活的已有标注。
    pub(crate) fn render_annotation_toolbar(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space != crate::AppSpace::Clips
            || self.quiet_integration.quiet_dialog.is_some()
            || self.modal.dialog.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != ReaderViewMode::Clean {
            return None;
        }
        let state = clip.tv_state.as_ref()?.read(cx);
        if state.is_selecting() || clip.editing_hl.is_some() {
            return None;
        }
        let pending = clip.pending_sel.clone();
        let edit_id = clip
            .active_hl_id
            .clone()
            .filter(|_| clip.active_hl_pill_open && pending.is_none());
        if pending.is_none() && edit_id.is_none() {
            return None;
        }
        let views = annotation_views(clip);
        let edit_view = edit_id
            .as_ref()
            .and_then(|id| views.iter().find(|view| &view.id == id))
            .cloned();
        if edit_id.is_some() && edit_view.is_none() {
            return None;
        }
        let active_color = edit_view
            .as_ref()
            .map(|view| view.color.clone())
            .unwrap_or_else(|| clip.active_hl_color.clone());
        let active_style = edit_view
            .as_ref()
            .map(|view| view.style)
            .unwrap_or(clip.active_hl_style);
        let note = edit_view
            .as_ref()
            .map(|view| view.note.clone())
            .unwrap_or_default();
        let range = if let Some(sel) = &pending {
            state
                .selected_source_range()
                .unwrap_or_else(|| clip.indent_map.to_display(sel.start..sel.end))
        } else {
            edit_view.as_ref()?.display.clone()?
        };
        let lines =
            overlay::selection_bounds(clip.display_markdown.as_deref()?, range, |i, affinity| {
                state.bounds_for_source_offset(i, affinity)
            });
        let placed = toolbar_rect(lines, self.reader_view_rect());
        if placed.w <= 0.0 {
            return None;
        }
        let mut pill = pill_group_with_bg(&p, p.raised)
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .w(px(placed.w))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());

        for style in TOOLBAR_STYLES {
            let active = active_style == style;
            let color_key = active_color.clone();
            let pending_sel = pending.clone();
            let edit_hl = edit_id.clone();
            let icon = match style {
                HighlightStyle::Underline => IconName::Underline,
                _ => IconName::Highlighter,
            };
            pill = pill.child(
                pill_icon_btn_shell(
                    &format!("anno:style:{}", style.as_str()),
                    icon,
                    active,
                    true,
                    0.,
                    &p,
                )
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let color = color_key.clone();
                        match (&edit_hl, &pending_sel) {
                            (Some(id), _) => this.update_highlight_style(id, style, cx),
                            (None, Some(sel)) => this.create_highlight_from_pending(
                                sel.clone(),
                                &color,
                                style,
                                false,
                                window,
                                cx,
                            ),
                            _ => {}
                        }
                    }),
                ),
            );
        }

        let mut dots = h_flex()
            .flex_1()
            .min_w(px(0.))
            .justify_around()
            .items_center();
        let dot_size = if placed.w < PILL_W {
            metrics::ICON_INLINE
        } else {
            metrics::ICON_ROW
        };
        for spec in palette::colors() {
            let active = active_color == spec.key;
            let color_key = spec.key;
            let pending_sel = pending.clone();
            let edit_hl = edit_id.clone();
            let mut dot = div()
                .id(format!("anno:color:{color_key}"))
                .size(px(dot_size))
                .rounded_full()
                .bg(palette::dot(color_key))
                .cursor_pointer()
                .hover(|s| s.opacity(0.86));
            if active {
                dot = dot.border_2().border_color(p.text);
            }
            #[cfg(feature = "devtools")]
            {
                dot = dot
                    .relative()
                    .child(crate::devtools::named_rect_probe(&format!("anno:color:{color_key}")));
            }
            dots = dots.child(dot.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    match (&edit_hl, &pending_sel) {
                        (Some(id), _) => this.update_highlight_color(id, color_key, cx),
                        (None, Some(sel)) => this.create_highlight_from_pending(
                            sel.clone(),
                            color_key,
                            active_style,
                            false,
                            window,
                            cx,
                        ),
                        _ => {}
                    }
                }),
            ));
        }
        pill = pill.child(dots);

        // 划词轻译：在工具条右侧增加「译」按钮，展开气泡位于工具条下方同一浮层。
        let tr_pending = pending.clone();
        let tr_edit_id = edit_id.clone();
        let tr_hl = edit_id.as_ref().and_then(|id| {
            clip.item
                .as_ref()
                .and_then(|it| it.highlights.iter().find(|h| &h.id == id))
                .map(|h| (h.id.clone(), h.quote.clone(), h.start, h.end))
        });
        let tr_open = self.translation.sel.open;
        pill = pill.child(
            pill_icon_btn_shell("anno:translate", IconName::Languages, tr_open, true, 0., &p)
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let (quote, start, end, hl_id) = if let Some(sel) = &tr_pending {
                            (sel.quote.clone(), sel.start, sel.end, None)
                        } else if let Some((id, quote, start, end)) = &tr_hl {
                            (quote.clone(), *start, *end, Some(id.clone()))
                        } else {
                            return;
                        };
                        let context = this
                            .clip_reader
                            .as_ref()
                            .and_then(|c| c.markdown.as_deref())
                            .map(|md| super::super::selection_translate::selection_context(md, start, end))
                            .unwrap_or_default();
                        this.translation_open_selection(quote, context, hl_id, start, end, cx);
                    }),
                ),
        );

        // 写批注：创建选择立即落库并打开批注输入；已有标注则直接进入编辑。
        let pending_note = pending;
        let edit_note = edit_id.clone();
        let current_color = active_color;
        let current_style = active_style;
        let note_for_edit = note;
        pill = pill.child(
            pill_icon_btn_shell("anno:note", IconName::Pencil, false, true, 0., &p)
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        match (&edit_note, &pending_note) {
                            (Some(id), _) => {
                                let id = id.clone();
                                let note = note_for_edit.clone();
                                this.begin_annotation_note_edit(&id, note, window, cx);
                            }
                            (None, Some(sel)) => this.create_highlight_from_pending(
                                sel.clone(),
                                &current_color,
                                current_style,
                                true,
                                window,
                                cx,
                            ),
                            _ => {}
                        }
                    }),
                ),
        );

        if let Some(id) = edit_id {
            pill = pill.child(
                pill_icon_btn_shell("anno:delete", IconName::Trash, false, true, 0., &p)
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.delete_highlight(&id, cx);
                    })),
            );
        }
        Some(pill)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay::{SelectionBounds, selection_bounds};

    #[::core::prelude::v1::test]
    fn wrapped_utf8_uses_real_rows_and_extents_without_reflow() {
        // 换行点 3 的上游在第一行右端，下游在第二行左端。首末字光标都不在最外侧。
        let caret = |i, affinity| {
            let (x, y, h) = match (i, affinity) {
                (0, CaretAffinity::Downstream) => (480., 170., 26.),
                (3, CaretAffinity::Upstream) => (520., 170., 26.),
                (3, CaretAffinity::Downstream) => (210., 201., 31.),
                (7, CaretAffinity::Upstream) => (245., 201., 31.),
                _ => return None,
            };
            Some(Bounds::new(point(px(x), px(y)), size(px(1.), px(h))))
        };
        let lines = selection_bounds("甲😀", 0..7, caret);
        assert_eq!(lines.top, Some(170.));
        assert_eq!(lines.bottom, Some(232.));
        assert_eq!(lines.horizontal, Some((210., 520.)));
        let before = toolbar_rect(lines, Rect::new(100., 52., 800., 500.));
        assert_eq!(before.bottom(), 160.);
        assert_eq!(before.center().0, 365.);
        let after = toolbar_rect(
            selection_bounds("甲😀", 0..7, caret),
            Rect::new(100., 150., 800., 500.),
        );
        assert_eq!(after.y, 242.);
    }

    #[::core::prelude::v1::test]
    fn missing_endpoints_dock_and_all_floaters_stay_in_pane() {
        use crate::overlay_pos::pane_width;
        for inspector in [0., 177.25, 297., 340.] {
            let view = Rect::new(460., 60., pane_width(1040., 224., 236., inspector), 480.);
            for x in [0., 1040.] {
                let anchor = Rect::new(x, 80., 32., 25.);
                let top = toolbar_rect(
                    SelectionBounds {
                        top: None,
                        bottom: Some(520.),
                        horizontal: Some((x, x + 32.)),
                    },
                    view,
                );
                let bottom = toolbar_rect(
                    SelectionBounds {
                        top: Some(70.),
                        bottom: None,
                        horizontal: Some((x, x + 32.)),
                    },
                    view,
                );
                assert_eq!(top.y, view.y);
                assert_eq!(bottom.bottom(), view.bottom());
                for rect in [top, bottom] {
                    assert!(rect.x >= view.x && rect.right() <= view.right());
                }
                for card in [
                    layout::layout_annotation_peek(anchor, "笔记", view),
                    layout::layout_annotation_editor(anchor, view),
                ] {
                    assert!(card.placed.x >= view.x && card.placed.x + card.width <= view.right());
                }
            }
        }
    }
}
