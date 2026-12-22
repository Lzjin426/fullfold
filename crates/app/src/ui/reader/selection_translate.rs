//! 划词轻译气泡：挂在划词工具条正下方，可打断的 220ms 进 / 160ms 出展开收起。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use fullfold_core::translate::target_lang_label;

use crate::palette::{alpha_mul, RADIUS_CARD, RADIUS_CONTROL};
use crate::ui::widgets::*;
use crate::AppView;
use super::*;

/// 取选区周围语境（前后各约 120 字符，按字符边界截断）。
pub(crate) fn selection_context(markdown: &str, start: usize, end: usize) -> String {
    let start = start.min(markdown.len());
    let end = end.min(markdown.len()).max(start);
    let mut lo = start;
    let mut chars = 0usize;
    while lo > 0 && chars < 120 {
        let Some(prev) = markdown[..lo].char_indices().next_back() else {
            break;
        };
        lo = prev.0;
        chars += 1;
    }
    let mut hi = end;
    let mut chars = 0usize;
    while hi < markdown.len() && chars < 120 {
        let Some(next) = markdown[hi..].chars().next() else {
            break;
        };
        hi += next.len_utf8();
        chars += 1;
    }
    markdown[lo..hi].trim().to_string()
}

impl AppView {
    /// 渲染划词轻译气泡；未展开且退场动画结束返回 `None`。
    pub(crate) fn render_selection_translate(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = Instant::now();
        let progress = self.translation.sel.anim.value(now).clamp(0.0, 1.0);
        if !self.translation.sel.open && progress <= 0.001 {
            return None;
        }
        if self.space != crate::AppSpace::Clips
            || self.quiet_integration.quiet_dialog.is_some()
            || self.modal.dialog.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let p = self.palette;
        let s = crate::ui::settings_modal::SettingsStyle::for_palette(p.is_dark);
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != ReaderViewMode::Clean {
            return None;
        }
        let view = self.reader_view_rect();
        // 与划词工具条同一份锚定：选区真实行框 → 工具条矩形 → 气泡在正下方。
        let anchor = self
            .clip_reader
            .as_ref()
            .and_then(|clip| {
                let tv = clip.tv_state.as_ref()?;
                let state = tv.read(cx);
                let range = if let Some(sel) = &clip.pending_sel {
                    state
                        .selected_source_range()
                        .unwrap_or_else(|| clip.indent_map.to_display(sel.start..sel.end))
                } else if let Some(id) = &clip.active_hl_id {
                    let views = crate::ui::reader_pane::annotations::annotation_views(clip);
                    views.iter().find(|v| &v.id == id)?.display.clone()?
                } else {
                    return None;
                };
                let lines = crate::ui::reader_pane::annotations::overlay::selection_bounds(
                    clip.display_markdown.as_deref()?,
                    range,
                    |i, affinity| state.bounds_for_source_offset(i, affinity),
                );
                Some(crate::ui::reader_pane::annotations::toolbar::toolbar_rect(lines, view))
            })
            .unwrap_or_else(|| {
                crate::overlay_pos::Rect::new(
                    view.x + (view.w - 288.0) * 0.5,
                    view.y + 12.0,
                    288.0,
                    38.0,
                )
            });
        let bubble_w = 304.0f32.min(view.w - 24.0);
        let placed = crate::overlay_pos::clamp_into(
            (anchor.x, anchor.bottom() + 8.0),
            (bubble_w, 220.0),
            view,
        );
        let max_h = placed
            .max_height
            .unwrap_or_else(|| crate::overlay_pos::height_from(view, placed.y))
            .max(96.0);

        let sel = &self.translation.sel;
        let quote = sel.quote.clone();
        let loading = sel.loading;
        let error = sel.error.clone();
        let result = sel.result.clone();
        let lang = self.settings.translation.target_lang_code();
        let lang_label = target_lang_label(&lang);
        let has_result = result.is_some();
        let busy = loading;

        let mut card = v_flex()
            .id("rp:translate-bubble")
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y + (1.0 - progress) * 6.0))
            .w(px(bubble_w))
            .max_h(px(max_h))
            .overflow_y_scroll()
            .p(px(10.))
            .gap(px(6.))
            .rounded(px(RADIUS_CARD))
            .bg(p.raised)
            .shadow(popup_shadow(p.is_dark))
            .opacity(progress)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.translation_close_selection(window, cx);
            }));
        card = card.border_1();
        card = card.border_color(p.divider);

        // 顶行：目标语言标签 + 关闭按钮。
        card = card.child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(5.))
                        .child(icon_el(IconName::Languages, 12., p.accent))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child(crate::i18n::tf("译为 {lang}", &[("lang", lang_label.to_string())])),
                        ),
                )
                .child(
                    div()
                        .id("rp:tr-sel-close")
                        .size(px(20.))
                        .rounded(px(RADIUS_CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(p.hover))
                        .child(icon_el(IconName::X, 12., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.translation_close_selection(window, cx);
                        })),
                ),
        );

        // 原文片段：单行柔和省略。
        card = card.child(
            div()
                .w_full()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(p.text_tertiary)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(quote),
        );

        // 译文正文 / 载入 / 错误。
        if loading {
            card = card.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(IconName::RotateCw, 12., p.accent))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text_secondary)
                            .child(crate::i18n::t("正在翻译…")),
                    ),
            );
        } else if let Some(err) = error {
            card = card.child(
                div()
                    .w_full()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::tf("翻译失败：{err}", &[("err", err)])),
            );
        } else if let Some(res) = result {
            card = card.child(
                div()
                    .w_full()
                    .text_size(px(13.5))
                    .line_height(relative(1.55))
                    .text_color(p.text)
                    .child(res.translation.clone()),
            );
            if !res.terms.is_empty() {
                let mut terms = v_flex()
                    .w_full()
                    .gap(px(2.))
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(p.divider);
                for t in &res.terms {
                    terms = terms.child(
                        h_flex()
                            .gap(px(6.))
                            .text_size(px(11.5))
                            .line_height(relative(1.45))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_secondary)
                                    .flex_shrink_0()
                                    .child(t.term.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_color(p.text_tertiary)
                                    .child(t.gloss.clone()),
                            ),
                    );
                }
                card = card.child(terms);
            }
        }

        // 底部操作：复制译文 / 存为批注。
        let copy_hover = self.hover_value("rp:tr-sel-copy");
        let note_hover = self.hover_value("rp:tr-sel-note");
        card = card.child(
            h_flex()
                .w_full()
                .gap(px(6.))
                .pt(px(2.))
                .child(
                    text_button(&p, "rp:tr-sel-copy", TextButtonKind::Secondary, copy_hover)
                        .h(px(26.))
                        .px(px(10.))
                        .gap(px(4.))
                        .text_size(px(11.5))
                        .when(!has_result || busy, |d| d.opacity(0.45))
                        .child(icon_el(IconName::Copy, 12., p.text_secondary))
                        .child(crate::i18n::t("复制译文"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("rp:tr-sel-copy", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.translation.sel.result.is_some() {
                                this.translation_copy_selection(cx);
                            }
                        })),
                )
                .child(
                    text_button(&p, "rp:tr-sel-note", TextButtonKind::Secondary, note_hover)
                        .h(px(26.))
                        .px(px(10.))
                        .gap(px(4.))
                        .text_size(px(11.5))
                        .when(!has_result || busy, |d| d.opacity(0.45))
                        .child(icon_el(IconName::MessageSquareText, 12., p.text_secondary))
                        .child(crate::i18n::t("存为批注"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("rp:tr-sel-note", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            if this.translation.sel.result.is_some() {
                                this.translation_save_selection_as_note(window, cx);
                            }
                        })),
                ),
        );
        let _ = s;
        let _ = alpha_mul;
        Some(card.into_any_element())
    }
}
