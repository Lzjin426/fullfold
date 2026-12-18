//! 四来源统一搜索面板的来源筛选条、来源标识与离线/失败状态反馈。

use super::*;
use super::frame;
use super::grid::single_line_text;
use crate::api::ItemSourceKind;
use crate::palette::with_alpha;
use gpui_kit::prelude::FluentBuilder;

pub(super) fn result_doc_icon(p: &crate::palette::Palette, kind: ItemKind) -> Div {
    let icon = if kind == ItemKind::Video {
        IconName::Video
    } else {
        IconName::BookOpen
    };
    div()
        .w(px(frame::SEARCH_RESULT_ROW_CONTENT_H))
        .h(px(frame::SEARCH_RESULT_ROW_CONTENT_H))
        .flex_shrink_0()
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .bg(p.raised)
        .border_1()
        .border_color(p.divider)
        .flex()
        .items_center()
        .justify_center()
        .child(icon_el(icon, crate::ui::metrics::ICON_LARGE, p.text_secondary))
}

pub(super) fn item_subtitle(item: &ItemSummary) -> String {
    if item.kind == ItemKind::Image {
        if let Some(origin) = &item.origin {
            let badge = crate::state::external_search::source_badge(origin);
            return if origin.folder.is_empty() {
                badge
            } else {
                format!("{badge} · {}", origin.folder)
            };
        }
        let dims = format!("{} × {}", item.width, item.height);
        let ext = item.ext.to_uppercase();
        if ext.is_empty() {
            dims
        } else {
            format!("{dims} · {ext}")
        }
    } else {
        let site = crate::site_name(item.source_url.as_deref()).unwrap_or_default();
        let excerpt = item.excerpt.as_deref().unwrap_or("").trim();
        match (site.is_empty(), excerpt.is_empty()) {
            (false, false) => format!("{site} · {excerpt}"),
            (false, true) => site,
            (true, false) => excerpt.to_string(),
            (true, true) => String::new(),
        }
    }
}

/// 结果行右侧简洁来源标识（区分 Fullfold / Quiet / Obsidian / 本机 / 剪藏）。
pub(super) fn item_source_marker(item: &ItemSummary) -> String {
    if item.kind != ItemKind::Image {
        return crate::i18n::t("剪藏").to_string();
    }
    match item.origin.as_ref().map(|o| o.source) {
        None | Some(ItemSourceKind::Internal) => "Fullfold".to_string(),
        Some(ItemSourceKind::Quiet) => "Quiet".to_string(),
        Some(ItemSourceKind::Obsidian) => "Obsidian".to_string(),
        Some(ItemSourceKind::Folder) => crate::i18n::t("本机").to_string(),
        Some(ItemSourceKind::Eagle) => "Eagle".to_string(),
    }
}

/// 搜索面板来源筛选行摆放：少量结果不留独立来源行；筛选面板展开时来源切换收进筛选区；
/// 独立来源行隐藏且已选来源时用紧凑筛选 chip 提供清除入口。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SearchSourceRowPlacement {
    pub standalone: bool,
    pub controls_in_filters: bool,
    pub active_chip: bool,
}

pub(crate) fn search_source_row_placement(
    scope: PanelScope,
    has_text: bool,
    total_visible: usize,
    distinct_groups: usize,
    show_recents: bool,
    filters_open: bool,
    active_filter: PanelSourceFilter,
) -> SearchSourceRowPlacement {
    let eligible = scope != PanelScope::Clips && has_text && !show_recents;
    let few = total_visible < 3 || distinct_groups <= 1;
    let standalone = eligible && !few && !filters_open;
    SearchSourceRowPlacement {
        standalone,
        controls_in_filters: eligible && filters_open,
        active_chip: active_filter != PanelSourceFilter::All
            && !standalone
            && scope != PanelScope::Clips,
    }
}

impl AppView {
    /// 来源筛选下拉条（共享下拉 primitives；保留少结果收起/筛选内嵌/外部只读与计数）。
    pub(super) fn render_search_source_bar(
        &mut self,
        p: &crate::palette::Palette,
        scope: PanelScope,
        has_text: bool,
        active_filter: PanelSourceFilter,
        counts: [(PanelSourceFilter, usize); 6],
        external_pending: bool,
        embedded: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if scope == PanelScope::Clips || !has_text {
            return None;
        }
        let repos = self.external_search_repos();
        let has_external_hits = counts
            .iter()
            .any(|(filter, count)| !matches!(filter, PanelSourceFilter::All | PanelSourceFilter::Local) && *count > 0);
        if repos.is_empty() && !has_external_hits && active_filter == PanelSourceFilter::All {
            return None;
        }
        let mounted_kind = |filter: PanelSourceFilter| -> bool {
            match filter {
                PanelSourceFilter::All | PanelSourceFilter::Local => true,
                PanelSourceFilter::Quiet => repos
                    .iter()
                    .any(|r| r.kind == fullfold_core::config::settings::ExternalRepoKind::Quiet),
                PanelSourceFilter::Obsidian => repos
                    .iter()
                    .any(|r| r.kind == fullfold_core::config::settings::ExternalRepoKind::Obsidian),
                PanelSourceFilter::Folder => repos
                    .iter()
                    .any(|r| r.kind == fullfold_core::config::settings::ExternalRepoKind::Folder),
                PanelSourceFilter::Eagle => repos
                    .iter()
                    .any(|r| r.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle),
            }
        };
        let menu_open = self
            .navigation
            .search_panel
            .as_ref()
            .is_some_and(|panel| panel.v3.source_menu_open && !panel.closing);
        let s = crate::ui::settings_modal::SettingsStyle::for_palette(p.is_dark);
        let trigger_key = "sp:src:select";
        let trigger_hover = self.hover_value(trigger_key);
        let active_count = counts
            .iter()
            .find(|(filter, _)| *filter == active_filter)
            .map(|(_, count)| *count)
            .unwrap_or(0);
        let trigger = crate::ui::select::select_box(&s, trigger_key, true, trigger_hover)
            .flex_shrink_0()
            .cursor_pointer()
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(active_filter.label()),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.text_tertiary)
                    .child(active_count.to_string()),
            )
            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(trigger_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(panel) = this.navigation.search_panel.as_mut() {
                    panel.v3.source_menu_open = !panel.v3.source_menu_open;
                }
                cx.notify();
            }));
        let mut select_wrap = div().relative().flex_shrink_0().child(trigger);
        if menu_open {
            let mut menu = crate::ui::select::select_menu_panel(&s);
            for (filter, count) in counts {
                if !mounted_kind(filter) && count == 0 && active_filter != filter {
                    continue;
                }
                let key = match filter {
                    PanelSourceFilter::All => "sp:src:all",
                    PanelSourceFilter::Local => "sp:src:local",
                    PanelSourceFilter::Quiet => "sp:src:quiet",
                    PanelSourceFilter::Obsidian => "sp:src:obsidian",
                    PanelSourceFilter::Folder => "sp:src:folder",
                    PanelSourceFilter::Eagle => "sp:src:eagle",
                };
                let active = active_filter == filter;
                let hover = self.hover_value(key);
                menu = menu.child(
                    crate::ui::select::select_menu_row(&s, key, active, hover)
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .text_color(if active { s.text_strong } else { s.text })
                        .child(div().flex_1().whitespace_nowrap().child(filter.label()))
                        .child(div().text_size(px(10.5)).text_color(s.text3).child(count.to_string()))
                        .when(active, |d| d.child(icon_el(IconName::Check, 12., s.text_strong)))
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if let Some(panel) = this.navigation.search_panel.as_mut() {
                                panel.v3.source_menu_open = false;
                            }
                            this.set_search_panel_source_filter(filter, window, cx);
                        })),
                );
            }
            select_wrap = select_wrap.child(
                deferred(crate::ui::select::select_menu_overlay(&s, menu)).with_priority(2),
            );
        }
        let mut bar = h_flex().w_full().gap(px(4.)).flex_wrap().items_center();
        if !embedded {
            bar = bar
                .px(px(14.))
                .py(px(7.))
                .border_t_1()
                .border_color(alpha_mul(p.divider, 0.7));
        }
        bar = bar.child(select_wrap);
        if active_filter != PanelSourceFilter::All {
            let key = "sp:src:clear";
            let hover = self.hover_value(key);
            bar = bar.child(
                h_flex()
                    .id(key)
                    .h(px(24.))
                    .px(px(8.))
                    .gap(px(4.))
                    .rounded(px(7.))
                    .bg(alpha_mul(p.hover, hover))
                    .items_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 10., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(mix(p.text_secondary, p.text, hover))
                            .child(crate::i18n::t("清除来源")),
                    )
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.set_search_panel_source_filter(PanelSourceFilter::All, window, cx);
                    })),
            );
        }
        if external_pending {
            bar = bar.child(
                div()
                    .ml(px(6.))
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("正在同步外部来源…")),
            );
        }
        Some(bar)
    }

    /// 已选来源的紧凑可清除筛选 chip（独立来源行隐藏时展示）。
    pub(super) fn render_search_source_active_chip(
        &self,
        source_filter: PanelSourceFilter,
        p: &crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::Stateful<Div>> {
        if source_filter == PanelSourceFilter::All {
            return None;
        }
        let key = "sp:chip:src";
        let hover = self.hover_value(key);
        Some(
            div()
                .id(key)
                .h(px(24.))
                .px(px(8.))
                .gap(px(4.))
                .rounded(px(6.))
                .bg(alpha_mul(p.hover, hover))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(mix(p.text_secondary, p.text, hover))
                .child(source_filter.label())
                .child(icon_el(IconName::X, 10., p.text_tertiary))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(key, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.set_search_panel_source_filter(PanelSourceFilter::All, window, cx);
                })),
        )
    }

    /// 离线来源 / 同步失败 / 外部搜索异常反馈条（带「重试」按钮，不阻塞本地结果）。
    pub(super) fn render_search_external_status_banner(
        &mut self,
        p: &crate::palette::Palette,
        scope: PanelScope,
        has_text: bool,
        offline_repos: &[String],
        failed_repos: &[String],
        external_error: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if scope == PanelScope::Clips || !has_text {
            return None;
        }
        let mut parts: Vec<String> = Vec::new();
        if !offline_repos.is_empty() {
            parts.push(crate::i18n::tf(
                "{names} 已离线或无法读取，结果不含此来源。",
                &[("names", offline_repos.join("、"))],
            ));
        }
        if !failed_repos.is_empty() {
            parts.push(crate::i18n::tf(
                "{names} 同步失败，暂未包含最新结果。",
                &[("names", failed_repos.join("、"))],
            ));
        }
        if let Some(err) = external_error {
            parts.push(crate::i18n::tf(
                "外部来源搜索失败（{err}），当前仅显示本地结果。",
                &[("err", err.to_string())],
            ));
        }
        if parts.is_empty() {
            return None;
        }
        let retry_hover = self.hover_value("sp:ext:retry");
        Some(
            h_flex()
                .w_full()
                .px(px(14.))
                .py(px(7.))
                .gap(px(8.))
                .items_center()
                .justify_between()
                .bg(p.subtle)
                .border_t_1()
                .border_color(alpha_mul(p.divider, 0.7))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(6.))
                        .items_center()
                        .child(icon_el(IconName::CircleAlert, 13., p.text_tertiary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(single_line_text(&parts.join(" ")).into_owned()),
                        ),
                )
                .child(
                    div()
                        .id("sp:ext:retry")
                        .flex_shrink_0()
                        .h(px(22.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .bg(if retry_hover > 0.01 {
                            alpha_mul(p.hover, retry_hover)
                        } else {
                            p.raised
                        })
                        .border_1()
                        .border_color(p.border)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(p.text)
                        .child(crate::i18n::t("重试"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("sp:ext:retry", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.retry_search_panel_external(window, cx);
                        })),
                ),
        )
    }

    /// 按来源筛选后当前来源无命中（但其它来源有命中）时的空态与一键重置按钮。
    pub(super) fn render_filtered_empty_state(
        &mut self,
        p: &crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover = self.hover_value("sp:src:reset");
        v_flex()
            .w_full()
            .py(px(frame::SEARCH_FILTERED_EMPTY_PAD_Y))
            .gap(px(frame::SEARCH_FILTERED_EMPTY_GAP))
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.44))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("当前来源没有匹配结果")),
            )
            .child(
                div()
                    .id("sp:src:reset")
                    .h(px(frame::SEARCH_FILTERED_EMPTY_RESET_H))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(if hover > 0.01 {
                        alpha_mul(p.hover, hover)
                    } else {
                        p.subtle
                    })
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text)
                    .child(crate::i18n::t("查看全部来源"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:src:reset", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.set_search_panel_source_filter(PanelSourceFilter::All, window, cx);
                    })),
            )
    }

    /// 切换搜索面板来源筛选（不重新发查询，即时过滤已有合并命中并保持输入框焦点）。
    pub fn set_search_panel_source_filter(
        &mut self,
        filter: PanelSourceFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        panel.v3.source_menu_open = false;
        panel.source_filter = filter;
        panel.selected = 0;
        panel.rebuild_title_hits();
        let fh = panel.input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    /// 重试外部来源搜索（清掉当前失败/离线标记并重新发起后台查询）。
    pub fn retry_search_panel_external(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self
            .navigation
            .search_panel
            .as_ref()
            .map(|p| effective_panel_query(&p.query, p.scope).1.trim().to_string())
        else { return; };
        if let Some(panel) = self.navigation.search_panel.as_ref() {
            let fh = panel.input.read(cx).focus_handle(cx);
            fh.focus(window, cx);
        }
        self.external_search.synced_repos.clear();
        self.request_panel_external_search(&text);
        cx.notify();
    }
}
