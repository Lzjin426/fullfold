//! 单行极清悬浮工具条：新建与点击已有标注共用同一条胶囊。
//!
//! 从左到右固定为：3 种样式 · 8 色点 · 加/改批注 · 复制 ·（编辑态）删除。
//! 绝不展开成多层大盒子；批注输入在右侧边注卡或手边轻气泡里完成。

use fullfold_core::highlight::HighlightStyle;

use crate::palette::Palette;

use super::*;
use crate::ui::reader_pane::annotations::layout::MARGIN_CARD_GAP;

/// 胶囊期望宽度（用于安全区定位；实际内容同宽，绝不折行）。
const PILL_W: f32 = 404.0;
const PILL_H: f32 = 36.0;

fn glyph_letter_a(p: &Palette) -> Div {
    div()
        .text_size(px(10.5))
        .line_height(relative(1.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .child("A")
}

fn style_glyph(style: HighlightStyle, color: &str, p: &Palette) -> AnyElement {
    let shell = div()
        .relative()
        .w(px(16.))
        .h(px(16.))
        .flex()
        .items_center()
        .justify_center();
    let line_color = palette::line(color, p.is_dark);
    match style {
        HighlightStyle::Highlight => shell
            .rounded(px(4.))
            .bg(palette::background(color, p.is_dark))
            .child(glyph_letter_a(p))
            .into_any_element(),
        HighlightStyle::Underline => shell
            .child(glyph_letter_a(p))
            .child(
                div()
                    .absolute()
                    .bottom(px(1.))
                    .w(px(12.))
                    .h(px(1.8))
                    .rounded(px(0.9))
                    .bg(line_color),
            )
            .into_any_element(),
        HighlightStyle::Wavy => shell
            .child(glyph_letter_a(p))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let width = (bounds.size.width - px(2.)).max(px(1.));
                        window.paint_underline(
                            point(bounds.origin.x + px(1.), bounds.origin.y + px(1.)),
                            width,
                            &UnderlineStyle {
                                thickness: px(1.5),
                                color: Some(line_color),
                                wavy: true,
                            },
                        );
                    },
                )
                .absolute()
                .bottom(px(0.5))
                .left(px(2.))
                .w(px(12.))
                .h(px(5.)),
            )
            .into_any_element(),
    }
}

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
        let pending = clip.pending_sel.clone();
        let edit_id = clip
            .active_hl_id
            .clone()
            .filter(|_| clip.active_hl_pill_open);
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
        let quote = edit_view
            .as_ref()
            .map(|view| view.quote.clone())
            .or_else(|| pending.as_ref().map(|sel| sel.quote.clone()))
            .unwrap_or_default();
        let tv = clip.tv_state.clone();
        let display_range = edit_view.as_ref().and_then(|view| view.display.clone());
        let reader_left = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0) + self.collection.content_w
        };
        let fallback_x = reader_left + ((self.viewport_w - reader_left) * 0.5).max(120.0);
        let fallback = point(px(fallback_x), px(150.0));
        let anchor = if pending.is_some() {
            clip.sel_popover_pos
                .unwrap_or_else(|| point(px(fallback_x), px(150.0)))
        } else if let Some(stored) = clip.active_hl_pill_anchor {
            stored
        } else {
            popover_anchor_point(tv.as_ref(), display_range.as_ref(), fallback, cx)
        };
        let view = crate::overlay_pos::Rect::new(
            reader_left,
            52.0,
            (self.viewport_w - reader_left).max(1.0),
            (self.viewport_h - 52.0 - 72.0).max(90.0),
        );
        let placed = crate::overlay_pos::place(
            crate::overlay_pos::Rect::new(anchor.x.as_f32(), anchor.y.as_f32(), 0.0, 20.0),
            (PILL_W, PILL_H),
            view,
            crate::overlay_pos::Side::Top,
        );

        let mut pill = h_flex()
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .h(px(PILL_H))
            .w(px(PILL_W))
            .px(px(7.))
            .gap(px(3.))
            .rounded(px(crate::palette::RADIUS_TROUGH))
            .bg(p.raised)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());

        for style in HighlightStyle::ALL {
            let active = active_style == style;
            let color_key = active_color.clone();
            let pending_sel = pending.clone();
            let edit_hl = edit_id.clone();
            pill = pill.child(
                div()
                    .id(format!(
                        "anno:style:{}",
                        style.as_str()
                    ))
                    .w(px(25.))
                    .h(px(25.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(palette::control_bg(&p, active, false))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(style_glyph(style, &color_key, &p))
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

        pill = pill.child(
            div()
                .w(px(1.))
                .h(px(15.))
                .rounded(px(1.))
                .bg(p.divider)
                .mx(px(2.)),
        );

        let mut dots = h_flex().gap(px(4.)).items_center().px(px(2.));
        for spec in palette::colors() {
            let active = active_color == spec.key;
            let color_key = spec.key;
            let pending_sel = pending.clone();
            let edit_hl = edit_id.clone();
            let mut dot = div()
                .id(format!("anno:color:{color_key}"))
                .w(px(14.))
                .h(px(14.))
                .rounded(px(7.))
                .bg(palette::dot(color_key))
                .cursor_pointer()
                .hover(|s| s.opacity(0.86));
            if active {
                dot = dot.border_2().border_color(p.text);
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
        pill = pill.child(
            div()
                .w(px(1.))
                .h(px(15.))
                .rounded(px(1.))
                .bg(p.divider)
                .mx(px(2.)),
        );

        // 加/改批注：创建选择立即落库，然后打开同行边注卡（宽屏）或手边气泡（收拢）。
        let note_label = if note.trim().is_empty() {
            crate::i18n::t("加批注")
        } else {
            crate::i18n::t("改批注")
        };
        let pending_note = pending.clone();
        let edit_note = edit_id.clone();
        let current_color = active_color.clone();
        let current_style = active_style;
        let note_for_edit = note.clone();
        pill = pill.child(
            text_action("anno:note", note_label, &p, false).on_mouse_down(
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

        let copy_quote = quote.clone();
        let copy_edit_id = edit_id.clone();
        let copy_pending = pending.clone();
        let pending_copy = pending.is_some();
        pill = pill.child(
            text_action("anno:copy", crate::i18n::t("复制"), &p, false).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if !copy_quote.trim().is_empty() {
                        let lib_root = this.current_library_root();
                        let live = this.active_editing_note_snapshot(cx);
                        let live_ref = live.as_ref().map(|(id, t)| (id.as_str(), t.as_str()));
                        let (payload, notice) = if let Some(ref hid) = copy_edit_id {
                            if let Some(item) =
                                this.clip_reader.as_ref().and_then(|c| c.item.as_ref())
                            {
                                if let Some(hl) = item.highlights.iter().find(|h| &h.id == hid) {
                                    let (eff, is_draft) = this
                                        .annotation_drafts
                                        .resolve_with_live(&lib_root, &item.id, hl, live_ref);
                                    let (text, dc) =
                                        super::drafts::format_single_highlight_copy(&copy_quote, eff, is_draft);
                                    let msg = if dc > 0 {
                                        super::drafts::copy_annotations_notice(1, dc)
                                    } else {
                                        crate::i18n::t("已复制选中文本").into()
                                    };
                                    (text, msg)
                                } else {
                                    (copy_quote.clone(), crate::i18n::t("已复制选中文本").into())
                                }
                            } else {
                                (copy_quote.clone(), crate::i18n::t("已复制选中文本").into())
                            }
                        } else if let (Some(sel), Some(item)) = (
                            copy_pending.as_ref(),
                            this.clip_reader.as_ref().and_then(|c| c.item.as_ref()),
                        ) {
                            let (text, dc) = super::drafts::format_scoped_selection_copy(
                                &copy_quote,
                                sel.start..sel.end,
                                &item.highlights,
                                |hl| {
                                    this.annotation_drafts
                                        .resolve_with_live(&lib_root, &item.id, hl, live_ref)
                                },
                            );
                            let msg = if dc > 0 {
                                crate::i18n::tf("已复制选中文字，含 {m} 条草稿", &[("m", dc.to_string())])
                            } else {
                                crate::i18n::t("已复制选中文本").into()
                            };
                            (text, msg)
                        } else {
                            (copy_quote.clone(), crate::i18n::t("已复制选中文本").into())
                        };
                        cx.write_to_clipboard(ClipboardItem::new_string(payload));
                        this.show_notice(notice);
                    }
                    if pending_copy || this.clip_reader.is_some() {
                        this.close_annotation_popover(cx);
                    }
                }),
            ),
        );

        if let Some(id) = edit_id {
            let delete_id = id.clone();
            pill = pill.child(
                text_action("anno:delete", crate::i18n::t("删除"), &p, true)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.delete_highlight(&delete_id, cx);
                        }),
                    ),
            );
        }

        // 让最右缘的快捷动作在极窄窗口里仍与卡片保持同样克制呼吸。
        pill = pill.child(div().w(px(MARGIN_CARD_GAP / 2.0)));
        Some(pill)
    }
}

fn text_action(key: &str, label: &str, p: &Palette, danger: bool) -> Stateful<Div> {
    let ink = if danger { p.danger } else { p.text_secondary };
    let hover_ink = if danger { p.danger } else { p.text };
    div()
        .id(key.to_string())
        .h(px(25.))
        .px(px(7.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink)
        .hover(|s| s.bg(p.hover).text_color(hover_ink))
        .child(label.to_string())
}
