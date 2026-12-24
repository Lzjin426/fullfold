//! 阅读器内嵌云同步冲突卡与 10 秒撤销条（M3c）。
//!
//! 卡片与正文列共用 `render_article_body` 计算出的左右内边距，逐处展示
//! core `word_diff` 派生的词级差异；解决动作只派发本地 bg 任务，不直接联网。

use super::*;
use crate::palette::{
    alpha_mul, cloud_card_bg, cloud_mark_ours, cloud_mark_theirs, cloud_notice_bg, cloud_signal_bg,
    mix, warning_fg, RADIUS_BUTTON, RADIUS_CARD, RADIUS_CONTROL, RADIUS_TOAST,
};
use crate::palette::Palette;
use crate::state::cloud_sync::{
    cloud_now_ms, conflict_changes, conflict_for_item, conflict_heading, conflict_receipt_message,
    conflict_subtitle, format_clock_hhmm, open_conflict_count_for_item, undo_remaining_secs,
    ConflictChangeView, DiffPassage,
};
use crate::ui::tooltip::{with_icon_tip, TipPlacement};
use crate::ui::widgets::{with_hairline_border, with_hairline_border_stateful};
use fullfold_core::sync::{ConflictChoice, ConflictDetail, ConflictRecordDraft};

#[path = "cloud_conflict_parts.rs"]
mod parts;
use parts::{choice_button, passage_block};

/// 切文章时清掉当前文章的冲突卡详情与动画，不跨文章残留。
impl AppView {
    pub(crate) fn reset_reader_cloud_conflict_ui(
        &mut self,
        _id: &ItemId,
        _cx: &mut Context<Self>,
    ) {
        self.cloud_sync.conflict_detail = None;
        self.cloud_sync.conflict_detail_for = None;
        self.cloud_sync.conflict_detail_loading = false;
        self.cloud_sync.conflict_diff_expanded = false;
        self.cloud_sync.conflict_diff_anim.jump(0.0);
        self.cloud_sync.conflict_diff_anim_running = false;
        self.cloud_sync.conflict_exit_detail = None;
        self.cloud_sync.conflict_exit_anim.jump(0.0);
        self.cloud_sync.clear_conflict_undo();
        self.cloud_sync.undo_tick_gen = self.cloud_sync.undo_tick_gen.wrapping_add(1).max(1);
        if self.cloud_sync.history_open {
            self.cloud_sync.history_open = false;
            self.cloud_sync.history_focus_pending = false;
            self.cloud_sync.history_return_reader = false;
            self.cloud_sync.history_previews.clear();
            self.window_controls.cloud_sync_ui.history_open = false;
        }
    }
}

fn local_device_name() -> String {
    let name = crate::bg::cloud_sync::default_device_name(crate::edition::current());
    if name.trim().is_empty() {
        "这台设备".to_string()
    } else {
        name
    }
}

fn measure_text_width(window: &Window, text: &str, font_px: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut style = TextStyle::default();
    style.font_size = px(font_px).into();
    style.line_height = relative(1.65);
    window
        .text_system()
        .shape_line(
            SharedString::from(text.to_string()),
            px(font_px),
            &[style.to_run(text.len())],
            None,
        )
        .width
        .as_f32()
}

fn wrapped_text_height(window: &Window, text: &str, width: f32, font_px: f32, line_h: f32) -> f32 {
    let usable = width.max(24.0);
    let mut lines = 0usize;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            lines += 1;
            continue;
        }
        let measured = measure_text_width(window, line, font_px);
        lines += ((measured / usable).ceil() as usize).max(1);
    }
    lines.max(1) as f32 * font_px * line_h
}

fn estimate_diff_height(
    window: &Window,
    inner_w: f32,
    changes: &[ConflictChangeView],
    very_narrow: bool,
) -> f32 {
    let passage_outer = inner_w - 24.0 - 2.0;
    let passage_inner = if very_narrow {
        (passage_outer - 24.0).max(40.0)
    } else {
        ((passage_outer * 0.5) - 24.0).max(40.0)
    };
    let passage_h = |passage: &DiffPassage| {
        wrapped_text_height(window, &passage.text, passage_inner, 13.0, 1.65) + 21.0 + 18.0 + 8.0
    };
    let mut height = 0.0;
    for change in changes {
        if change.title.is_some() {
            height += 12.0 + 14.0 + 6.0 + 6.0;
        }
        let ours = passage_h(&change.ours);
        let theirs = passage_h(&change.theirs);
        height += if very_narrow { ours + theirs + 1.0 } else { ours.max(theirs) } + 2.0;
    }
    height + 4.0
}

fn estimate_card_height(
    window: &Window,
    content_w: f32,
    changes: &[ConflictChangeView],
    narrow: bool,
    very_narrow: bool,
    show_diff: bool,
) -> f32 {
    let inner = (content_w - 24.0).max(120.0);
    let header_h = if narrow { 78.0 } else { 54.0 };
    let diff_h = if show_diff {
        estimate_diff_height(window, inner, changes, very_narrow) + 12.0
    } else {
        0.0
    };
    (24.0 + header_h + diff_h) * 1.18 + 24.0
}

impl AppView {
    /// 渲染当前文章顶部的冲突卡；无匹配冲突或详情未就绪时不占高度。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_reader_cloud_conflict_slot(
        &mut self,
        window: &mut Window,
        item: &Item,
        pane_w: f32,
        _max_w: f32,
        _side_pad: f32,
        _compact: bool,
        _pane_x0: f32,
        pad_l: f32,
        pad_r: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let content_w = (pane_w - pad_l - pad_r).max(160.0);
        let now = web_time::Instant::now();
        let exit_detail = self
            .cloud_sync
            .conflict_exit_detail
            .clone()
            .filter(|detail| detail.record.item_id == item.id);
        let open = conflict_for_item(&self.cloud_sync.open_conflicts, &item.id).cloned();

        let (detail, exiting) = if let Some(detail) = exit_detail {
            let progress = self.cloud_sync.conflict_exit_anim.value(now).clamp(0.0, 1.0);
            if progress <= 0.001 {
                return None;
            }
            (detail, Some(progress))
        } else {
            let Some(open) = open else {
                return None;
            };
            let detail_matches = self
                .cloud_sync
                .conflict_detail
                .as_ref()
                .is_some_and(|detail| detail.record.id == open.id && detail.open);
            if !detail_matches {
                if self.cloud_sync.conflict_detail_for.as_deref() != Some(open.id.as_str()) {
                    self.cloud_sync_ensure_conflict_detail(open.id.clone());
                    return None;
                }
                if self.cloud_sync.conflict_detail_loading {
                    return None;
                }
                if let Some(error) = self.cloud_sync.last_conflict_error.clone() {
                    return Some(self.render_conflict_detail_error(
                        item,
                        content_w,
                        pad_l,
                        pad_r,
                        &open,
                        error,
                        cx,
                    ));
                }
                return None;
            }
            (self.cloud_sync.conflict_detail.clone()?, None)
        };

        let open_count = open_conflict_count_for_item(&self.cloud_sync.open_conflicts, &item.id);
        let extra = open_count.saturating_sub(1);
        let narrow = content_w < 643.0;
        let very_narrow = content_w < 510.0;
        let diff_progress = self
            .cloud_sync
            .conflict_diff_anim
            .value(now)
            .clamp(0.0, 1.0);
        let diff_expanded = self.cloud_sync.conflict_diff_expanded;
        let show_diff = diff_expanded || diff_progress > 0.001;
        let changes = conflict_changes(&detail.record);
        let busy = self.cloud_sync.conflict_resolving.is_some();
        let error = if exiting.is_none() {
            self.cloud_sync.last_conflict_error.clone()
        } else {
            None
        };

        let card = self.render_conflict_card(
            window,
            &detail.record,
            &changes,
            content_w,
            narrow,
            very_narrow,
            extra,
            busy,
            error.as_deref(),
            diff_progress,
            diff_expanded,
            show_diff,
            cx,
        );

        let top_pad = if narrow { 14.0 } else { 22.0 };
        if let Some(progress) = exiting {
            let estimated = estimate_card_height(
                window,
                content_w,
                &changes,
                narrow,
                very_narrow,
                show_diff,
            );
            let max_h = (estimated * progress).max(0.0);
            Some(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(pad_l))
                    .pr(px(pad_r))
                    .pt(px(top_pad * progress))
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .max_h(px(max_h))
                            .opacity(progress)
                            .overflow_hidden()
                            .child(card),
                    ),
            )
        } else {
            Some(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(pad_l))
                    .pr(px(pad_r))
                    .pt(px(top_pad))
                    .child(card),
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_conflict_card(
        &self,
        window: &mut Window,
        record: &ConflictRecordDraft,
        changes: &[ConflictChangeView],
        content_w: f32,
        narrow: bool,
        very_narrow: bool,
        extra: usize,
        busy: bool,
        error: Option<&str>,
        diff_progress: f32,
        diff_expanded: bool,
        show_diff: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let now_ms = cloud_now_ms();
        let active = self.active_tip();
        let mut subtitle = conflict_subtitle(record, now_ms);
        if extra > 0 {
            subtitle.push_str(&format!(" · 另有 {extra} 处待处理"));
        }
        let origin = h_flex()
            .min_w(px(0.))
            .flex_1()
            .items_center()
            .gap(px(9.))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(30.))
                    .h(px(30.))
                    .rounded(px(9.))
                    .bg(cloud_signal_bg(p.is_dark))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::CloudAlert, 18., warning_fg(p.is_dark))),
            )
            .child(
                v_flex()
                    .min_w(px(0.))
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(conflict_heading(record)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(relative(1.45))
                            .text_color(p.text_secondary)
                            .child(subtitle),
                    ),
            );

        let diff_hover = self.hover_value("cloud:diff");
        let diff_icon = if diff_expanded {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        };
        let diff_btn = choice_button(
            &p,
            "cloud:diff",
            TextButtonKind::Ghost,
            if diff_expanded { "收起差异" } else { "查看差异" },
            Some(diff_icon),
            "查看词级差异",
            true,
            diff_hover,
            cx,
            |this, _: &ClickEvent, _, cx| {
                let now = web_time::Instant::now();
                let reduce = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
                this.cloud_sync.toggle_conflict_diff(now, reduce);
                cx.notify();
            },
        );
        let diff_btn = with_icon_tip(
            diff_btn,
            &p,
            active,
            "cloud:diff",
            TipPlacement::BelowLeft,
            "查看词级差异",
            None,
        );
        #[cfg(feature = "devtools")]
        let diff_btn = diff_btn.relative().child(crate::devtools::rect_probe(self.devtools_hub.rects.conflict_toggle_diff.clone()));

        let id = record.id.clone();
        let item_id = record.item_id.clone();
        let mine_hover = self.hover_value("cloud:mine");
        let mine_btn = choice_button(
            &p,
            "cloud:mine",
            TextButtonKind::Primary,
            "保留本机",
            None,
            "默认保留本机内容，对方的修改存入历史",
            !busy,
            mine_hover,
            cx,
            {
                let id = id.clone();
                let item_id = item_id.clone();
                move |this, _: &ClickEvent, _, cx| {
                    this.resolve_cloud_conflict_choice(
                        id.clone(),
                        item_id.clone(),
                        ConflictChoice::KeepLocal,
                        cx,
                    );
                }
            },
        );
        let mine_btn = with_icon_tip(
            mine_btn,
            &p,
            active,
            "cloud:mine",
            TipPlacement::BelowLeft,
            "默认保留本机内容，对方的修改存入历史",
            None,
        );
        #[cfg(feature = "devtools")]
        let mine_btn = mine_btn.relative().child(crate::devtools::rect_probe(self.devtools_hub.rects.conflict_choose_local.clone()));

        let other_hover = self.hover_value("cloud:other");
        let other_btn = choice_button(
            &p,
            "cloud:other",
            TextButtonKind::Secondary,
            "用对方的",
            None,
            "采用另一台设备的修改，本机版本存入历史",
            !busy,
            other_hover,
            cx,
            {
                let id = id.clone();
                let item_id = item_id.clone();
                move |this, _: &ClickEvent, _, cx| {
                    this.resolve_cloud_conflict_choice(
                        id.clone(),
                        item_id.clone(),
                        ConflictChoice::UseTheirs,
                        cx,
                    );
                }
            },
        );
        let other_btn = with_icon_tip(
            other_btn,
            &p,
            active,
            "cloud:other",
            TipPlacement::BelowLeft,
            "采用另一台设备的修改，本机版本存入历史",
            None,
        );
        #[cfg(feature = "devtools")]
        let other_btn = other_btn.relative().child(crate::devtools::rect_probe(self.devtools_hub.rects.conflict_choose_theirs.clone()));

        let both_hover = self.hover_value("cloud:both");
        let both_btn = choice_button(
            &p,
            "cloud:both",
            TextButtonKind::Ghost,
            "都保留",
            Some(IconName::Files),
            "保留本机内容，将对方的版本另存为副本",
            !busy,
            both_hover,
            cx,
            {
                let id = id.clone();
                let item_id = item_id.clone();
                move |this, _: &ClickEvent, _, cx| {
                    this.resolve_cloud_conflict_choice(
                        id.clone(),
                        item_id.clone(),
                        ConflictChoice::KeepBoth,
                        cx,
                    );
                }
            },
        );
        let both_btn = with_icon_tip(
            both_btn,
            &p,
            active,
            "cloud:both",
            TipPlacement::BelowLeft,
            "保留本机内容，将对方的版本另存为副本",
            None,
        );
        #[cfg(feature = "devtools")]
        let both_btn = both_btn.relative().child(crate::devtools::rect_probe(self.devtools_hub.rects.conflict_choose_both.clone()));

        let choices = if narrow {
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(5.))
                .child(diff_btn)
                .child(div().flex_1())
                .child(mine_btn)
                .child(other_btn)
                .child(both_btn)
        } else {
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(5.))
                .child(diff_btn)
                .child(mine_btn)
                .child(other_btn)
                .child(both_btn)
        };

        let mut card = v_flex()
            .w_full()
            .rounded(px(RADIUS_CARD))
            .bg(cloud_notice_bg(p.is_dark))
            .shadow(crate::ui::widgets::card_shadow(p.is_dark))
            .p(px(12.))
            .gap(px(0.));
        if narrow {
            card = card.child(v_flex().w_full().gap(px(12.)).child(origin).child(choices));
        } else {
            card = card.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(origin)
                    .child(choices),
            );
        }
        if let Some(error) = error {
            card = card.child(
                div()
                    .mt(px(8.))
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(p.danger)
                    .child(error.to_string()),
            );
        }

        if show_diff {
            let inner_w = (content_w - 24.0).max(120.0);
            let estimated = estimate_diff_height(window, inner_w, changes, very_narrow);
            let mut diff = v_flex().w_full().gap(px(0.));
            for change in changes {
                if let Some(title) = &change.title {
                    diff = diff.child(
                        h_flex()
                            .mt(px(12.))
                            .mb(px(6.))
                            .mx(px(2.))
                            .items_center()
                            .gap(px(9.))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .child(title.clone())
                            .child(div().h(px(1.)).flex_1().bg(p.divider)),
                    );
                } else {
                    diff = diff.child(div().h(px(12.)));
                }
                let theirs_clock = format_clock_hhmm(record.theirs_updated_at_ms);
                let pair = if very_narrow {
                    with_hairline_border(
                        v_flex()
                            .w_full()
                            .rounded(px(RADIUS_BUTTON))
                            .bg(p.canvas)
                            .child(passage_block(&p, window, change, true, true, &theirs_clock))
                            .child(passage_block(&p, window, change, false, true, &theirs_clock)),
                        p.divider,
                    )
                } else {
                    with_hairline_border(
                        h_flex()
                            .w_full()
                            .items_stretch()
                            .rounded(px(RADIUS_BUTTON))
                            .bg(p.canvas)
                            .child(passage_block(&p, window, change, true, false, &theirs_clock))
                            .child(passage_block(&p, window, change, false, false, &theirs_clock)),
                        p.divider,
                    )
                };
                diff = diff.child(pair);
            }
            let animating = diff_progress < 0.999 || !diff_expanded;
            if animating && diff_progress <= 0.001 {
                // 收起完成，不渲染以彻底释放高度。
            } else if animating {
                let max_h = (estimated * 1.25 + 16.0) * diff_progress;
                diff = div()
                    .w_full()
                    .max_h(px(max_h.max(0.0)))
                    .opacity(diff_progress)
                    .overflow_hidden()
                    .child(diff);
            }
            card = card.child(diff);
        }
        let card = with_hairline_border(card, p.border);
        #[cfg(feature = "devtools")]
        let card = div()
            .relative()
            .w_full()
            .child(card)
            .child(crate::devtools::rect_probe(self.devtools_hub.rects.conflict_card.clone()));
        card
    }

    #[allow(clippy::too_many_arguments)]
    fn render_conflict_detail_error(
        &self,
        _item: &Item,
        _content_w: f32,
        pad_l: f32,
        pad_r: f32,
        open: &ConflictRecordDraft,
        error: String,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let key = "cloud:detail-retry";
        let hover = self.hover_value(key);
        let retry = crate::ui::widgets::text_button(
            &p,
            key,
            TextButtonKind::Secondary,
            hover,
        )
        .h(px(26.))
        .px(px(10.))
        .text_size(px(12.))
        .cursor_pointer()
        .child("重试")
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("cloud:detail-retry", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener({
            let id = open.id.clone();
            move |this, _: &ClickEvent, _, cx| {
                this.cloud_sync_request_conflict_detail(id.clone(), cx);
            }
        }));
        v_flex()
            .w_full()
            .flex_shrink_0()
            .pl(px(pad_l))
            .pr(px(pad_r))
            .pt(px(14.))
            .child(with_hairline_border(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(RADIUS_CARD))
                    .bg(cloud_notice_bg(p.is_dark))
                    .child(icon_el(IconName::CloudAlert, 16., warning_fg(p.is_dark)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .line_height(relative(1.45))
                            .text_color(p.text_secondary)
                            .child(error),
                    )
                    .child(retry),
                p.border,
            ))
    }

    /// 三选一解决冲突：busy 时忽略重复点击。
    pub(crate) fn resolve_cloud_conflict_choice(
        &mut self,
        id: String,
        item_id: String,
        choice: ConflictChoice,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.conflict_resolving.is_some() || !self.cloud_sync_available() {
            return;
        }
        self.cloud_sync
            .mark_conflict_resolving(id.clone(), Some(item_id));
        self.cloud_sync_resolve_conflict(id, choice, cx);
        cx.notify();
    }

    /// 撤销刚完成的冲突解决。
    pub(crate) fn undo_cloud_conflict_resolution(
        &mut self,
        token: String,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.conflict_undoing || !self.cloud_sync_available() {
            return;
        }
        self.cloud_sync.conflict_undoing = true;
        self.cloud_sync.last_conflict_error = None;
        self.cloud_sync_undo_resolution(token, cx);
        cx.notify();
    }

    /// 底部居中悬浮的 10 秒撤销条；不跨文章显示。
    pub(crate) fn render_reader_cloud_undo_receipt(
        &mut self,
        item_id: &ItemId,
        pane_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let resolution = self.cloud_sync.last_conflict_resolution.clone()?;
        if self.cloud_sync.conflict_undo_item.as_deref() != Some(item_id.as_str()) {
            return None;
        }
        let secs = undo_remaining_secs(resolution.undo_expires_ms, cloud_now_ms())?;
        let p = self.palette;
        let message = conflict_receipt_message(resolution.choice);
        let undoing = self.cloud_sync.conflict_undoing;
        let key = "cloud:undo";
        let hover = self.hover_value(key);
        let token = resolution.undo_token.clone();
        let mut undo_btn = crate::ui::widgets::text_button(
            &p,
            key,
            TextButtonKind::Ghost,
            hover,
        )
        .h(px(24.))
        .px(px(7.))
        .rounded(px(RADIUS_CONTROL))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.accent)
        .aria_label(format!("撤销解决，剩余 {secs} 秒"))
        .child(format!("撤销 · {secs} 秒"));
        if undoing {
            undo_btn = undo_btn.opacity(0.55);
        } else {
            undo_btn = undo_btn
                .cursor_pointer()
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("cloud:undo", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.undo_cloud_conflict_resolution(token.clone(), cx);
                }));
        }
        #[cfg(feature = "devtools")]
        let undo_btn = undo_btn.relative().child(crate::devtools::rect_probe(self.devtools_hub.rects.conflict_undo.clone()));
        let receipt = h_flex()
            .id("cloud:receipt")
            .occlude()
            .max_w(px((pane_w * 0.95).max(200.0)))
            .gap(px(9.))
            .items_center()
            .bg(cloud_card_bg(p.is_dark))
            .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
            .rounded(px(RADIUS_TOAST))
            .pl(px(14.))
            .pr(px(10.))
            .py(px(7.))
            .text_size(px(12.))
            .text_color(p.text)
            .child(icon_el(IconName::CircleCheck, 15., p.success))
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(message),
            )
            .child(undo_btn);
        let receipt = with_hairline_border_stateful(receipt, p.border);
        Some(
            h_flex()
                .absolute()
                .bottom(px(18.))
                .left_0()
                .right_0()
                .justify_center()
                .child(receipt),
        )
    }

    /// 供派生调试/测试：当前文章是否为某种撤销归属（仅测试断言用）。
    #[cfg(test)]
    pub(crate) fn cloud_conflict_undo_visible_for(&self, item_id: &str) -> bool {
        self.cloud_sync
            .last_conflict_resolution
            .as_ref()
            .is_some_and(|resolution| {
                self.cloud_sync.conflict_undo_item.as_deref() == Some(item_id)
                    && undo_remaining_secs(resolution.undo_expires_ms, cloud_now_ms()).is_some()
            })
    }
}
