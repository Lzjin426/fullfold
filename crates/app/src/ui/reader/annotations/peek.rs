//! 收拢态手边轻预览与手边输入气泡。

use crate::palette::Palette;

use super::super::*;
use super::{annotation_views, highlight_bounds};
use super::palette;

impl AppView {
    /// 收拢态手边轻预览：悬停约 300ms 后浮出，修改/删都在手边完成。
    pub(crate) fn render_annotation_peek(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != ReaderViewMode::Clean {
            return None;
        }
        if clip.annotations_open {
            return None;
        }
        let editing = clip.editing_hl.is_some();
        let id = if editing {
            None
        } else {
            clip.peek_hl_id.clone()
        }?;
        let views = annotation_views(clip);
        let view = views.iter().find(|v| v.id == id)?.clone();
        let display = view.display.clone()?;
        let tv = clip.tv_state.clone()?;
        let bounds = highlight_bounds(&tv, &display, cx)?;
        let anchor = crate::overlay_pos::Rect::new(
            bounds.left().as_f32(),
            bounds.top().as_f32(),
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
        );
        let view_rect = self.reader_view_rect();
        let article_id = clip.displayed_item_id().map(String::as_str).unwrap_or("");
        let (eff_note, is_draft) = self.stored_annotation_note(article_id, &view.id, &view.note);
        let note = eff_note.to_string();
        let layout = super::layout::layout_annotation_peek(anchor, &note, view_rect);
        let placed = layout.placed;
        let quote = view.quote.clone();
        let dot = palette::dot(&view.color);
        let id_hover = view.id.clone();
        let id_edit = view.id.clone();
        let id_del = view.id.clone();
        let card = v_flex()
            .id("anno:peek")
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .w(px(layout.width))
            .when_some(placed.max_height, |d, max_h| {
                d.max_h(px(max_h)).overflow_y_scroll()
            })
            .p(px(10.))
            .gap(px(6.))
            .rounded(px(10.))
            .bg(p.raised)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let mut hover_changed = false;
                if let Some(clip) = &mut this.clip_reader {
                    if *hovered {
                        if clip.hovered_hl_id.as_deref() != Some(id_hover.as_str()) {
                            clip.hovered_hl_id = Some(id_hover.clone());
                            hover_changed = true;
                        }
                        clip.peek_hl_id = Some(id_hover.clone());
                        clip.cancel_annotation_hover_wait();
                    } else {
                        if clip.hovered_hl_id.as_deref() == Some(id_hover.as_str()) {
                            clip.hovered_hl_id = None;
                            hover_changed = true;
                        }
                        if clip.peek_hl_id.as_deref() == Some(id_hover.as_str()) {
                            clip.peek_hl_id = None;
                        }
                        clip.cancel_annotation_hover_wait();
                    }
                }
                if hover_changed {
                    this.sync_clip_highlights(cx);
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(
                        div()
                            .w(px(2.))
                            .h(px(14.))
                            .rounded(px(1.))
                            .bg(dot)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .text_ellipsis()
                            .child(quote),
                    )
                    .when(is_draft, |d| d.child(super::drafts::draft_badge(&p))),
            )
            .child(
                div()
                    .id("anno:peek-body")
                    .max_h(px(super::layout::NOTE_BODY_MAX_H))
                    .overflow_y_scrollbar()
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(if note.trim().is_empty() { p.text_tertiary } else { p.text })
                    .child(if note.trim().is_empty() {
                        if is_draft {
                            super::drafts::draft_cleared_label().to_string()
                        } else {
                            crate::i18n::t("（纯标注，暂无批注文字）").to_string()
                        }
                    } else {
                        note
                    }),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(
                                div()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .rounded(px(3.))
                                    .bg(dot),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(style_label(view.style)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(
                                small_button("anno:peek-edit", crate::i18n::t("修改"), &p, false)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            let note = note_for_edit(&this, &id_edit);
                                            this.begin_annotation_note_edit(&id_edit, note, window, cx);
                                        }),
                                    ),
                            )
                            .child(
                                small_button("anno:peek-del", crate::i18n::t("删除"), &p, false)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.delete_highlight(&id_del, cx);
                                        }),
                                    ),
                            ),
                    ),
            );
        Some(card.into_any_element())
    }

    /// 收拢态手边输入气泡：修改/新建批注都在原句下方原地完成。
    pub(crate) fn render_annotation_hand_editor(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != ReaderViewMode::Clean {
            return None;
        }
        if clip.annotations_open {
            return None;
        }
        let (id, input, _) = clip.editing_hl.as_ref()?;
        let id = id.clone();
        let input = input.clone();
        let views = annotation_views(clip);
        let view = views.iter().find(|v| v.id == id)?.clone();
        let display = view.display.clone()?;
        let tv = clip.tv_state.clone()?;
        let bounds = highlight_bounds(&tv, &display, cx)?;
        let anchor = crate::overlay_pos::Rect::new(
            bounds.left().as_f32(),
            bounds.top().as_f32(),
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
        );
        let view_rect = self.reader_view_rect();
        let layout = super::layout::layout_annotation_editor(anchor, view_rect);
        let placed = layout.placed;
        let quote = view.quote.clone();
        let dot = palette::dot(&view.color);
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
                    .h(px(super::layout::HAND_EDITOR_TEXTAREA_H)),
            );
        Some(
            v_flex()
                .id("anno:hand-edit")
                .absolute()
                .left(px(placed.x))
                .top(px(placed.y))
                .w(px(layout.width))
                .when_some(placed.max_height, |d, max_h| {
                    d.max_h(px(max_h)).overflow_y_scroll()
                })
                .p(px(10.))
                .gap(px(7.))
                .rounded(px(11.))
                .bg(p.raised)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(
                            div()
                                .w(px(2.))
                                .h(px(14.))
                                .rounded(px(1.))
                                .bg(dot)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .text_ellipsis()
                                .child(quote),
                        ),
                )
                .child(shell)
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::tf(
                                    "{enter} 保存 · {shift_enter} 换行",
                                    &[
                                        ("enter", crate::ui::shortcuts::fixed_chord_label("enter")),
                                        (
                                            "shift_enter",
                                            crate::ui::shortcuts::fixed_chord_label("shift+enter"),
                                        ),
                                    ],
                                )),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .child(
                                    small_button("anno:hand-cancel", crate::i18n::t("取消"), &p, false)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.cancel_annotation_note_edit(cx);
                                            }),
                                        ),
                                )
                                .child(
                                    small_button("anno:hand-save", crate::i18n::t("保存"), &p, true)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.commit_active_annotation_note(cx);
                                            }),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn style_label(style: fullfold_core::highlight::HighlightStyle) -> &'static str {
    match style {
        fullfold_core::highlight::HighlightStyle::Highlight => crate::i18n::t("高亮"),
        fullfold_core::highlight::HighlightStyle::Underline => crate::i18n::t("横线"),
        fullfold_core::highlight::HighlightStyle::Wavy => crate::i18n::t("波浪"),
    }
}

pub(super) fn note_for_edit(this: &AppView, hl_id: &str) -> String {
    this.clip_reader
        .as_ref()
        .and_then(|clip| clip.item.as_ref())
        .and_then(|item| {
            item.highlights
                .iter()
                .find(|hl| hl.id == hl_id)
                .map(|hl| hl.note.clone())
        })
        .unwrap_or_default()
}

pub(super) fn small_button(
    id: impl Into<String>,
    label: &str,
    p: &Palette,
    primary: bool,
) -> Stateful<Div> {
    let bg = if primary { p.text } else { transparent() };
    let fg = if primary { p.canvas } else { p.text_secondary };
    div()
        .id(id.into())
        .h(px(24.))
        .px(px(9.))
        .rounded(px(crate::palette::RADIUS_CHIP))
        .bg(bg)
        .border_1()
        .border_color(if primary { p.text } else { p.border })
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .hover(|s| {
            if primary {
                s.opacity(0.9)
            } else {
                s.bg(p.hover).text_color(p.text)
            }
        })
        .child(label.to_string())
}
