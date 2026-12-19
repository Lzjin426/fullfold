//! 组合筛选浮层与激活条件芯片（第四版精修稿：网站/色彩/方向/像素/格式/收藏时间/评分 + 来源库）。

use gpui_kit::prelude::FluentBuilder;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilterField {
    Site(FilterSite),
    Color(ColorBucket),
    Orientation(ImageOrientation),
    Size(ImageSizeBucket),
    Ext(&'static str),
    Time(FilterTime),
    Rating(FilterRating),
}

fn filter_opt_btn(
    id: String,
    label: impl Into<SharedString>,
    active: bool,
    p: &crate::palette::Palette,
    cx: &mut Context<AppView>,
    handler: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .px(px(7.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.))
        .whitespace_nowrap()
        .when(active, |d| d.bg(p.active).text_color(p.text).font_weight(FontWeight::MEDIUM))
        .when(!active, |d| {
            d.text_color(p.text_secondary)
                .hover(|h| h.bg(p.subtle).text_color(p.text))
        })
        .child(label.into())
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| handler(this, cx)))
}

fn filter_row(label: &'static str, controls: impl IntoElement, p: &crate::palette::Palette) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .gap(px(4.))
        .py(px(7.))
        .border_t_1()
        .border_color(alpha_mul(p.divider, 0.8))
        .child(
            div()
                .w(px(54.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(p.text_tertiary)
                .child(label),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .flex_wrap()
                .gap(px(3.))
                .items_center()
                .child(controls),
        )
}

/// 已激活筛选芯片行的估算高度（px16 pb10 + 28px 芯片换行）。
pub(super) fn search_active_chips_height(
    width: f32,
    filters: &PanelFilters,
    source_filter: PanelSourceFilter,
) -> f32 {
    if !filters.is_active() && source_filter == PanelSourceFilter::All {
        return 0.0;
    }
    let mut widths: Vec<f32> = Vec::new();
    let chip = |label: &str| 18.0 + 4.0 + 10.5 + crate::ui::menu::est_text_width(label, 12.);
    if source_filter != PanelSourceFilter::All {
        widths.push(chip(source_filter.label()));
    }
    if let Some(site) = filters.site {
        widths.push(chip(site.label()));
    }
    if let Some(color) = filters.color {
        widths.push(chip(color.label()));
    }
    if let Some(o) = filters.orientation {
        widths.push(chip(o.label()));
    }
    if let Some(s) = filters.size {
        widths.push(chip(s.label()));
    }
    if let Some(e) = filters.ext {
        widths.push(chip(e));
    }
    if let Some(time) = filters.time {
        widths.push(chip(time.label()));
    }
    if let Some(r) = filters.rating {
        widths.push(chip(r.label()));
    }
    widths.push(crate::ui::menu::est_text_width(crate::i18n::t("清除筛选"), 12.));
    let avail = (width - 32.0).max(80.0);
    11.0 + crate::ui::menu::wrapped_height(widths.into_iter(), avail, 29.0, 7.0, 7.0)
}

impl AppView {
    fn toggle_search_filter(&mut self, field: FilterField, cx: &mut Context<Self>) {
        {
            let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
            let image_only = !matches!(field, FilterField::Site(_));
            match field {
                FilterField::Site(v) => {
                    panel.v3.filters.site = (panel.v3.filters.site != Some(v)).then_some(v);
                }
                FilterField::Color(v) => {
                    panel.v3.filters.color = (panel.v3.filters.color != Some(v)).then_some(v);
                }
                FilterField::Orientation(v) => {
                    panel.v3.filters.orientation =
                        (panel.v3.filters.orientation != Some(v)).then_some(v);
                }
                FilterField::Size(v) => {
                    panel.v3.filters.size = (panel.v3.filters.size != Some(v)).then_some(v);
                }
                FilterField::Ext(v) => {
                    panel.v3.filters.ext = (panel.v3.filters.ext != Some(v)).then_some(v);
                }
                FilterField::Time(v) => {
                    panel.v3.filters.time = (panel.v3.filters.time != Some(v)).then_some(v);
                }
                FilterField::Rating(v) => {
                    panel.v3.filters.rating = (panel.v3.filters.rating != Some(v)).then_some(v);
                }
            }
            if image_only {
                // 精修稿：除 网站/来源库 外的条件都属于图片筛选，自动切到「图片」标签。
                panel.v3.note_image_filter_tab(panel.type_tab);
                panel.type_tab = PanelType::Image;
                if !panel.v3.multi_mode {
                    panel.v3.checked_ids.clear();
                }
            }
            panel.selected = 0;
        }
        self.refresh_search_panel_filter_results(cx);
    }

    pub(super) fn set_search_filter_site(&mut self, v: Option<FilterSite>, cx: &mut Context<Self>) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.v3.filters.site = v;
            panel.selected = 0;
        }
        self.refresh_search_panel_filter_results(cx);
    }

    pub(super) fn set_search_source_from_popup(
        &mut self,
        filter: Option<PanelSourceFilter>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.source_filter = filter.unwrap_or(PanelSourceFilter::All);
            panel.selected = 0;
        }
        self.refresh_search_panel_filter_results(cx);
    }

    pub(super) fn clear_one_search_filter(&mut self, key: &str, cx: &mut Context<Self>) {
        {
            let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
            match key {
                "source" => panel.source_filter = PanelSourceFilter::All,
                "site" => panel.v3.filters.site = None,
                "color" => panel.v3.filters.color = None,
                "orientation" => panel.v3.filters.orientation = None,
                "size" => panel.v3.filters.size = None,
                "ext" => panel.v3.filters.ext = None,
                "time" => panel.v3.filters.time = None,
                "rating" => panel.v3.filters.rating = None,
                _ => {}
            }
            panel.selected = 0;
        }
        self.refresh_search_panel_filter_results(cx);
    }

    pub(super) fn reset_search_panel_filters(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.v3.filters.clear();
            panel.source_filter = PanelSourceFilter::All;
            panel.selected = 0;
        }
        self.refresh_search_panel_filter_results(cx);
    }

    pub(super) fn close_search_filter_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.v3.filters_open = false;
            let empty = effective_panel_query(&panel.query, panel.scope).1.trim().is_empty();
            if empty && !panel.has_browse_criteria() {
                panel.clear_loaded_results();
            }
            let fh = panel.input.read(cx).focus_handle(cx);
            fh.focus(window, cx);
        }
        cx.notify();
    }

    /// 点击面板空白/遮罩时只收起最上层的筛选或批量浮层；返回是否收起了浮层。
    pub(super) fn dismiss_search_panel_popups(&mut self, cx: &mut Context<Self>) -> bool {
        let mut dismissed = false;
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            if panel.v3.filters_open {
                panel.v3.filters_open = false;
                let empty = effective_panel_query(&panel.query, panel.scope).1.trim().is_empty();
                if empty && !panel.has_browse_criteria() {
                    panel.clear_loaded_results();
                }
                dismissed = true;
            }
            if panel.v3.batch_popup.take().is_some() {
                dismissed = true;
            }
        }
        if dismissed {
            cx.notify();
        }
        dismissed
    }

    /// 组合筛选浮层（绝对定位在面板右上，不推挤内容）。
    pub(super) fn render_search_filter_popup(
        &self,
        p: &crate::palette::Palette,
        result_count: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let filters = self
            .navigation
            .search_panel
            .as_ref()
            .map(|panel| panel.v3.filters.clone())
            .unwrap_or_default();
        let source_filter = self
            .navigation
            .search_panel
            .as_ref()
            .map(|panel| panel.source_filter)
            .unwrap_or(PanelSourceFilter::All);

        let reset_hover = self.hover_value("sp:f:reset");
        let mut root = v_flex().w_full().gap(px(2.));
        root = root.child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .mb(px(10.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::t("筛选条件")),
                )
                .child(
                    div()
                        .id("sp:f:reset")
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(if reset_hover > 0.01 { p.text } else { p.text_secondary })
                        .hover(|h| h.text_color(p.text))
                        .child(crate::i18n::t("重置"))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("sp:f:reset", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.reset_search_panel_filters(cx);
                        })),
                )
                .child(
                    div()
                        .id("sp:f:close")
                        .w(px(22.))
                        .h(px(22.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|h| h.bg(p.hover))
                        .child(icon_el(IconName::X, 12., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_search_filter_popup(window, cx);
                        })),
                ),
        );

        // 来源库（点击同样作为筛选条件，重置一并清除）。
        let mut lib_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, filter) in PanelSourceFilter::ALL_OPTIONS.iter().copied().enumerate() {
            let active = source_filter == filter;
            let next = (filter == PanelSourceFilter::All || active).then_some(None).unwrap_or(Some(filter));
            let label = if filter == PanelSourceFilter::All {
                crate::i18n::t("全部")
            } else {
                filter.label()
            };
            lib_row = lib_row.child(filter_opt_btn(
                format!("sp:f:lib:{ix}"),
                label,
                active,
                p,
                cx,
                move |this, cx| this.set_search_source_from_popup(next, cx),
            ));
        }
        root = root.child(filter_row(crate::i18n::t("来源库"), lib_row, &p));

        // 网站
        let mut site_row = h_flex().flex_wrap().gap(px(3.));
        let site_all_active = filters.site.is_none();
        site_row = site_row.child(filter_opt_btn(
            "sp:f:site:all".into(),
            crate::i18n::t("全部"),
            site_all_active,
            p,
            cx,
            |this, cx| this.set_search_filter_site(None, cx),
        ));
        for (ix, v) in FilterSite::ALL.iter().copied().enumerate() {
            let active = filters.site == Some(v);
            site_row = site_row.child(filter_opt_btn(
                format!("sp:f:site:{ix}"),
                v.label(),
                active,
                p,
                cx,
                move |this, cx| {
                    let next = this
                        .navigation
                        .search_panel
                        .as_ref()
                        .is_some_and(|panel| panel.v3.filters.site != Some(v))
                        .then_some(Some(v))
                        .unwrap_or(None);
                    this.set_search_filter_site(next, cx);
                },
            ));
        }
        root = root.child(filter_row(crate::i18n::t("网站"), site_row, &p));

        // 色彩（7 个色点 + 选中勾）
        let mut color_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, v) in ColorBucket::ALL.iter().copied().enumerate() {
            let active = filters.color == Some(v);
            let dot = div()
                .w(px(19.))
                .h(px(19.))
                .rounded_full()
                .bg(crate::palette::hex_to_hsla(v.swatch()))
                .border_1()
                .border_color(p.divider)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .when(active, |d| {
                    d.child(icon_el(IconName::Check, 13., crate::palette::with_alpha(0xFFFFFF, 1.0)))
                });
            color_row = color_row.child(
                div()
                    .id(format!("sp:f:color:{ix}"))
                    .p(px(3.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if active { p.text_tertiary } else { p.divider })
                    .cursor_pointer()
                    .hover(|h| h.bg(p.subtle))
                    .child(dot)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_search_filter(FilterField::Color(v), cx);
                    })),
            );
        }
        root = root.child(filter_row(crate::i18n::t("色彩"), color_row, &p));

        // 方向
        let mut orient_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, v) in ImageOrientation::ALL.iter().copied().enumerate() {
            orient_row = orient_row.child(filter_opt_btn(
                format!("sp:f:orient:{ix}"),
                v.label(),
                filters.orientation == Some(v),
                p,
                cx,
                move |this, cx| this.toggle_search_filter(FilterField::Orientation(v), cx),
            ));
        }
        root = root.child(filter_row(crate::i18n::t("方向"), orient_row, &p));

        // 像素
        let mut size_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, v) in ImageSizeBucket::ALL.iter().copied().enumerate() {
            size_row = size_row.child(filter_opt_btn(
                format!("sp:f:size:{ix}"),
                v.label(),
                filters.size == Some(v),
                p,
                cx,
                move |this, cx| this.toggle_search_filter(FilterField::Size(v), cx),
            ));
        }
        root = root.child(filter_row(crate::i18n::t("像素"), size_row, &p));

        // 格式
        let mut ext_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, ext) in FILTER_EXTS.iter().copied().enumerate() {
            ext_row = ext_row.child(filter_opt_btn(
                format!("sp:f:ext:{ix}"),
                ext,
                filters.ext == Some(ext),
                p,
                cx,
                move |this, cx| this.toggle_search_filter(FilterField::Ext(ext), cx),
            ));
        }
        root = root.child(filter_row(crate::i18n::t("格式"), ext_row, &p));

        // 收藏时间
        let mut time_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, v) in FilterTime::ALL.iter().copied().enumerate() {
            time_row = time_row.child(filter_opt_btn(
                format!("sp:f:time:{ix}"),
                v.label(),
                filters.time == Some(v),
                p,
                cx,
                move |this, cx| this.toggle_search_filter(FilterField::Time(v), cx),
            ));
        }
        root = root.child(filter_row(crate::i18n::t("收藏时间"), time_row, &p));

        // 评分
        let mut rating_row = h_flex().flex_wrap().gap(px(3.));
        for (ix, v) in FilterRating::ALL.iter().copied().enumerate() {
            rating_row = rating_row.child(filter_opt_btn(
                format!("sp:f:rating:{ix}"),
                v.label(),
                filters.rating == Some(v),
                p,
                cx,
                move |this, cx| this.toggle_search_filter(FilterField::Rating(v), cx),
            ));
        }
        root = root.child(filter_row(crate::i18n::t("评分"), rating_row, &p));

        root = root
            .child(div().w_full().h(px(1.)).bg(p.divider).mt(px(14.)).mb(px(10.)))
            .child(
                h_flex()
                    .id("sp:f:show-all")
                    .w_full()
                    .h(px(31.))
                    .rounded(px(8.))
                    .bg(p.text)
                    .items_center()
                    .justify_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.canvas)
                    .hover(|h| h.opacity(0.88))
                    .child(icon_el(IconName::Check, 13., p.canvas))
                    .child(crate::i18n::tf(
                        "查看 {n} 条结果",
                        &[("n", result_count.to_string())],
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_search_filter_popup(window, cx);
                    })),
            );
        root
    }

    /// 已激活筛选条件（分类行下方 chips + 一键清除筛选）。
    pub(super) fn render_search_active_chips(
        &self,
        p: &crate::palette::Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let panel = self.navigation.search_panel.as_ref()?;
        let filters = &panel.v3.filters;
        let source_filter = panel.source_filter;
        if !filters.is_active() && source_filter == PanelSourceFilter::All {
            return None;
        }
        let chip = |id: String, label: String, key: &'static str| {
            h_flex()
                .id(id)
                .h(px(29.))
                .px(px(9.))
                .gap(px(4.))
                .rounded(px(7.))
                .bg(p.raised)
                .border_1()
                .border_color(p.divider)
                .items_center()
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(p.text)
                .hover(|h| h.bg(p.subtle))
                .child(label)
                .child(icon_el(IconName::X, 10.5, p.text_tertiary))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.clear_one_search_filter(key, cx);
                }))
        };
        let mut row = h_flex()
            .w_full()
            .px(px(16.))
            .pt(px(1.))
            .pb(px(10.))
            .gap(px(7.))
            .items_center()
            .flex_wrap();
        if source_filter != PanelSourceFilter::All {
            row = row.child(chip(
                "sp:chip:source".into(),
                source_filter.label().to_string(),
                "source",
            ));
        }
        if let Some(site) = filters.site {
            row = row.child(chip("sp:chip:site".into(), site.label().to_string(), "site"));
        }
        if let Some(color) = filters.color {
            row = row.child(chip("sp:chip:color".into(), color.label().to_string(), "color"));
        }
        if let Some(o) = filters.orientation {
            row = row.child(chip("sp:chip:orientation".into(), o.label().to_string(), "orientation"));
        }
        if let Some(s) = filters.size {
            row = row.child(chip("sp:chip:size".into(), s.label().to_string(), "size"));
        }
        if let Some(e) = filters.ext {
            row = row.child(chip("sp:chip:ext".into(), e.to_string(), "ext"));
        }
        if let Some(time) = filters.time {
            row = row.child(chip("sp:chip:time".into(), time.label().to_string(), "time"));
        }
        if let Some(r) = filters.rating {
            row = row.child(chip("sp:chip:rating".into(), r.label().to_string(), "rating"));
        }
        row = row.child(
            div()
                .id("sp:chip:clear")
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(p.text_tertiary)
                .hover(|h| h.text_color(p.text))
                .child(crate::i18n::t("清除筛选"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.reset_search_panel_filters(cx);
                })),
        );
        Some(row)
    }
}
