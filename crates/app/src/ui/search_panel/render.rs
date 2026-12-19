//! 搜索面板渲染（第四版精修稿）：19px 圆角壳、61px 顶栏、6 类型分类行 + 来源下拉、
//! 组合筛选/批量浮层、分组结果与双栏预览、空态块与底栏提示。

use super::batch::BatchPopupState;
use super::frame;
use super::grid::single_line_text;
use super::model::{
    panel_type_count, plan_panel_groups, search_multi_button_visible, search_panel_geometry,
    PanelType,
};
use super::recent_ui::estimate_search_recents_height;
use super::results_ui::estimate_search_groups_height;
use super::*;
use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::prelude::{FluentBuilder, StatefulInteractiveElement as _};

const SPOTLIGHT_RADIUS: f32 = 19.0;

impl AppView {
    /// 面板渲染：遮罩 + 居中浮层 + 右上浮层；None 表示未打开。
    pub fn render_search_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let image_cache = self.library.image_cache.clone();
        let (composing, reduce_motion, now) = {
            let panel = self.navigation.search_panel.as_ref()?;
            (panel.input.read(cx).is_composing(), (cx.reduce_motion() || !crate::motion::ui_motion_enabled()), Instant::now())
        };
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            let want = search_panel_should_expand(
                &panel.query,
                panel.scope,
                composing,
                panel.v3.history_open,
                panel.has_browse_criteria(),
                panel.v3.expanded,
            );
            sync_search_panel_expand(&mut panel.v3, want, reduce_motion, now);
            let rows = panel.flat_rows();
            let split_vis = preview::search_split_visible(panel.v3.expanded, panel.v3.preview_open, rows, self.viewport_w);
            let target_w = v3::search_panel_v3_width(self.viewport_w, split_vis);
            v3::sync_search_panel_width(&mut panel.v3, target_w, reduce_motion, now);
        }
        let panel = self.navigation.search_panel.as_ref()?;
        let prog = panel.anim.value.clamp(0.0, 1.0);
        let expand_prog = panel.v3.expand_anim.value(now).clamp(0.0, 1.0);
        let is_expanded = panel.v3.expanded;
        let history_open = panel.v3.history_open;
        let preview_open = panel.v3.preview_open;
        let filters_open = panel.v3.filters_open;
        let filters = panel.v3.filters.clone();
        let multi_mode = panel.v3.multi_mode;
        let checked_ids = panel.v3.checked_ids.clone();
        let type_tab = panel.type_tab;
        let source_filter = panel.source_filter;
        let external_pending = panel.external_pending;
        let external_error = panel.external_error.clone();
        let offline_repos = panel.offline_repos.clone();
        let failed_repos = panel.failed_repos.clone();
        let batch_popup: Option<BatchPopupState> = panel.v3.batch_popup.clone();
        let frame = overlay_frame(prog);
        let (scope, live_text) = effective_panel_query(&panel.query, panel.scope);
        let query_text = live_text.trim().to_string();
        let has_text = !query_text.is_empty();
        let raw_has_text = !panel.query.trim().is_empty();
        let searching = !query_text.is_empty() && query_text != panel.queried_text;
        let error = panel.error.clone();
        let visible_body = panel.visible_body_count();
        let extras_visible = source_filter.includes_internal_body() && !filters.is_active();
        let annotation_hits = if extras_visible {
            panel.annotation_hits.clone()
        } else {
            Vec::new()
        };
        let folder_hits = if extras_visible {
            panel.folder_hits.clone()
        } else {
            Vec::new()
        };
        let type_counts = panel.type_counts();
        let annotation_total = if extras_visible {
            panel.annotation_total.max(annotation_hits.len())
        } else {
            0
        };
        let folder_total = if extras_visible {
            panel.folder_total.max(folder_hits.len())
        } else {
            0
        };
        let slices = plan_panel_groups(
            type_tab,
            &panel.title_hits,
            visible_body,
            &annotation_hits,
            annotation_total,
            &folder_hits,
            folder_total,
        );
        let visible_total: usize = slices.iter().map(|g| g.rows.len()).sum();
        let results_scroll = panel.v3.results_scroll.clone();
        let title_hits = panel.title_hits.clone();
        let body_hits = panel.body_hits.clone();
        let selected = panel.selected.min(visible_total.saturating_sub(1));
        let input = panel.input.clone();
        let ime = panel.ime_key_consumed.clone();
        let source_counts = panel.source_counts();
        let recent_opened_len = self.navigation.panel_recent_opened.len();
        let recents = self.navigation.panel_recents.clone();

        let mut base_style = window.text_style();
        base_style.color = p.text;
        let accent = p.accent;
        let text_color = p.text;
        let geo = search_panel_geometry(self.viewport_w, self.viewport_h);
        let width = panel.v3.width_anim.value(now);
        let panel_left = ((self.viewport_w - width) * 0.5).max(12.0);
        let panel_top = geo.top;
        let browse_active = panel.has_browse_criteria();
        let has_active = has_text || browse_active;
        let show_recents = history_open && !has_text && !browse_active;
        let distinct_types = type_counts[1..].iter().filter(|&&c| c > 0).count();
        let show_headers = distinct_types > 1;
        let is_few = preview::search_panel_is_few(multi_mode, type_tab, type_counts[0], show_recents, distinct_types);
        let split_active = preview::search_split_visible(is_expanded, preview_open, visible_total, self.viewport_w) && !show_recents;
        let left_pane_w = if split_active { (width * 0.55).round() } else { width };
        let selected_is_image = matches!(panel.hit_at(selected), Some(PanelHit::Title(it)) if it.kind == ItemKind::Image);
        let view = panel_view_state_with_external(
            has_active && !show_recents,
            searching,
            external_pending,
            error.is_some(),
            visible_total,
        );
        let banner_visible = scope != PanelScope::Clips
            && has_active
            && (!offline_repos.is_empty() || !failed_repos.is_empty() || external_error.is_some());
        let results_footer_visible = view == PanelViewState::Results && visible_total > 0;
        let recents_footer_visible = show_recents && recent_opened_len > 0;
        let body_content_h = if show_recents {
            estimate_search_recents_height(&recents, recent_opened_len, width)
        } else {
            frame::search_body_content_h(
                false,
                view,
                false,
                estimate_search_groups_height(&slices, show_headers, left_pane_w),
            )
        };
        let layout = frame::layout_search_frame(&frame::SearchFrameInput {
            width,
            viewport_h: self.viewport_h,
            panel_top,
            expanded: is_expanded,
            is_few,
            chips_height: filter_ui::search_active_chips_height(width, &filters, source_filter),
            banner_visible,
            multi_mode,
            results_footer_visible: results_footer_visible || recents_footer_visible,
            body_content_h,
            split_active,
            selected_is_image,
        });
        let body_max_h = layout.budget.body_h;
        let split_pane_h = if split_active { body_max_h } else { 0.0 };

        // 返回搜索命中后按选中行的真实布局位置做最小滚动，确保选中项在视口内。
        if let Some(panel) = self.navigation.search_panel.as_mut()
            && panel.v3.scroll_selected_pending
            && view == PanelViewState::Results
            && !show_recents
        {
            let current_top = (-panel.v3.results_scroll.offset().y.as_f32()).max(0.0);
            if let Some(target_top) = results_ui::search_selected_scroll_target(
                &slices,
                show_headers,
                left_pane_w,
                selected,
                body_max_h,
                current_top,
            ) {
                panel
                    .v3
                    .results_scroll
                    .set_offset(point(px(0.), px(-target_top)));
            }
            panel.v3.scroll_selected_pending = false;
        }

        let body: Option<Div> = match view {
            PanelViewState::Empty => None,
            PanelViewState::Searching => Some(spotlight_message(crate::i18n::t("搜索中…").into(), p.text_tertiary)),
            PanelViewState::NoResults => Some(self.render_search_empty_block(&p, cx)),
            PanelViewState::Error => Some(spotlight_message(
                crate::i18n::tf("搜索暂不可用：{}", &[("0", error.as_deref().unwrap_or(crate::i18n::t("未知错误")).to_string())]),
                p.text_secondary,
            )),
            PanelViewState::Results => Some(self.render_search_grouped_results(
                &p,
                window,
                &base_style,
                &query_text,
                left_pane_w,
                &slices,
                show_headers,
                selected,
                multi_mode,
                &checked_ids,
                &title_hits,
                &body_hits,
                &annotation_hits,
                &folder_hits,
                text_color,
                accent,
                cx,
            )),
        };

        let has_hits = preview::search_preview_toggle_visible(
            show_recents,
            recent_opened_len,
            visible_total,
        );
        let multi_available =
            search_multi_button_visible(multi_mode, query_text.is_empty(), type_counts[1]);
        let bar_tools = self.render_search_bar_tools(
            is_expanded,
            raw_has_text,
            filters.is_active() || source_filter != PanelSourceFilter::All,
            multi_mode,
            multi_available,
            preview_open,
            has_hits,
            cx,
        );
        let header = h_flex()
            .flex_shrink_0()
            .h(px(frame::SEARCH_HEADER_H))
            .pl(px(21.))
            .pr(px(18.))
            .gap(px(8.))
            .items_center()
            .child(icon_el(IconName::Search, crate::ui::metrics::ICON_LARGE, p.text_tertiary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        Input::new(&input)
                            .appearance(false)
                            .px(px(4.))
                            .py(px(0.))
                            .h(px(34.))
                            .line_height(px(26.))
                            .text_size(px(18.)),
                    ),
            )
            .child(bar_tools);
        let mut shell = v_flex()
            .absolute()
            .left(px(panel_left))
            .top(px(panel_top))
            .w(px(width))
            .max_h(px(layout.budget.max_total_h))
            .rounded(px(SPOTLIGHT_RADIUS))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(alpha_mul(p.border, 0.85))
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .image_cache(image_cache)
            .opacity(frame.alpha)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                let keep = this
                    .navigation
                    .search_panel
                    .as_mut()
                    .is_some_and(|panel| panel.v3.take_popup_trigger_pressed());
                if !keep {
                    this.dismiss_search_panel_popups(cx);
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>({ let input = input.clone(); let consumed = ime.clone();
                move |_, _, cx| { if input.read(cx).is_composing() { consumed.set(true); } }
            })
            .capture_action::<Enter>({ let input = input.clone(); let consumed = ime.clone();
                move |_, _, cx| { if input.read(cx).is_composing() { consumed.set(true); } }
            })
            .capture_action::<IndentInline>(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.handle_search_panel_tab(1, window, cx) { cx.stop_propagation(); }
            }))
            .capture_action::<OutdentInline>(cx.listener(|this, _: &OutdentInline, window, cx| {
                if this.handle_search_panel_tab(-1, window, cx) { cx.stop_propagation(); }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.handle_search_panel_key(ev, window, cx) { cx.stop_propagation(); }
            }))
            .child(header);
        let tray_cap = (layout.budget.max_total_h - frame::SEARCH_HEADER_H).max(0.0);
        let target_tray_h = layout.budget.tray_h;
        let cur_tray_h = self.navigation.search_panel.as_mut().map(|panel| {
            if panel.v3.filters_open {
                panel.v3.source_menu_open = false;
            }
            preview::reset_search_preview_fade_if_hidden(&mut panel.v3, split_active);
            preview::sync_search_panel_height(&mut panel.v3, target_tray_h, is_expanded, reduce_motion, now);
            panel.v3.height_anim.value(now).clamp(0.0, tray_cap)
        }).unwrap_or(target_tray_h);
        if is_expanded || expand_prog > 0.005 || cur_tray_h > 0.5 {
            let mut tray = v_flex().w_full().overflow_hidden();
            if !is_few {
                tray = tray.child(self.render_search_type_tabs(
                    &p,
                    scope,
                    has_active,
                    type_counts,
                    type_tab,
                    source_filter,
                    source_counts,
                    external_pending,
                    cx,
                ));
            }
            if let Some(chips) = self.render_search_active_chips(&p, cx) {
                tray = tray.child(chips);
            }
            if banner_visible {
                if let Some(banner) = self.render_search_external_status_banner(
                    &p, scope, has_text, &offline_repos, &failed_repos, external_error.as_deref(), cx,
                ) {
                    tray = tray.child(banner);
                }
            }
            if show_recents {
                tray = tray.child(
                    div()
                        .w_full()
                        .max_h(px(body_max_h))
                        .border_t_1()
                        .border_color(alpha_mul(p.divider, 0.8))
                        .child(
                            v_flex()
                                .w_full()
                                .max_h(px(body_max_h))
                                .overflow_y_scrollbar()
                                .child(self.render_search_recents_view(&p, cx)),
                        ),
                );
            } else if let Some(body) = body {
                if split_active {
                    let right_w = width - left_pane_w;
                    let pane_h = split_pane_h;
                    let scroll = v_flex()
                        .id("sp:results:scroll")
                        .w_full()
                        .h_full()
                        .track_scroll(&results_scroll)
                        .child(body);
                    #[cfg(feature = "devtools")]
                    let scroll = scroll.overflow_y_scroll().into_any_element();
                    #[cfg(not(feature = "devtools"))]
                    let scroll = scroll.overflow_y_scrollbar().into_any_element();
                    let left = div()
                        .w(px(left_pane_w))
                        .flex_shrink_0()
                        .h(px(pane_h))
                        .child(scroll);
                    let right = div()
                        .w(px(right_w))
                        .flex_shrink_0()
                        .h(px(pane_h))
                        .child(self.render_search_v3_preview(selected, &base_style, right_w, cx));
                    tray = tray.child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .border_t_1()
                            .border_color(alpha_mul(p.divider, 0.8))
                            .child(left)
                            .child(right),
                    );
                } else {
                    tray = tray.child(
                        div()
                            .w_full()
                            .max_h(px(body_max_h))
                            .border_t_1()
                            .border_color(alpha_mul(p.divider, 0.8))
                            .child({
                                let scroll = v_flex()
                                    .id("sp:results:scroll")
                                    .w_full()
                                    .max_h(px(body_max_h))
                                    .track_scroll(&results_scroll)
                                    .child(body);
                                #[cfg(feature = "devtools")]
                                { scroll.overflow_y_scroll().into_any_element() }
                                #[cfg(not(feature = "devtools"))]
                                { scroll.overflow_y_scrollbar().into_any_element() }
                            }),
                    );
                }
            }
            if multi_mode {
                tray = tray.child(self.render_search_multi_footer(&p, checked_ids.len(), cx));
            } else if results_footer_visible || recents_footer_visible {
                tray = tray.child(self.search_footer(&p, cx));
            }
            let height_animating = (cur_tray_h - target_tray_h).abs() > 0.5 || !is_expanded;
            if expand_prog < 0.999 || height_animating {
                tray = tray.opacity(expand_prog).max_h(px(cur_tray_h));
            }
            shell = shell.child(tray);
        }

        #[cfg(feature = "devtools")]
        {
            shell = shell.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.search_panel.clone(),
            ));
        }

        let popup_geom = popup::search_popup_geometry(panel_left, width, panel_top, self.viewport_h);
        let mut overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .bg(hsla(0., 0., 0., if p.is_dark { 0.44 } else { 0.20 } * prog))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if !this.dismiss_search_panel_popups(cx) {
                        this.close_search_panel(window, cx);
                    }
                }),
            )
            .child(shell);
        if is_expanded {
            if filters_open {
                let result_count = if type_tab == PanelType::All {
                    type_counts[0]
                } else {
                    panel_type_count(&type_counts, type_tab)
                };
                let popup_body = self.render_search_filter_popup(&p, result_count, cx);
                overlay = overlay.child(self.render_search_popup_shell(popup_geom, popup_body));
            } else if let Some(batch) = batch_popup {
                let popup_body = self.render_search_batch_popup(&p, &batch, checked_ids.len(), cx);
                overlay = overlay.child(self.render_search_popup_shell(popup_geom, popup_body));
            }
        }
        Some(overlay)
    }

    /// 展开态底部提示栏：↑↓ 选择 / ⌘P 预览 / ↵ 打开 + 右「最近搜索」。
    fn search_footer(&self, p: &crate::palette::Palette, cx: &mut Context<Self>) -> Div {
        let preview_chord = if crate::platform::caps().is_macos { "⌘ P" } else { "Ctrl P" };
        let hint_text = |text: String| {
            div()
                .text_size(px(11.5))
                .text_color(p.text_tertiary)
                .whitespace_nowrap()
                .child(text)
        };
        let preview_key = "sp:footer:preview";
        let preview_hover = self.hover_value(preview_key);
        let history_key = "sp:footer:history";
        let history_hover = self.hover_value(history_key);
        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(frame::SEARCH_FOOTER_H))
            .px(px(20.))
            .gap(px(16.))
            .items_center()
            .border_t_1()
            .border_color(alpha_mul(p.divider, 0.8))
            .child(
                h_flex()
                    .flex_1()
                    .gap(px(14.))
                    .items_center()
                    .child(hint_text(format!("↑ ↓　{}", crate::i18n::t("选择"))))
                    .child(
                        div()
                            .id(preview_key)
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(mix(p.text_tertiary, p.text, preview_hover))
                            .hover(|h| h.text_color(p.text))
                            .child(format!("{preview_chord} {}", crate::i18n::t("预览")))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("sp:footer:preview", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.toggle_search_panel_preview(cx);
                            })),
                    )
                    .child(hint_text(format!("↵ {}", crate::i18n::t("打开")))),
            )
            .child(
                h_flex()
                    .id(history_key)
                    .flex_shrink_0()
                    .gap(px(4.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(mix(p.text_tertiary, p.text, history_hover))
                    .hover(|h| h.text_color(p.text))
                    .child(icon_el(IconName::RotateCcw, 13., p.text_tertiary))
                    .child(crate::i18n::t("最近搜索"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:footer:history", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_search_panel_history(window, cx);
                    })),
            )
    }

    /// 无结果空态块：文案 + 「清除条件」（清空输入/筛选/类型并收回空态）。
    fn render_search_empty_block(&self, p: &crate::palette::Palette, cx: &mut Context<Self>) -> Div {
        let hover = self.hover_value("sp:empty:clear");
        v_flex()
            .w_full()
            .py(px(frame::SEARCH_EMPTY_PAD_Y))
            .gap(px(frame::SEARCH_EMPTY_GAP))
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("没有符合条件的结果")),
            )
            .child(
                h_flex()
                    .id("sp:empty:clear")
                    .h(px(frame::SEARCH_EMPTY_BUTTON_H))
                    .px(px(11.))
                    .gap(px(5.))
                    .rounded(px(7.))
                    .bg(if hover > 0.01 { p.subtle } else { p.raised })
                    .border_1()
                    .border_color(p.divider)
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text)
                    .hover(|h| h.bg(p.subtle))
                    .child(icon_el(IconName::RotateCcw, 13., p.text_secondary))
                    .child(crate::i18n::t("清除条件"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:empty:clear", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.clear_search_panel_query(window, cx);
                    })),
            )
    }
}

/// 展开态的极简单行提示（搜索中 / 错误），不撑大盒子。
fn spotlight_message(text: String, color: Hsla) -> Div {
    div()
        .w_full()
        .px(px(16.))
        .py(px(18.))
        .flex()
        .justify_center()
        .items_center()
        .text_size(px(12.5))
        .text_color(color)
        .whitespace_nowrap()
        .text_ellipsis()
        .child(single_line_text(&text).into_owned())
}

/// 拆正文摘要并规整为单行：返回去掉标记的文本与命中词的字节区间（区间随换行规整保持对齐）。
pub fn split_snippet(snippet: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(snippet.len());
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for piece in snippet.split('\u{1}') {
        if let Some(end) = piece.find('\u{2}') {
            let start = text.len();
            text.push_str(&piece[..end]);
            spans.push((start, text.len()));
            text.push_str(&piece[end + '\u{2}'.len_utf8()..]);
        } else {
            text.push_str(piece);
        }
    }
    super::grid::single_line_with_spans(&text, spans)
}
