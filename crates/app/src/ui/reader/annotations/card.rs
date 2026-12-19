//! 阅读标注卡的统一渲染：右侧标注抽屉（窄屏、宽屏与网页快照共用）。
//!
//! 对齐样例：引文左侧 2px 色条、完整换行；批注正文常显；底部操作行常显
//! （8 色改色、复制、定位、编辑、删除）；编辑态为轻量自适应输入 + 色点 +
//! 保存 / 取消 / 删除，草稿仍由 `drafts.rs` 按库 / 文章 / 标注隔离保存。

use crate::palette::{mix, Palette};
use gpui_kit::component::scroll::ScrollableElement;

use super::drafts;
use super::layout::NOTE_BODY_MAX_H;
use super::*;

/// 操作行内图标按钮统一形态（22×22 轻底）。
fn action_icon_style(id: String, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(22.))
        .h(px(22.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
}

impl AppView {
    /// 操作行左侧 8 色改色圆点：全部沿用共享色表（含旧数据的红 / 橙 / 灰等色）。
    fn annotation_card_color_dots(
        &mut self,
        hl_id: &str,
        color: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let mut out = Vec::with_capacity(palette::colors().len());
        for spec in palette::colors() {
            let selected = color == spec.key;
            let hid = hl_id.to_string();
            let key = spec.key;
            let dot = div()
                .id(format!("anno:card-recolor:{hid}:{key}"))
                .w(px(14.))
                .h(px(22.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.update_highlight_color(&hid, key, cx);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(if selected { 10. } else { 8. }))
                        .h(px(if selected { 10. } else { 8. }))
                        .rounded(px(if selected { 5. } else { 4. }))
                        .when(selected, |d| d.border_1().border_color(p.text))
                        .bg(palette::dot(key)),
                );
            out.push(dot.into_any_element());
        }
        out
    }

    fn card_action_icon(
        &mut self,
        id: String,
        icon: IconName,
        tint: Hsla,
        cx: &mut Context<Self>,
        on_press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.palette;
        action_icon_style(id, &p)
            .child(icon_el(icon, 12., tint))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    on_press(this, window, cx);
                }),
            )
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
        let highlighted = active || hovered || editing;
        let border = if highlighted {
            mix(p.border, dot, 0.30)
        } else {
            alpha_mul(p.border, 0.65)
        };
        let dots = self.annotation_card_color_dots(&view.id, &view.color, cx);

        let mut card = v_flex()
            .id(format!("anno:card:{}", view.id))
            .relative()
            .w_full()
            .px(px(12.))
            .py(px(12.))
            .gap(px(0.))
            .rounded(px(11.))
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
        if highlighted {
            card = card.shadow(pill_shadow(is_dark));
        }

        // 引文：左侧 2px 色竖条 + 完整换行（不再单行/两行截断）。
        card = card.child(
            div()
                .relative()
                .w_full()
                .pl(px(10.))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(2.))
                        .bottom(px(2.))
                        .w(px(2.))
                        .rounded(px(2.))
                        .bg(dot),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(12.))
                        .line_height(relative(1.55))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(p.text_secondary)
                        .child(view.quote.clone()),
                ),
        );

        if editing {
            if let Some(input) = editing_input {
                card = card
                    .child(
                        div()
                            .w_full()
                            .mt(px(7.))
                            .child(Textarea::new(&input).appearance(false)),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .mt(px(6.))
                            .h(px(24.))
                            .gap(px(1.))
                            .items_center()
                            .children(dots)
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id(format!("anno:card-save:{}", view.id))
                                    .h(px(24.))
                                    .px(px(6.))
                                    .rounded(px(crate::palette::RADIUS_CHIP))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.accent)
                                    .hover(|s| s.bg(p.hover))
                                    .child(crate::i18n::t("保存"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.commit_active_annotation_note(cx);
                                        }),
                                    ),
                            )
                            .child(
                                action_icon_style(
                                    format!("anno:card-cancel:{}", view.id),
                                    &p,
                                )
                                .child(icon_el(IconName::X, 12., p.text_tertiary))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.cancel_annotation_note_edit(cx);
                                    }),
                                ),
                            )
                            .child(
                                action_icon_style(format!("anno:card-del:{}", view.id), &p)
                                    .child(icon_el(IconName::Trash, 12., p.text_tertiary))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener({
                                            let id_del = view.id.clone();
                                            move |this, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.delete_highlight(&id_del, cx);
                                            }
                                        }),
                                    ),
                            ),
                    );
            }
        } else {
            let cleared = note.trim().is_empty();
            if !cleared || is_draft {
                let text = if is_draft {
                    if cleared {
                        drafts::draft_cleared_label().to_string()
                    } else {
                        crate::i18n::tf("草稿 · {0}", &[("0", note.clone())])
                    }
                } else {
                    note.clone()
                };
                card = card.child(
                    div()
                        .id(format!("anno:card-body:{}", view.id))
                        .w_full()
                        .mt(px(8.))
                        .flex_1()
                        .min_h(px(0.))
                        .max_h(px(NOTE_BODY_MAX_H))
                        .overflow_y_scrollbar()
                        .text_size(px(13.))
                        .line_height(relative(1.65))
                        .text_color(if cleared { p.text_tertiary } else { p.text })
                        .child(text),
                );
            }
            if unanchored {
                card = card.child(
                    div()
                        .mt(px(4.))
                        .text_size(px(10.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("仅网页快照")),
                );
            }
            // 操作行常显：8 色色点 + 复制 + 定位（按需）+ 编辑 + 删除。
            let mut bar = h_flex()
                .id(format!("anno:card-actions:{}", view.id))
                .w_full()
                .mt(px(8.))
                .h(px(24.))
                .gap(px(1.))
                .items_center()
                .children(dots)
                .child(div().flex_1());
            let id_copy = view.id.clone();
            bar = bar.child(self.card_action_icon(
                format!("anno:card-copy:{}", view.id),
                IconName::Copy,
                p.text_tertiary,
                cx,
                move |this, _window, cx| {
                    this.copy_annotation_highlight(&id_copy, cx);
                },
            ));
            if show_locate {
                let id_locate = view.id.clone();
                let step_to_snapshot = unanchored;
                bar = bar.child(self.card_action_icon(
                    format!("anno:card-locate:{}", view.id),
                    IconName::LocateFixed,
                    p.text_tertiary,
                    cx,
                    move |this, _window, cx| {
                        if step_to_snapshot {
                            this.set_reader_view_mode(ReaderViewMode::Snapshot, cx);
                        }
                        this.reveal_highlight(&id_locate, cx);
                    },
                ));
            }
            let id_edit = view.id.clone();
            let note_seed = note_for_edit.clone();
            bar = bar.child(self.card_action_icon(
                format!("anno:card-edit:{}", view.id),
                IconName::Pencil,
                p.text_tertiary,
                cx,
                move |this, window, cx| {
                    this.begin_annotation_note_edit(&id_edit, note_seed.clone(), window, cx);
                },
            ));
            let id_del = view.id.clone();
            bar = bar.child(self.card_action_icon(
                format!("anno:card-del:{}", view.id),
                IconName::Trash,
                p.text_tertiary,
                cx,
                move |this, _window, cx| {
                    this.delete_highlight(&id_del, cx);
                },
            ));
            card = card.child(bar);
        }

        card
    }
}
