//! Search panel rendering.
//!
//! 对齐 search-v4 定稿：19px 同心大圆角、61px 纯净顶栏；空态自动收成单行，
//! 只有存在命中时才展开结果列表与极简底栏。

use super::grid::{clamp_highlight_spans, ellipsize_to_width, measure_line_width, single_line_text};
use super::sources::{item_source_marker, item_subtitle, result_doc_icon};
use super::*;
use crate::ui::search_panel::model::search_panel_geometry;
use super::frame;
use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::prelude::FluentBuilder;

/// 浮层统一大圆角（search-v4 定稿 `--edge: 19px`）；结果行 / 缩略图取共享圆角令牌。
const SPOTLIGHT_RADIUS: f32 = 19.0;
const RESULT_ROW_RADIUS: f32 = crate::palette::RADIUS_CARD;
const RESULT_ICON_RADIUS: f32 = crate::palette::RADIUS_CONTROL;
/// 结果行排版：标题 14/22 + 副标题 12/19 + 1px 间距 = 42px 内容高度。
const RESULT_TITLE_SIZE: f32 = 14.0;
const RESULT_TITLE_LH: f32 = 22.0;
const RESULT_SUBTITLE_SIZE: f32 = 12.0;
const RESULT_SUBTITLE_LH: f32 = 19.0;
const RESULT_MARKER_SIZE: f32 = 11.0;

impl AppView {
    /// 面板渲染：遮罩 + 居中浮层；None 表示未打开。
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
            let want = search_panel_should_expand(&panel.query, panel.scope, composing, panel.v3.history_open, panel.v3.filters.is_active(), panel.v3.expanded);
            sync_search_panel_expand(&mut panel.v3, want, reduce_motion, now);
            let split_vis = super::preview::search_split_visible(panel.v3.expanded, panel.v3.preview_open, panel.flat_rows(), self.viewport_w);
            let target_w = super::v3::search_panel_v3_width(self.viewport_w, split_vis);
            super::v3::sync_search_panel_width(&mut panel.v3, target_w, reduce_motion, now);
        }
        let panel = self.navigation.search_panel.as_ref()?;
        let prog = panel.anim.value.clamp(0.0, 1.0);
        let expand_prog = panel.v3.expand_anim.value(now).clamp(0.0, 1.0);
        let is_expanded = panel.v3.expanded;
        let (history_open, preview_open, filters_open, filters, multi_mode, checked_ids) = (
            panel.v3.history_open, panel.v3.preview_open, panel.v3.filters_open,
            panel.v3.filters.clone(), panel.v3.multi_mode, panel.v3.checked_ids.clone(),
        );
        let frame = overlay_frame(prog);
        // 空态判定与范围开关取「当前输入」的实时解析，不等去抖后的查询快照。
        let (scope, live_text) = effective_panel_query(&panel.query, panel.scope);
        let query_text = live_text.trim().to_string();
        let has_text = !query_text.is_empty();
        let raw_has_text = !panel.query.trim().is_empty();
        let searching = has_text && query_text != panel.queried_text;
        let error = panel.error.clone();
        let title_hits = panel.title_hits.clone();
        let title_shown = panel.title_shown();
        let body_hits = panel.body_hits.clone();
        let body_shown = panel.body_shown();
        let order = panel.ordered_title_indices();
        let selected = panel.selected.min(panel.flat_rows().saturating_sub(1));
        let input = panel.input.clone();
        let ime = panel.ime_key_consumed.clone();
        let source_filter = panel.source_filter;
        let external_pending = panel.external_pending;
        let external_error = panel.external_error.clone();
        let offline_repos = panel.offline_repos.clone();
        let failed_repos = panel.failed_repos.clone();
        let source_counts = count_panel_sources(
            &panel.internal_title_hits,
            &panel.external_hits,
            panel.body_hits.len().min(PANEL_GROUP_CAP),
        );
        let filtered_empty =
            source_filter != PanelSourceFilter::All && source_counts[0].1 > 0 && title_shown + body_shown == 0;
        let view = panel_view_state_with_external(
            has_text, searching, external_pending, error.is_some(), title_shown + body_shown,
        );

        let mut base_style = window.text_style();
        base_style.color = p.text;
        let accent = p.accent;
        let text_color = p.text;
        // 固定顶部锚点向下生长：输入、结果 0↔多、Tab 换范围时输入框与顶栏 X/Y 零跳变。
        let geo = search_panel_geometry(self.viewport_w, self.viewport_h);
        let width = panel.v3.width_anim.value(now);
        let panel_left = ((self.viewport_w - width) * 0.5).max(12.0);
        let panel_top = geo.top;
        let total_visible = title_shown + body_shown;
        let has_images = title_hits.iter().take(title_shown).any(|i| i.kind == ItemKind::Image);
        let has_clips = title_hits.iter().take(title_shown).any(|i| i.kind != ItemKind::Image) || body_shown > 0;
        let distinct_groups = usize::from(has_images) + usize::from(has_clips);
        let split_active = super::preview::search_split_visible(is_expanded, preview_open, total_visible, self.viewport_w);
        let left_pane_w = if split_active { (width * 0.55).round() } else { width };
        let image_count = order.iter().take_while(|&&ix| title_hits[ix].kind == ItemKind::Image).count();
        let clip_row_count = order.len().saturating_sub(image_count);
        let show_headers = image_count > 0 && (clip_row_count + body_shown) > 0 && total_visible > 1;
        let list_content_h = super::preview::estimate_search_list_height(image_count, clip_row_count, body_shown, show_headers, left_pane_w);
        let selected_is_image = matches!(panel.hit_at(selected), Some(PanelHit::Title(it)) if it.kind == ItemKind::Image);
        let show_recents = history_open && !has_text && !filters.is_active();
        let is_few = super::preview::search_panel_is_few(multi_mode, scope, total_visible, show_recents, distinct_groups);
        let source_place = super::sources::search_source_row_placement(
            scope, has_text, total_visible, distinct_groups, show_recents, filters_open, source_filter,
        );
        // 第四版全框预算：先扣除实际渲染的标题/分类/来源/筛选/提示/底栏，再分配正文。
        let repo_kinds: Vec<fullfold_core::config::settings::ExternalRepoKind> =
            self.external_search_repos().into_iter().map(|r| r.kind).collect();
        let source_mounted = frame::search_source_bar_mounted(scope, has_text, source_counts, &repo_kinds, source_filter);
        let banner_visible = scope != PanelScope::Clips && has_text
            && (!offline_repos.is_empty() || !failed_repos.is_empty() || external_error.is_some());
        let body_content_h = frame::search_body_content_h(show_recents, view, filtered_empty, list_content_h);
        let layout = frame::layout_search_frame(&frame::SearchFrameInput {
            width, viewport_h: self.viewport_h, panel_top, base_body_max_h: geo.body_max_h,
            expanded: is_expanded, is_few, show_source_bar: source_place.standalone,
            source_in_filters: source_place.controls_in_filters,
            show_source_chip: source_place.active_chip,
            source_mounted, source_filter,
            external_pending, filters_open, filters: filters.clone(), banner_visible, multi_mode,
            results_footer_visible: view == PanelViewState::Results && total_visible > 0,
            body_content_h, split_active, selected_is_image,
        });
        let body_max_h = layout.budget.body_h;
        let split_pane_h = if split_active { body_max_h } else { 0.0 };
        let body: Option<Div> = match view {
            PanelViewState::Empty => None,
            PanelViewState::Searching => Some(spotlight_message(crate::i18n::t("搜索中…").into(), p.text_tertiary)),
            PanelViewState::NoResults if filtered_empty => {
                Some(self.render_filtered_empty_state(&p, cx))
            }
            PanelViewState::NoResults => Some(spotlight_message(
                crate::i18n::tf("未找到「{query_text}」", &[("query_text", format!("{}", query_text))]),
                p.text_tertiary,
            )),
            PanelViewState::Error => Some(spotlight_message(
                crate::i18n::tf("搜索暂不可用：{}", &[("0", format!("{}", error.as_deref().unwrap_or(crate::i18n::t("未知错误"))))]),
                p.text_secondary,
            )),
            PanelViewState::Results => Some(self.search_results_body(
                &p,
                window,
                &base_style,
                &query_text,
                left_pane_w,
                multi_mode,
                &checked_ids,
                &title_hits,
                &body_hits,
                &order,
                title_shown,
                body_shown,
                selected,
                text_color,
                accent,
                cx,
            )),
        };
        // 输入行：放大镜 + 极简输入框 + 轻量清除 + 无槽范围开关。
        let bar_tools = self.render_search_v3_bar_tools(
            is_expanded, raw_has_text, filters.is_active(), multi_mode, preview_open, has_images, total_visible > 0, cx,
        );
        let mut scopes = h_flex().flex_shrink_0().gap(px(3.)).items_center();
        for target in [PanelScope::All, PanelScope::Images, PanelScope::Clips] {
            let key = match target {
                PanelScope::All => "sp:scope:all",
                PanelScope::Images => "sp:scope:images",
                PanelScope::Clips => "sp:scope:clips",
            };
            let hover = self.hover_value(key);
            let active = scope == target;
            scopes = scopes.child(
                div()
                    .id(key)
                    .h(px(27.))
                    .px(px(11.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active {
                        p.accent
                    } else {
                        mix(p.text_tertiary, p.text, hover)
                    })
                    .bg(if active {
                        p.accent_soft
                    } else {
                        alpha_mul(p.hover, hover)
                    })
                    .child(target.label())
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.set_hover_target(key, if *hovered { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_search_panel_scope(target, window, cx);
                    })),
            );
        }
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
                            .text_size(px(18.)),
                    ),
            )
            .child(bar_tools);
        let footer =
            (view == PanelViewState::Results).then(|| self.search_footer(&p, scope, accent, cx));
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
            // 搜索结果的 30px 缩略图统一走有界图片缓存，杜绝绕过主缓存池常驻全局资产缓存。
            .image_cache(image_cache)
            .opacity(frame.alpha)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>({ let input = input.clone(); let consumed = ime.clone();
                move |_, _, cx| { if input.read(cx).is_composing() { consumed.set(true); } }
            })
            .capture_action::<Enter>({ let input = input.clone(); let consumed = ime.clone();
                move |_, _, cx| { if input.read(cx).is_composing() { consumed.set(true); } }
            })
            // Input 把 Tab / Shift+Tab 绑成 IndentInline / OutdentInline（单行输入会
            // 冒泡给 Root 的焦点切换）；先在捕获阶段收编为范围循环并锁住输入框焦点。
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
        let cur_tray_h = self.navigation.search_panel.as_mut().map(|p| {
            if !(source_place.standalone || source_place.controls_in_filters) {
                p.v3.source_menu_open = false;
            }
            super::preview::reset_search_preview_fade_if_hidden(&mut p.v3, split_active);
            super::preview::sync_search_panel_height(&mut p.v3, target_tray_h, is_expanded, reduce_motion, now);
            p.v3.height_anim.value(now).clamp(0.0, tray_cap)
        }).unwrap_or(target_tray_h);
        if is_expanded || expand_prog > 0.005 || cur_tray_h > 0.5 {
            let source_bar = source_place.standalone.then(|| self.render_search_source_bar(&p, scope, has_text, source_filter, source_counts, external_pending, false, cx)).flatten();
            let filter_source_bar = source_place.controls_in_filters.then(|| self.render_search_source_bar(&p, scope, has_text, source_filter, source_counts, external_pending, true, cx)).flatten();
            let ext_banner = self.render_search_external_status_banner(
                &p, scope, has_text, &offline_repos, &failed_repos, external_error.as_deref(), cx,
            );
            let mut tray = v_flex().w_full().overflow_hidden().border_t_1().border_color(alpha_mul(p.divider, 0.8));
            if !is_few {
                tray = tray.child(h_flex().w_full().px(px(15.)).pb(px(11.)).items_center().justify_between().child(scopes));
            }
            if let Some(bar) = source_bar { tray = tray.child(bar); }
            if filters_open {
                tray = tray.child(
                    v_flex()
                        .id("sp:v3:filters-scroll")
                        .w_full()
                        .max_h(px(layout.filters_cap))
                        .overflow_y_scrollbar()
                        .child(self.render_search_v3_filters_panel(&filters, source_filter, filter_source_bar, cx)),
                );
            }
            if let Some(chips) = self.render_search_v3_active_chips(&filters, source_filter, source_place.active_chip, cx) { tray = tray.child(chips); }
            if let Some(banner) = ext_banner { tray = tray.child(banner); }
            if show_recents {
                tray = tray.child(self.render_search_v3_recents(cx));
            } else if let Some(body) = body {
                if split_active {
                    let right_w = width - left_pane_w;
                    let pane_h = split_pane_h;
                    let left = div()
                        .w(px(left_pane_w))
                        .flex_shrink_0()
                        .h(px(pane_h))
                        .child(v_flex().w_full().h_full().overflow_y_scrollbar().child(body));
                    let right = div()
                        .w(px(right_w))
                        .flex_shrink_0()
                        .h(px(pane_h))
                        .child(self.render_search_v3_preview(selected, &base_style, cx));
                    tray = tray.child(h_flex().w_full().items_start().border_t_1().border_color(alpha_mul(p.divider, 0.8)).child(left).child(right));
                } else {
                    tray = tray.child(div().w_full().max_h(px(body_max_h)).border_t_1().border_color(alpha_mul(p.divider, 0.8)).child(v_flex().w_full().max_h(px(body_max_h)).overflow_y_scrollbar().child(body)));
                }
            }
            if multi_mode {
                tray = tray.child(self.render_search_v3_multi_footer(checked_ids.len(), cx));
            } else if total_visible > 0 {
                if let Some(footer) = footer {
                    tray = tray.child(footer);
                }
            }
            let height_animating = (cur_tray_h - target_tray_h).abs() > 0.5 || !is_expanded;
            if expand_prog < 0.999 || height_animating {
                tray = tray.opacity(expand_prog).max_h(px(cur_tray_h));
            }
            shell = shell.child(tray);
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .bg(hsla(0., 0., 0., if p.is_dark { 0.44 } else { 0.20 } * prog))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_search_panel(window, cx);
                    }),
                )
                .child(shell),
        )
    }

    /// 结果列表：图像命中在前、剪藏命中（含正文摘要）在后，行高紧凑可滚动。
    #[allow(clippy::too_many_arguments)]
    fn search_results_body(
        &mut self,
        p: &crate::palette::Palette,
        window: &Window,
        base_style: &TextStyle,
        query: &str,
        left_pane_w: f32,
        multi_mode: bool,
        checked_ids: &[String],
        title_hits: &[ItemSummary],
        body_hits: &[BodyHit],
        order: &[usize],
        title_shown: usize,
        body_shown: usize,
        selected: usize,
        text_color: Hsla,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Div {
        let thumb_paths: Vec<Option<PathBuf>> = title_hits
            .iter()
            .take(title_shown)
            .map(|item| {
                if item.kind == ItemKind::Image {
                    if item.origin.is_some() {
                        self.external_thumb_for(item, 256)
                    } else {
                        self.thumb_for(&item.id, 256)
                    }
                } else {
                    None
                }
            })
            .collect();
        let image_count = order
            .iter()
            .take_while(|&&ix| title_hits[ix].kind == ItemKind::Image)
            .count();

        let clip_count = order.len() - image_count + body_shown;
        let show_headers = image_count > 0 && clip_count > 0 && (order.len() + body_shown) > 1;
        let mut list = v_flex().w_full().px(px(frame::SEARCH_RESULT_LIST_PAD_X)).pt(px(frame::SEARCH_RESULT_LIST_PAD_TOP)).pb(px(frame::SEARCH_RESULT_LIST_PAD_BOTTOM));
        if image_count > 0 {
            if show_headers {
                list = list.child(group_header(crate::i18n::t("图像"), image_count, p, true));
            }
            let grid_w = (left_pane_w - frame::SEARCH_RESULT_LIST_PAD_X * 2.0).max(180.0);
            list = list.child(self.render_search_image_grid(
                p, grid_w, title_hits, &thumb_paths, &order[..image_count], selected, multi_mode, checked_ids, cx,
            ));
        }
        for (flat, &ix) in order.iter().enumerate().skip(image_count) {
            if flat == image_count && show_headers {
                list = list.child(group_header(crate::i18n::t("剪藏"), clip_count, p, false));
            }
            let key = format!("sp:row:{flat}");
            let hover = self.hover_value(&key);
            let item = &title_hits[ix];
            let row = item_row(
                p, window, base_style, left_pane_w, &key, item, thumb_paths[ix].as_deref(), query, selected == flat, hover, text_color, accent,
            )
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                this.handle_search_row_click(flat, ev.click_count(), window, cx);
            }));
            list = list.child(row);
        }
        if body_shown > 0 && order.len() == image_count && show_headers {
            list = list.child(group_header(crate::i18n::t("剪藏"), body_shown, p, false));
        }
        for (ix, hit) in body_hits.iter().take(body_shown).enumerate() {
            let flat = order.len() + ix;
            let key = format!("sp:row:{flat}");
            let hover = self.hover_value(&key);
            let row = body_row(
                p, window, base_style, left_pane_w, &key, hit, query, selected == flat, hover, text_color, accent,
            );
            let row = row.on_hover(cx.listener({
                let key = key.clone();
                move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }
            }));
            let row = row.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                this.handle_search_row_click(flat, ev.click_count(), window, cx);
            }));
            list = list.child(row);
        }
        list
    }

    /// 极简底栏：仅在有结果时出现，只留键帽与「筛选全部」。
    fn search_footer(
        &mut self,
        p: &crate::palette::Palette,
        scope: PanelScope,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Div {
        let keycap = |label: &str| {
            div()
                .h(px(17.))
                .min_w(px(18.))
                .px(px(4.))
                .rounded(px(4.))
                .bg(p.subtle)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(p.text_secondary)
                .child(label.to_string())
        };
        let enter_key = div()
            .h(px(17.))
            .min_w(px(18.))
            .px(px(4.))
            .rounded(px(4.))
            .bg(p.subtle)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::CornerDownLeft, 10., p.text_secondary));
        let hints = h_flex()
            .gap(px(10.))
            .items_center()
            .text_size(px(11.5))
            .text_color(p.text_tertiary)
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(keycap("↑↓"))
                    .child(crate::i18n::t("选择")),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(enter_key)
                    .child(crate::i18n::t("打开")),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(keycap("Esc"))
                    .child(crate::i18n::t("关闭")),
            );

        let view_all_key = "sp:view-all";
        let hover = self.hover_value(view_all_key);
        let dest = match scope {
            PanelScope::All => crate::i18n::t("在列表中筛选全部"),
            PanelScope::Images => crate::i18n::t("在图像中筛选全部"),
            PanelScope::Clips => crate::i18n::t("在剪藏中筛选全部"),
        };
        let view_all = h_flex()
            .id(view_all_key)
            .gap(px(2.))
            .items_center()
            .cursor_pointer()
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(mix(accent, p.text, hover * 0.2))
            .child(dest)
            .child(icon_el(IconName::ChevronRight, 10.5, accent))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("sp:view-all", if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.panel_view_all_click(window, cx);
            }));

        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(frame::SEARCH_FOOTER_H))
            .px(px(20.))
            .gap(px(16.))
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(alpha_mul(p.divider, 0.8))
            .child(hints)
            .child(view_all)
    }
}

/// 展开态的极简单行提示（搜索中 / 无命中 / 错误），不撑大盒子。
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

fn group_header(label: &str, count: usize, p: &crate::palette::Palette, first: bool) -> Div {
    h_flex()
        .w_full()
        .px(px(8.))
        .pt(px(if first { 5. } else { 11. }))
        .pb(px(6.))
        .items_center()
        .justify_between()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.5))
        .text_color(p.text_tertiary)
        .child(label.to_string())
        .child(count.to_string())
}

/// 结果行的共同外壳：50×42 媒体 / 42×42 文档图标 + 两行文字 + 右侧极淡类型标记。
fn result_row(p: &crate::palette::Palette, id: &str, selected: bool, hover: f32) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .w_full()
        .px(px(frame::SEARCH_RESULT_ROW_PAD_X))
        .py(px(frame::SEARCH_RESULT_ROW_PAD_Y))
        .gap(px(frame::SEARCH_RESULT_ROW_GAP))
        .items_center()
        .rounded(px(RESULT_ROW_RADIUS))
        .bg(if selected {
            p.active
        } else {
            alpha_mul(p.hover, hover)
        })
        .cursor_pointer()
}

fn result_thumb(p: &crate::palette::Palette, item: &ItemSummary, path: Option<&Path>) -> Div {
    let placeholder = item
        .palette
        .first()
        .map(|hex| crate::palette::hex_to_hsla(hex))
        .unwrap_or(p.subtle);
    let mut thumb = div()
        .w(px(frame::SEARCH_RESULT_THUMB_W))
        .h(px(frame::SEARCH_RESULT_ROW_CONTENT_H))
        .flex_shrink_0()
        .rounded(px(RESULT_ICON_RADIUS))
        .border_1()
        .border_color(p.divider)
        .overflow_hidden()
        .bg(placeholder);
    if let Some(path) = path {
        thumb = thumb.child(
            crate::ui::widgets::asset_img(path)
                .size_full()
                .rounded(px(inner_border_radius(RESULT_ICON_RADIUS, 1.0)))
                .object_fit(ObjectFit::Cover),
        );
    }
    thumb
}



#[allow(clippy::too_many_arguments)]
fn item_row(
    p: &crate::palette::Palette,
    window: &Window,
    base_style: &TextStyle,
    left_pane_w: f32,
    id: &str,
    item: &ItemSummary,
    thumb: Option<&Path>,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle {
        color: text_color,
        ..base_style.clone()
    };
    title_style.font_size = px(RESULT_TITLE_SIZE).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let subtitle = single_line_text(&item_subtitle(item)).into_owned();
    let marker = single_line_text(&item_source_marker(item)).into_owned();
    let mut marker_style = base_style.clone();
    marker_style.font_size = px(RESULT_MARKER_SIZE).into();
    let marker_w = measure_line_width(window, &marker_style, &marker) + if selected { 16.0 } else { 0.0 };
    let title_max_w = frame::search_result_text_max_width(left_pane_w, if item.kind == ItemKind::Image { frame::SEARCH_RESULT_THUMB_W } else { frame::SEARCH_RESULT_ROW_CONTENT_H }, marker_w);
    let display_title = ellipsize_to_width(&item.title, title_max_w, |s| measure_line_width(window, &title_style, s));
    let prefix_len = display_title.strip_suffix('…').map_or(display_title.len(), str::len);
    let highlights = clamp_highlight_spans(title_highlight_spans(&display_title, query), prefix_len)
        .into_iter()
        .map(|(b, e)| (b..e, HighlightStyle { color: Some(accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
    let title = StyledText::new(display_title).with_default_highlights(&title_style, highlights);
    let media = if item.kind == ItemKind::Image {
        result_thumb(p, item, thumb)
    } else {
        result_doc_icon(p, item.kind)
    };

    result_row(p, id, selected, hover)
        .child(media)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(RESULT_TITLE_LH / RESULT_TITLE_SIZE))
                        .child(title),
                )
                .when(!subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(RESULT_SUBTITLE_SIZE))
                            .line_height(relative(RESULT_SUBTITLE_LH / RESULT_SUBTITLE_SIZE))
                            .text_color(p.text_tertiary)
                            .child(subtitle),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(5.))
                .items_center()
                .child(div().text_size(px(RESULT_MARKER_SIZE)).text_color(p.text_tertiary).child(marker))
                .when(selected, |d| d.child(icon_el(IconName::CornerDownLeft, 11., p.text_tertiary))),
        )
}

#[allow(clippy::too_many_arguments)]
fn body_row(
    p: &crate::palette::Palette,
    window: &Window,
    base_style: &TextStyle,
    left_pane_w: f32,
    id: &str,
    hit: &BodyHit,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle { color: text_color, ..base_style.clone() };
    title_style.font_size = px(RESULT_TITLE_SIZE).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let text_max_w = frame::search_result_text_max_width(left_pane_w, frame::SEARCH_RESULT_ROW_CONTENT_H, 24.0);
    let display_title = ellipsize_to_width(&hit.title, text_max_w, |s| measure_line_width(window, &title_style, s));
    let t_prefix = display_title.strip_suffix('…').map_or(display_title.len(), str::len);
    let title_highlights = clamp_highlight_spans(title_highlight_spans(&display_title, query), t_prefix)
        .into_iter()
        .map(|(b, e)| (b..e, HighlightStyle { color: Some(accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
    let title = StyledText::new(display_title).with_default_highlights(&title_style, title_highlights);

    let (raw_snippet, raw_spans) = split_snippet(&hit.snippet);
    let mut snippet_style = TextStyle { color: p.text_tertiary, ..base_style.clone() };
    snippet_style.font_size = px(RESULT_SUBTITLE_SIZE).into();
    let display_snippet = ellipsize_to_width(&raw_snippet, text_max_w, |s| measure_line_width(window, &snippet_style, s));
    let s_prefix = display_snippet.strip_suffix('…').map_or(display_snippet.len(), str::len);
    let snippet_highlights = clamp_highlight_spans(raw_spans, s_prefix)
        .into_iter()
        .map(|(b, e)| (b..e, HighlightStyle { color: Some(accent), font_weight: Some(FontWeight::MEDIUM), ..Default::default() }));
    let snippet = StyledText::new(display_snippet).with_default_highlights(&snippet_style, snippet_highlights);

    result_row(p, id, selected, hover)
        .child(result_doc_icon(p, ItemKind::Article))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(RESULT_TITLE_LH / RESULT_TITLE_SIZE))
                        .child(title),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(RESULT_SUBTITLE_LH / RESULT_SUBTITLE_SIZE))
                        .child(snippet),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(RESULT_MARKER_SIZE))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("剪藏")),
        )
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
