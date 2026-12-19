//! 顶栏工具（清空/筛选/多选/预览）与分类行（6 类型 tabs + 计数 + 右端来源下拉）。

use gpui_kit::prelude::FluentBuilder;

use super::*;

pub(super) fn type_tab_id(tab: PanelType) -> &'static str {
    match tab {
        PanelType::All => "sp:type:all",
        PanelType::Image => "sp:type:image",
        PanelType::Article => "sp:type:article",
        PanelType::Video => "sp:type:video",
        PanelType::Annotation => "sp:type:annotation",
        PanelType::Folder => "sp:type:folder",
    }
}

impl AppView {
    /// 顶栏右侧工具组；收起态只留最近搜索图标 + Esc。
    pub(super) fn render_search_bar_tools(
        &self,
        is_expanded: bool,
        raw_has_text: bool,
        filters_active: bool,
        multi_mode: bool,
        multi_available: bool,
        preview_open: bool,
        has_hits: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        if !is_expanded {
            return h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(4.))
                .child(
                    h_flex()
                        .id("sp:idle:history")
                        .w(px(28.))
                        .h(px(29.))
                        .rounded(px(6.))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|h| h.bg(p.subtle))
                        .child(icon_el(IconName::RotateCcw, 15., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_search_panel_history(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("sp:idle:esc")
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .hover(|h| h.bg(p.subtle).text_color(p.text))
                        .child("Esc")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_search_panel(window, cx);
                        })),
                );
        }

        let tool_btn = |id: &'static str, active: bool, hover: f32| {
            h_flex()
                .id(id)
                .h(px(29.))
                .min_w(px(29.))
                .px(px(7.))
                .gap(px(5.))
                .rounded(px(7.))
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(12.))
                .when(active, |d| {
                    d.bg(p.accent_soft)
                        .text_color(p.accent)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!active, |d| {
                    d.text_color(mix(p.text_secondary, p.text, hover))
                        .when(hover > 0.01, |d| d.bg(alpha_mul(p.hover, hover)))
                })
        };
        let icon_color = |active: bool| if active { p.accent } else { p.text_tertiary };

        let mut tools = h_flex().flex_shrink_0().items_center().gap(px(4.));
        // 清空按钮始终占位（空输入时不可见），避免工具组左右抖动。
        let clear = div()
            .id("sp:clear")
            .w(px(27.))
            .h(px(29.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .when(raw_has_text, |d| {
                d.cursor_pointer()
                    .hover(|h| h.bg(p.subtle))
                    .child(icon_el(IconName::CircleX, 16., p.text_tertiary))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.clear_search_panel_query(window, cx);
                    }))
            })
            .when(!raw_has_text, |d| d.opacity(0.));
        tools = tools
            .child(clear)
            .child(div().w(px(1.)).h(px(17.)).bg(p.divider).mx(px(1.)));

        let filter_hover = self.hover_value("sp:filters-btn");
        let filters_btn = tool_btn("sp:filters-btn", filters_active, filter_hover)
            .child(icon_el(
                IconName::SlidersHorizontal,
                16.,
                if filters_active { p.accent } else { p.text_tertiary },
            ))
            .child(crate::i18n::t("筛选"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("sp:filters-btn", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, _| {
                if let Some(panel) = this.navigation.search_panel.as_mut() {
                    panel.v3.mark_popup_trigger_pressed();
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let mut need_prefetch = false;
                let opened = if let Some(panel) = this.navigation.search_panel.as_mut() {
                    let was_open = panel.v3.filters_open;
                    panel.v3.filters_open = !was_open && !panel.closing;
                    if panel.v3.filters_open {
                        panel.v3.source_menu_open = false;
                        panel.v3.batch_popup = None;
                        let empty = effective_panel_query(&panel.query, panel.scope).1.trim().is_empty();
                        need_prefetch = empty && !panel.has_browse_criteria();
                    } else if was_open {
                        let empty = effective_panel_query(&panel.query, panel.scope).1.trim().is_empty();
                        if empty && !panel.has_browse_criteria() {
                            panel.clear_loaded_results();
                        }
                    }
                    panel.v3.filters_open
                } else {
                    false
                };
                if opened && need_prefetch {
                    // 空词「最近搜索」打开筛选浮层：预取真实全库计数（不切换最近视图）。
                    this.run_search_panel_query(cx);
                    return;
                }
                if !opened {
                    let fh = this
                        .navigation
                        .search_panel
                        .as_ref()
                        .map(|panel| panel.input.read(cx).focus_handle(cx));
                    if let Some(fh) = fh {
                        fh.focus(window, cx);
                    }
                }
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        let filters_btn = filters_btn.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.search_filter_btn.clone(),
        ));
        tools = tools.child(filters_btn);

        if multi_available {
            let multi_hover = self.hover_value("sp:multi-btn");
            tools = tools.child(
                tool_btn("sp:multi-btn", multi_mode, multi_hover)
                    .child(icon_el(IconName::ListChecks, 16., icon_color(multi_mode)))
                    .child(if multi_mode {
                        crate::i18n::t("完成")
                    } else {
                        crate::i18n::t("多选")
                    })
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:multi-btn", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let mut reload = false;
                        if let Some(panel) = this.navigation.search_panel.as_mut() {
                            let empty_query =
                                effective_panel_query(&panel.query, panel.scope).1.trim().is_empty();
                            let next = !panel.v3.multi_mode;
                            let type_changed = panel.type_tab != PanelType::Image;
                            panel.v3.multi_mode = next;
                            panel.v3.checked_ids.clear();
                            panel.v3.batch_popup = None;
                            panel.v3.filters_open = false;
                            panel.v3.source_menu_open = false;
                            panel.type_tab = PanelType::Image;
                            panel.selected = 0;
                            reload = empty_query && (next || type_changed);
                        }
                        if reload {
                            this.run_search_panel_query(cx);
                        } else {
                            cx.notify();
                        }
                    })),
            );
        }
        if has_hits {
            let split_hover = self.hover_value("sp:split-btn");
            tools = tools.child(
                tool_btn("sp:split-btn", preview_open, split_hover)
                    .child(icon_el(IconName::PanelRight, 16., icon_color(preview_open)))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:split-btn", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_search_panel_preview(cx);
                    })),
            );
        }
        tools
    }

    /// 分类行：全部/图片/文章/视频/批注/文件夹（带计数，0 隐藏）+ 右端来源下拉。
    pub(super) fn render_search_type_tabs(
        &mut self,
        p: &crate::palette::Palette,
        scope: PanelScope,
        has_text: bool,
        counts: [usize; 6],
        type_tab: PanelType,
        source_filter: PanelSourceFilter,
        source_counts: [(PanelSourceFilter, usize); 6],
        external_pending: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex()
            .w_full()
            .px(px(15.))
            .pb(px(11.))
            .gap(px(3.))
            .items_center();
        for tab in PanelType::TABS {
            let count = model::panel_type_count(&counts, tab);
            let active = type_tab == tab;
            if !active && count == 0 {
                continue;
            }
            let key = type_tab_id(tab);
            let hover = self.hover_value(key);
            let mut btn = h_flex()
                .id(key)
                .h(px(27.))
                .px(px(11.))
                .gap(px(4.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .text_size(px(12.5))
                .line_height(relative(1.))
                .when(active, |d| {
                    d.bg(p.raised)
                        .border_1()
                        .border_color(p.divider)
                        .shadow(crate::ui::widgets::card_shadow(p.is_dark))
                        .text_color(p.text)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |d| {
                    d.bg(alpha_mul(p.subtle, hover))
                        .text_color(mix(p.text_secondary, p.text, hover))
                        .font_weight(FontWeight::MEDIUM)
                })
                .child(tab.label());
            if count > 0 {
                btn = btn.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(p.text_tertiary)
                        .child(count.to_string()),
                );
            }
            let btn = btn.on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }));
            let btn = btn.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_search_panel_type(tab, cx);
            }));
            row = row.child(btn);
        }
        if let Some(select) = self.render_search_source_select(
            p,
            scope,
            has_text,
            source_filter,
            source_counts,
            external_pending,
            cx,
        ) {
            row = row.child(div().flex_1()).child(select);
        }
        row
    }
}
