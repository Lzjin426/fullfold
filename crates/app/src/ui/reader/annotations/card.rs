//! 阅读边注卡的统一渲染：宽屏随文边注、窄屏抽屉与网页快照侧栏共用同一张卡。
//!
//! 卡片保持安静：引文与批注正文常显，改色/编辑/复制/删除只在悬停、激活或按需
//! 展开八色板时出现，不再常驻八色点，也不叠加重复的编辑/删除入口。

use crate::palette::Palette;

use super::drafts;
use super::peek::small_button;
use super::*;
use crate::ui::reader_pane::annotations::layout::MARGIN_NOTE_W;

/// 按需展开的八色板行高（含与上方内容的间距），供边注布局同步预留避免重叠。
pub(crate) const CARD_PALETTE_EXTRA_H: f32 = 22.0;

fn action_icon_style(id: String, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(18.))
        .h(px(18.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
}

impl AppView {
    fn annotation_locate_button(
        &mut self,
        hl_id: &str,
        step_to_snapshot: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let id_click = hl_id.to_string();
        div()
            .id(format!("anno:card-locate:{hl_id}"))
            .h(px(20.))
            .px(px(4.))
            .rounded(px(crate::palette::RADIUS_CHIP))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(10.5))
            .text_color(p.text_tertiary)
            .hover(|s| s.bg(p.hover).text_color(p.text))
            .child(crate::i18n::t("定位"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if step_to_snapshot {
                        this.set_reader_view_mode(ReaderViewMode::Snapshot, cx);
                    }
                    this.reveal_highlight(&id_click, cx);
                }),
            )
    }

    fn annotation_card_actions(
        &mut self,
        hl_id: &str,
        color: &str,
        note: &str,
        palette_open: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let mut out = Vec::with_capacity(4);

        let id_color = hl_id.to_string();
        let dot_color = palette::dot(color);
        out.push(
            action_icon_style(format!("anno:card-color:{hl_id}"), &p)
                .child(
                    div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded(px(5.))
                        .bg(dot_color)
                        .when(palette_open, |d| d.border_1().border_color(p.text)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(clip) = &mut this.clip_reader {
                            let same = clip.anno_palette_id.as_deref() == Some(id_color.as_str());
                            clip.active_hl_id = Some(id_color.clone());
                            clip.active_hl_pill_open = false;
                            clip.anno_palette_id = if same { None } else { Some(id_color.clone()) };
                            clip.peek_hl_id = None;
                        }
                        this.sync_clip_highlights(cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );

        let id_edit = hl_id.to_string();
        let note_for_edit = note.to_string();
        out.push(
            action_icon_style(format!("anno:card-edit:{hl_id}"), &p)
                .child(icon_el(IconName::Pencil, 11.5, p.text_tertiary))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.begin_annotation_note_edit(&id_edit, note_for_edit.clone(), window, cx);
                    }),
                )
                .into_any_element(),
        );

        let id_copy = hl_id.to_string();
        out.push(
            action_icon_style(format!("anno:card-copy:{hl_id}"), &p)
                .child(icon_el(IconName::Copy, 11.5, p.text_tertiary))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.copy_annotation_highlight(&id_copy, cx);
                    }),
                )
                .into_any_element(),
        );

        let id_del = hl_id.to_string();
        out.push(
            action_icon_style(format!("anno:card-del:{hl_id}"), &p)
                .child(icon_el(IconName::X, 11.5, p.text_tertiary))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.delete_highlight(&id_del, cx);
                    }),
                )
                .into_any_element(),
        );
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_annotation_card(
        &mut self,
        view: AnnotationView,
        editing: bool,
        is_draft: bool,
        active: bool,
        hovered: bool,
        unanchored: bool,
        show_locate: bool,
        palette_open: bool,
        height: f32,
        max_card_h: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let is_dark = p.is_dark;
        let hl_id = view.id.clone();
        let note = view.note.clone();
        let note_for_edit = note.clone();
        let editing_input = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.editing_hl.as_ref().map(|(_, input, _)| input.clone()));
        let dot = palette::dot(&view.color);
        let border = if active {
            transparent()
        } else {
            alpha_mul(p.border, 0.65)
        };

        let show_actions = !editing && (active || hovered || palette_open);
        let mut action_buttons = if show_actions {
            self.annotation_card_actions(
                &view.id,
                &view.color,
                &note_for_edit,
                palette_open,
                cx,
            )
        } else {
            Vec::new()
        };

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
                    .child(view.quote.clone()),
            );
        if is_draft {
            quote_row = quote_row.child(drafts::draft_badge(&p));
        }
        if !unanchored && !action_buttons.is_empty() {
            quote_row = quote_row.child(
                h_flex()
                    .gap(px(2.))
                    .items_center()
                    .flex_shrink_0()
                    .children(std::mem::take(&mut action_buttons)),
            );
        }

        let mut card = v_flex()
            .id(format!("anno:card:{}", view.id))
            .w(px(MARGIN_NOTE_W))
            .when(!editing, |d| {
                d.min_h(px(height.min(max_card_h))).max_h(px(max_card_h))
            })
            .when(editing, |d| d.pb(px(10.)))
            .p(px(9.))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_CHIP + 2.0))
            .bg(p.raised)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .occlude()
            .cursor_pointer()
            .on_hover(cx.listener({
                let hl_id_hover = hl_id.clone();
                move |this, is_hovered: &bool, _, cx| {
                    this.set_annotation_hover(
                        if *is_hovered {
                            Some(hl_id_hover.clone())
                        } else {
                            None
                        },
                        cx,
                    );
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let hl_id_click = hl_id.clone();
                    move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if this.clip_reader.as_ref().is_some_and(|clip| {
                            matches!(&clip.editing_hl, Some((eid, _, _)) if eid == &hl_id_click)
                        }) {
                            return;
                        }
                        if let Some(clip) = &mut this.clip_reader {
                            clip.active_hl_id = Some(hl_id_click.clone());
                            clip.active_hl_pill_open = false;
                            clip.anno_palette_id = None;
                            clip.peek_hl_id = None;
                        }
                        this.sync_clip_highlights(cx);
                        cx.notify();
                    }
                }),
            );
        if active {
            card = card.shadow(pill_shadow(is_dark));
        }
        card = card.child(quote_row);

        if palette_open && !editing {
            let mut palette_row = h_flex().w_full().gap(px(6.)).items_center().px(px(2.));
            for spec in palette::colors() {
                let selected = view.color == spec.key;
                let hid = view.id.clone();
                let active_key = spec.key;
                let mut dot = div()
                    .id(format!("anno:card-recolor:{hid}:{active_key}"))
                    .w(px(14.))
                    .h(px(14.))
                    .rounded(px(7.))
                    .bg(palette::dot(active_key))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.86));
                if selected {
                    dot = dot.border_2().border_color(p.text);
                }
                palette_row = palette_row.child(dot.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.update_highlight_color(&hid, active_key, cx);
                        if let Some(clip) = &mut this.clip_reader {
                            clip.anno_palette_id = None;
                        }
                        cx.notify();
                    }),
                ));
            }
            card = card.child(palette_row);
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
                    .child(Textarea::new(&input).appearance(false).h(px(58.)));
                card = card.child(shell).child(
                    h_flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            small_button(
                                format!("anno:card-cancel:{}", view.id),
                                crate::i18n::t("取消"),
                                &p,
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
                                &p,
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
        } else if !note.trim().is_empty() || is_draft {
            let cleared = note.trim().is_empty();
            card = card.child(
                div()
                    .id(format!("anno:card-body:{}", view.id))
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scrollbar()
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(if cleared { p.text_tertiary } else { p.text })
                    .child(if cleared {
                        drafts::draft_cleared_label().to_string()
                    } else {
                        note.clone()
                    }),
            );
        }

        if !unanchored && show_locate && !editing {
            card = card.child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .child(self.annotation_locate_button(&view.id, false, cx)),
            );
        }

        if unanchored && !editing {
            let can_locate = self
                .clip_reader
                .as_ref()
                .is_some_and(|clip| clip.snapshot.is_some());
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
                footer = footer.child(self.annotation_locate_button(&view.id, true, cx));
            }
            footer = footer.children(action_buttons);
            card = card.child(footer);
        }

        card
    }
}
