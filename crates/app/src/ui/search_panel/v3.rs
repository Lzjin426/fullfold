//! 搜索第三版（Search v3）状态、285ms/180ms 展开收起补间、最近搜索（仅手动打开）、
//! 组合筛选（仅真实字段）、可收起预览、多选（外部只读保护）与返回搜索胶囊。
//!
//! OCR 与相似图属原型预设演示，本模块不接入假结果、不加模型、不做自然语言检索。

use gpui_kit::prelude::FluentBuilder;

use crate::bg::Job;
use crate::motion::{Curve, Tween};

use super::*;

pub const SEARCH_EXPAND_MS: f32 = 285.0;
pub const SEARCH_COLLAPSE_MS: f32 = 180.0;
pub const SEARCH_WIDTH_MS: f32 = 270.0;
/// 搜索第四版 `#peek { animation: peekIn .23s ease both }`。
pub const SEARCH_PREVIEW_FADE_MS: f32 = 230.0;
/// `peekIn` 起点向左偏移量（px），新预览从 -6px 滑入淡入。
pub const SEARCH_PREVIEW_SHIFT_PX: f32 = 6.0;
pub(super) const SPLIT_MIN_VIEWPORT_W: f32 = 860.0;
pub(crate) const SEARCH_COMPACT_WIDTH: f32 = 626.0;
pub(crate) const SEARCH_SPLIT_WIDTH: f32 = 948.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageOrientation {
    Landscape,
    Portrait,
    Square,
}

impl ImageOrientation {
    pub const ALL: [Self; 3] = [Self::Landscape, Self::Portrait, Self::Square];
    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape => crate::i18n::t("横图"),
            Self::Portrait => crate::i18n::t("竖图"),
            Self::Square => crate::i18n::t("方图"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSizeBucket {
    Large,
    Small,
}

impl ImageSizeBucket {
    pub const ALL: [Self; 2] = [Self::Large, Self::Small];
    pub fn label(self) -> &'static str {
        match self {
            Self::Large => crate::i18n::t("400 万以上"),
            Self::Small => crate::i18n::t("400 万以下"),
        }
    }
}

pub const FILTER_EXTS: [&str; 5] = ["JPG", "PNG", "WEBP", "GIF", "AVIF"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelFilters {
    pub orientation: Option<ImageOrientation>,
    pub ext: Option<&'static str>,
    pub size: Option<ImageSizeBucket>,
}

impl PanelFilters {
    pub fn is_active(&self) -> bool {
        self.orientation.is_some() || self.ext.is_some() || self.size.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn matches(&self, item: &ItemSummary) -> bool {
        if !self.is_active() {
            return true;
        }
        if item.kind != ItemKind::Image {
            return false;
        }
        if let Some(orient) = self.orientation {
            if item.width == 0 || item.height == 0 {
                return false;
            }
            let r = item.width as f32 / item.height as f32;
            let ok = match orient {
                ImageOrientation::Landscape => r > 1.05,
                ImageOrientation::Portrait => r < 0.95,
                ImageOrientation::Square => (0.95..=1.05).contains(&r),
            };
            if !ok {
                return false;
            }
        }
        if let Some(ext) = self.ext {
            let norm = match item.ext.to_ascii_uppercase().as_str() {
                "JPEG" => "JPG".to_string(),
                other => other.to_string(),
            };
            if norm != ext {
                return false;
            }
        }
        if let Some(bucket) = self.size {
            if item.width == 0 || item.height == 0 {
                return false;
            }
            let px_total = u64::from(item.width) * u64::from(item.height);
            let ok = match bucket {
                ImageSizeBucket::Large => px_total >= 4_000_000,
                ImageSizeBucket::Small => px_total < 4_000_000,
            };
            if !ok {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewDetailRequest {
    pub library_gen: u64,
    pub request_id: u64,
    pub item_id: crate::api::ItemId,
}

pub struct SearchPanelV3State {
    pub expand_anim: Tween,
    /// 搜索面板连续宽度补间（单栏 626 ↔ 双栏预览 948，270ms 切换平滑不跳）。
    pub width_anim: Tween,
    /// 搜索托盘按内容高度连续补间（展开 285ms / 收起 180ms）。
    pub height_anim: Tween,
    /// 双栏选中切换预览淡入补间（230ms ease，旧图不动，仅预览层从 -6px 淡入）。
    pub preview_fade: Tween,
    pub preview_fade_key: Option<String>,
    /// 当前选中内部条目的异步详情缓存（按 `library_root` 隔离，供文件夹/批注预览使用）。
    pub preview_detail: Option<(std::path::PathBuf, crate::api::Item)>,
    pub preview_requested_id: Option<crate::api::ItemId>,
    /// 预览详情在途请求的身份（库代次 + 请求号 + 条目），迟到/跨库回包不得落缓存。
    pub(crate) preview_request: Option<PreviewDetailRequest>,
    pub(crate) preview_failed: Option<PreviewDetailRequest>,
    /// 来源下拉选择是否展开；收起面板/清空/切库时重置。
    pub(crate) source_menu_open: bool,
    pub expanded: bool,
    /// 最近搜索仅手动打开，绝不在打开搜索面板时自动展开。
    pub history_open: bool,
    /// 第 4 版精修稿默认不自动开双栏，需用户主动切换；Esc 优先退出预览。
    pub preview_open: bool,
    pub filters_open: bool,
    pub filters: PanelFilters,
    pub multi_mode: bool,
    pub checked_ids: Vec<String>,
    /// 返回搜索待恢复的稳定命中目标（外部回包后继续校正）。
    pub(crate) return_restore: Option<SearchReturnState>,
}

impl SearchPanelV3State {
    pub fn new(viewport_w: f32) -> Self {
        Self {
            expand_anim: Tween::new(0.0),
            width_anim: Tween::new(search_panel_v3_width(viewport_w, false)),
            height_anim: Tween::new(0.0),
            preview_fade: Tween::new(1.0),
            preview_fade_key: None,
            preview_detail: None,
            preview_requested_id: None,
            preview_request: None,
            preview_failed: None,
            source_menu_open: false,
            expanded: false,
            history_open: false,
            preview_open: false,
            filters_open: false,
            filters: PanelFilters::default(),
            multi_mode: false,
            checked_ids: Vec::new(),
            return_restore: None,
        }
    }

    pub fn reset_on_clear(&mut self) {
        self.history_open = false;
        self.preview_open = false;
        self.filters_open = false;
        self.filters.clear();
        self.multi_mode = false;
        self.checked_ids.clear();
        self.return_restore = None;
        self.preview_fade_key = None;
        self.preview_detail = None;
        self.preview_requested_id = None;
        self.preview_request = None;
        self.preview_failed = None;
        self.source_menu_open = false;
    }

    /// 为当前预览条目发起一次受身份保护的详情请求；同库同条目在途/已失败时不重复发。
    pub(crate) fn begin_preview_detail_request(
        &mut self,
        library_gen: u64,
        request_id: u64,
        item_id: &str,
    ) -> bool {
        let same = |req: &PreviewDetailRequest| req.library_gen == library_gen && req.item_id == item_id;
        if self.preview_request.as_ref().is_some_and(same)
            || self.preview_failed.as_ref().is_some_and(same)
        {
            return false;
        }
        self.preview_request = Some(PreviewDetailRequest {
            library_gen,
            request_id,
            item_id: item_id.to_string(),
        });
        self.preview_requested_id = Some(item_id.to_string());
        self.preview_failed = None;
        true
    }

    /// 回包仅匹配当前在途请求的库代次、请求号与条目；成功清空请求，失败记为当前条目不自动重试。
    pub(crate) fn settle_preview_detail_response(
        &mut self,
        library_gen: u64,
        request_id: u64,
        item_id: &str,
        ok: bool,
    ) -> bool {
        let matched = self.preview_request.as_ref().is_some_and(|req| {
            req.library_gen == library_gen && req.request_id == request_id && req.item_id == item_id
        });
        if !matched {
            return false;
        }
        let req = self.preview_request.take();
        self.preview_requested_id = None;
        if ok {
            self.preview_failed = None;
        } else {
            self.preview_failed = req;
        }
        true
    }
}

pub(crate) fn search_panel_v3_width(viewport_w: f32, preview_open: bool) -> f32 {
    if preview_open && viewport_w >= SPLIT_MIN_VIEWPORT_W {
        SEARCH_SPLIT_WIDTH.min((viewport_w * 0.95).max(540.0))
    } else {
        SEARCH_COMPACT_WIDTH.min((viewport_w * 0.95).max(240.0))
    }
}

pub(crate) fn sync_search_panel_width(
    v3: &mut SearchPanelV3State,
    target_w: f32,
    reduce_motion: bool,
    now: Instant,
) {
    if reduce_motion {
        v3.width_anim.jump(target_w);
    } else if (v3.width_anim.value(now) - target_w).abs() > 0.5 || !v3.width_anim.done(now) {
        v3.width_anim
            .retarget(target_w, SEARCH_WIDTH_MS, Curve::ExportRibbon, now);
    }
}

/// 判定搜索面板下方托盘是否应展开：
/// 打开为空时只显示单行横条；输入有效词、手动打开最近搜索、启用筛选或切换非全部范围时展开；
/// IME 组字期间若有有效词立即展开，否则保持当前态避免闪烁。
pub fn search_panel_should_expand(
    query: &str,
    scope: PanelScope,
    composing: bool,
    history_open: bool,
    has_filters: bool,
    currently_expanded: bool,
) -> bool {
    let has_text = !effective_panel_query(query, scope).1.trim().is_empty();
    let explicit = has_text || history_open || has_filters || scope != PanelScope::All;
    if composing {
        explicit || currently_expanded
    } else {
        explicit
    }
}

/// 仅在「展开 ↔ 收起」边沿触发一次 285ms / 180ms 补间；连续键入不重播；减弱动画直接落位。
pub fn sync_search_panel_expand(
    v3: &mut SearchPanelV3State,
    want_expanded: bool,
    reduce_motion: bool,
    now: Instant,
) -> bool {
    let target = if want_expanded { 1.0 } else { 0.0 };
    if want_expanded == v3.expanded {
        if reduce_motion && !v3.expand_anim.done(now) {
            v3.expand_anim.jump(target);
        }
        return false;
    }
    v3.expanded = want_expanded;
    if !want_expanded {
        v3.preview_open = false;
        v3.filters_open = false;
        v3.source_menu_open = false;
    }
    if reduce_motion {
        v3.expand_anim.jump(target);
    } else if want_expanded {
        v3.expand_anim.retarget(1.0, SEARCH_EXPAND_MS, Curve::EaseOut, now);
    } else {
        v3.expand_anim.retarget(0.0, SEARCH_COLLAPSE_MS, Curve::EaseIn, now);
    }
    true
}

/// 分离已勾选条目中的内部可写 ID 与外部只读数量，保护外部图库只读语义。
pub fn partition_checked_internal(checked: &[String], hits: &[ItemSummary]) -> (Vec<String>, usize) {
    let mut internal = Vec::new();
    let mut external = 0usize;
    for id in checked {
        if let Some(item) = hits.iter().find(|h| &h.id == id) {
            if item.origin.is_some() {
                external += 1;
            } else {
                internal.push(id.clone());
            }
        }
    }
    (internal, external)
}

#[derive(Clone, Copy)]
enum SearchBatchAction {
    Copy,
    Export,
    Trash,
}

fn chip_btn(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, p: &crate::palette::Palette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.)).px(px(8.)).rounded(px(6.))
        .flex().items_center().gap(px(4.)).cursor_pointer()
        .text_size(px(11.5))
        .when(active, |d| d.bg(p.text).text_color(p.canvas).font_weight(FontWeight::MEDIUM))
        .when(!active, |d| d.bg(p.subtle).text_color(p.text_secondary).hover(|h| h.bg(p.hover).text_color(p.text)))
        .child(label.into())
}

impl AppView {
    pub(crate) fn reopen_last_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.navigation.last_search_return.take() else {
            return;
        };
        if self.navigation.search_panel.is_none() {
            self.open_search_panel(window, cx);
        }
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.scope = state.scope;
            panel.source_filter = state.source_filter;
            panel.v3.filters = state.filters.clone();
            panel.v3.preview_open = state.preview_open;
        }
        if !state.query.trim().is_empty() {
            self.search_panel_set_query(&state.query, window, cx);
        }
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.v3.return_restore = Some(state);
            panel.begin_return_restore();
            let fh = panel.input.read(cx).focus_handle(cx);
            fh.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_return_to_search_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.navigation.last_search_return.as_ref()?;
        let p = self.palette;
        Some(
            h_flex()
                .ml(px(6.)).h(px(28.)).pl(px(9.)).pr(px(5.)).gap(px(4.))
                .rounded(px(999.)).bg(p.raised).border_1().border_color(p.divider)
                .items_center()
                .child(
                    h_flex()
                        .id("tb:return-search").gap(px(4.)).items_center().cursor_pointer()
                        .text_size(px(12.)).text_color(p.text_secondary)
                        .hover(|h| h.text_color(p.text))
                        .child(icon_el(IconName::ArrowLeft, 12.5, p.text_tertiary))
                        .child(crate::i18n::t("返回搜索"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.reopen_last_search(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("tb:return-search-dismiss")
                        .w(px(18.)).h(px(18.)).rounded(px(9.)).flex().items_center().justify_center().cursor_pointer()
                        .hover(|h| h.bg(p.hover))
                        .child(icon_el(IconName::X, 10., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.navigation.last_search_return = None;
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn handle_search_row_click(
        &mut self,
        flat: usize,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (multi, preview_open, img_id) = {
            let Some(panel) = self.navigation.search_panel.as_ref() else { return; };
            let img_id = match panel.hit_at(flat) {
                Some(PanelHit::Title(item)) if item.kind == ItemKind::Image => Some(item.id.clone()),
                _ => None,
            };
            let split = super::preview::search_split_visible(
                panel.v3.expanded,
                panel.v3.preview_open,
                panel.flat_rows(),
                self.viewport_w,
            );
            (panel.v3.multi_mode, split, img_id)
        };
        if multi {
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                panel.selected = flat;
                if let Some(id) = img_id {
                    if let Some(pos) = panel.v3.checked_ids.iter().position(|x| x == &id) {
                        panel.v3.checked_ids.remove(pos);
                    } else {
                        panel.v3.checked_ids.push(id);
                    }
                }
            }
            cx.notify();
            return;
        }
        if preview_open && click_count < 2 {
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                panel.selected = flat;
            }
            cx.notify();
            return;
        }
        self.panel_open_hit(flat, window, cx);
    }

    pub(super) fn render_search_v3_bar_tools(
        &self,
        is_expanded: bool,
        raw_has_text: bool,
        filters_active: bool,
        multi_mode: bool,
        preview_open: bool,
        has_images: bool,
        has_hits: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        if !is_expanded {
            return h_flex()
                .flex_shrink_0().items_center().gap(px(6.))
                .child(
                    h_flex()
                        .id("sp:v3:history")
                        .h(px(26.)).px(px(7.)).rounded(px(6.)).gap(px(4.)).items_center().cursor_pointer()
                        .text_size(px(11.5)).text_color(p.text_tertiary)
                        .hover(|h| h.bg(p.hover).text_color(p.text))
                        .child(icon_el(IconName::RotateCcw, 12.5, p.text_tertiary))
                        .child(crate::i18n::t("最近搜索"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
                            let now = Instant::now();
                            if let Some(panel) = this.navigation.search_panel.as_mut() {
                                panel.v3.history_open = true;
                                sync_search_panel_expand(&mut panel.v3, true, rm, now);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("sp:v3:esc")
                        .px(px(6.)).py(px(2.)).rounded(px(5.)).border_1().border_color(p.divider)
                        .text_size(px(11.)).text_color(p.text_tertiary).cursor_pointer()
                        .child("Esc")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_search_panel(window, cx);
                        })),
                );
        }

        let mut tools = h_flex().flex_shrink_0().items_center().gap(px(4.));
        if raw_has_text {
            tools = tools.child(
                div()
                    .id("sp:clear")
                    .w(px(22.)).h(px(22.)).rounded(px(11.)).bg(p.subtle)
                    .flex().items_center().justify_center().cursor_pointer()
                    .hover(|h| h.bg(p.hover))
                    .child(icon_el(IconName::X, 11.5, p.text_secondary))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.clear_search_panel_query(window, cx);
                    })),
            );
        }
        tools = tools.child(
            div()
                .id("sp:v3:filters")
                .h(px(24.)).px(px(8.)).rounded(px(6.))
                .flex().items_center().gap(px(4.)).cursor_pointer()
                .text_size(px(11.5))
                .when(filters_active, |d| d.bg(p.text).text_color(p.canvas).font_weight(FontWeight::MEDIUM))
                .when(!filters_active, |d| d.bg(p.subtle).text_color(p.text_secondary).hover(|h| h.bg(p.hover).text_color(p.text)))
                .child(icon_el(IconName::SlidersHorizontal, 12., if filters_active { p.canvas } else { p.text_tertiary }))
                .child(crate::i18n::t("筛选"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(panel) = this.navigation.search_panel.as_mut() {
                        panel.v3.filters_open = !panel.v3.filters_open;
                        panel.v3.source_menu_open = false;
                    }
                    cx.notify();
                })),
        );
        if has_images || multi_mode {
            tools = tools.child(
                chip_btn("sp:v3:multi", if multi_mode { crate::i18n::t("完成") } else { crate::i18n::t("多选") }, multi_mode, &p)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let toggle_to = this.navigation.search_panel.as_ref().is_some_and(|p| !p.v3.multi_mode);
                        if let Some(panel) = this.navigation.search_panel.as_mut() {
                            panel.v3.multi_mode = toggle_to;
                            panel.v3.checked_ids.clear();
                        }
                        if toggle_to {
                            this.set_search_panel_scope(PanelScope::Images, window, cx);
                        } else {
                            cx.notify();
                        }
                    })),
            );
        }
        if has_hits && self.viewport_w >= SPLIT_MIN_VIEWPORT_W {
            tools = tools.child(
                div()
                    .id("sp:v3:split")
                    .w(px(26.)).h(px(24.)).rounded(px(6.)).flex().items_center().justify_center().cursor_pointer()
                    .when(preview_open, |d| d.bg(p.hover))
                    .hover(|h| h.bg(p.hover))
                    .child(icon_el(IconName::PanelRight, 13.5, if preview_open { p.text } else { p.text_tertiary }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(panel) = this.navigation.search_panel.as_mut() {
                            panel.v3.preview_open = !panel.v3.preview_open;
                        }
                        cx.notify();
                    })),
            );
        }
        tools
    }

    pub(super) fn render_search_v3_filters_panel(&self, filters: &PanelFilters, source_filter: PanelSourceFilter, source_controls: Option<Div>, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let row_label = |t: &'static str| div().w(px(40.)).flex_shrink_0().text_size(px(11.5)).text_color(p.text_tertiary).child(t);
        let mut orient_row = h_flex().gap(px(5.)).items_center().flex_wrap().child(row_label(crate::i18n::t("方向")));
        for o in ImageOrientation::ALL {
            let active = filters.orientation == Some(o);
            orient_row = orient_row.child(
                chip_btn(("sp:f:o", o as usize), o.label(), active, &p).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(panel) = this.navigation.search_panel.as_mut() {
                        panel.v3.filters.orientation = if panel.v3.filters.orientation == Some(o) { None } else { Some(o) };
                        panel.selected = 0;
                        panel.rebuild_title_hits();
                    }
                    cx.notify();
                })),
            );
        }
        let mut ext_row = h_flex().gap(px(5.)).items_center().flex_wrap().child(row_label(crate::i18n::t("格式")));
        for (ix, &ext) in FILTER_EXTS.iter().enumerate() {
            let active = filters.ext == Some(ext);
            ext_row = ext_row.child(
                chip_btn(("sp:f:e", ix), ext, active, &p).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(panel) = this.navigation.search_panel.as_mut() {
                        panel.v3.filters.ext = if panel.v3.filters.ext == Some(ext) { None } else { Some(ext) };
                        panel.selected = 0;
                        panel.rebuild_title_hits();
                    }
                    cx.notify();
                })),
            );
        }
        let mut size_row = h_flex().gap(px(5.)).items_center().flex_wrap().child(row_label(crate::i18n::t("像素")));
        for b in ImageSizeBucket::ALL {
            let active = filters.size == Some(b);
            size_row = size_row.child(
                chip_btn(("sp:f:s", b as usize), b.label(), active, &p).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(panel) = this.navigation.search_panel.as_mut() {
                        panel.v3.filters.size = if panel.v3.filters.size == Some(b) { None } else { Some(b) };
                        panel.selected = 0;
                        panel.rebuild_title_hits();
                    }
                    cx.notify();
                })),
            );
        }
        let mut panel = v_flex()
            .w_full().px(px(14.)).py(px(8.)).gap(px(6.)).bg(p.subtle).border_t_1().border_color(p.divider)
            .child(
                h_flex().justify_between().items_center()
                    .child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(p.text_secondary).child(crate::i18n::t("筛选条件")))
                    .when(filters.is_active() || source_filter != PanelSourceFilter::All, |d| {
                        d.child(
                            div().id("sp:f:reset").cursor_pointer().text_size(px(11.5)).text_color(p.text_tertiary).hover(|h| h.text_color(p.text))
                                .child(crate::i18n::t("重置"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(panel) = this.navigation.search_panel.as_mut() {
                                        panel.v3.filters.clear(); panel.source_filter = PanelSourceFilter::All;
                                        panel.selected = 0; panel.rebuild_title_hits();
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
        if let Some(row) = source_controls {
            panel = panel.child(v_flex().gap(px(4.)).child(div().text_size(px(11.5)).text_color(p.text_tertiary).child(crate::i18n::t("来源"))).child(row));
        }
        panel.child(orient_row).child(ext_row).child(size_row)
    }

    pub(super) fn render_search_v3_active_chips(&self, filters: &PanelFilters, source_filter: PanelSourceFilter, show_source_chip: bool, cx: &mut Context<Self>) -> Option<Div> {
        if !filters.is_active() && !show_source_chip {
            return None;
        }
        let p = self.palette;
        let mut row = h_flex().w_full().px(px(14.)).py(px(6.)).gap(px(6.)).items_center().flex_wrap().border_t_1().border_color(p.divider);
        if show_source_chip { row = row.children(self.render_search_source_active_chip(source_filter, &p, cx)); }
        if let Some(o) = filters.orientation {
            row = row.child(chip_btn("sp:chip:o", o.label(), false, &p).child(icon_el(IconName::X, 10., p.text_tertiary)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(panel) = this.navigation.search_panel.as_mut() { panel.v3.filters.orientation = None; panel.rebuild_title_hits(); }
                cx.notify();
            })));
        }
        if let Some(e) = filters.ext {
            row = row.child(chip_btn("sp:chip:e", e, false, &p).child(icon_el(IconName::X, 10., p.text_tertiary)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(panel) = this.navigation.search_panel.as_mut() { panel.v3.filters.ext = None; panel.rebuild_title_hits(); }
                cx.notify();
            })));
        }
        if let Some(s) = filters.size {
            row = row.child(chip_btn("sp:chip:s", s.label(), false, &p).child(icon_el(IconName::X, 10., p.text_tertiary)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(panel) = this.navigation.search_panel.as_mut() { panel.v3.filters.size = None; panel.rebuild_title_hits(); }
                cx.notify();
            })));
        }
        row = row.child(
            div().id("sp:chip:clear").cursor_pointer().text_size(px(11.5)).text_color(p.text_tertiary).hover(|h| h.text_color(p.text))
                .child(crate::i18n::t("清除筛选"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(panel) = this.navigation.search_panel.as_mut() { panel.v3.filters.clear(); if show_source_chip { panel.source_filter = PanelSourceFilter::All; } panel.rebuild_title_hits(); }
                    cx.notify();
                })),
        );
        Some(row)
    }

    pub(super) fn render_search_v3_recents(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let recents = self.navigation.panel_recents.clone();
        let mut box_el = v_flex().w_full().px(px(14.)).py(px(10.)).gap(px(8.)).child(
            h_flex().justify_between().items_center()
                .child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(p.text_tertiary).child(crate::i18n::t("最近搜索")))
                .when(!recents.is_empty(), |d| {
                    d.child(
                        div().id("sp:v3:forget").cursor_pointer().text_size(px(11.5)).text_color(p.text_tertiary).hover(|h| h.text_color(p.text))
                            .child(crate::i18n::t("清空记录"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.navigation.panel_recents.clear();
                                cx.notify();
                            })),
                    )
                }),
        );
        if recents.is_empty() {
            return box_el.child(div().py(px(16.)).text_size(px(12.)).text_color(p.text_tertiary).child(crate::i18n::t("暂无最近搜索")));
        }
        let mut chips = h_flex().gap(px(6.)).flex_wrap();
        for (ix, term) in recents.into_iter().enumerate() {
            let t = term.clone();
            chips = chips.child(
                chip_btn(("sp:rec", ix), term, false, &p)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.search_panel_set_query(&t, window, cx);
                    })),
            );
        }
        box_el.child(chips)
    }

    pub(super) fn render_search_v3_multi_footer(&self, checked_count: usize, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        h_flex()
            .w_full().h(px(38.)).px(px(14.)).gap(px(6.)).items_center().justify_between()
            .border_t_1().border_color(p.divider).bg(p.raised)
            .child(
                h_flex().gap(px(8.)).items_center()
                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(crate::i18n::tf("已选 {n} 张", &[("n", checked_count.to_string())])))
                    .child(
                        div().id("sp:v3:sel-all").cursor_pointer().text_size(px(11.5)).text_color(p.text_secondary).hover(|h| h.text_color(p.text))
                            .child(crate::i18n::t("全选当前"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(panel) = this.navigation.search_panel.as_mut() {
                                    panel.v3.checked_ids = panel.title_hits.iter().take(panel.title_shown())
                                        .filter(|i| i.kind == ItemKind::Image).map(|i| i.id.clone()).collect();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex().gap(px(5.)).items_center()
                    .child(chip_btn("sp:v3:copy", crate::i18n::t("复制"), false, &p).on_click(cx.listener(|this, ev: &ClickEvent, w, cx| this.search_panel_batch_action(SearchBatchAction::Copy, ev, w, cx))))
                    .child(chip_btn("sp:v3:export", crate::i18n::t("导出"), false, &p).on_click(cx.listener(|this, ev: &ClickEvent, w, cx| this.search_panel_batch_action(SearchBatchAction::Export, ev, w, cx))))
                    .child(chip_btn("sp:v3:trash", crate::i18n::t("移入回收站"), false, &p).on_click(cx.listener(|this, ev: &ClickEvent, w, cx| this.search_panel_batch_action(SearchBatchAction::Trash, ev, w, cx))))
                    .child(chip_btn("sp:v3:done", crate::i18n::t("完成"), true, &p).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(panel) = this.navigation.search_panel.as_mut() {
                            panel.v3.multi_mode = false;
                            panel.v3.checked_ids.clear();
                        }
                        cx.notify();
                    }))),
            )
    }

    fn search_panel_batch_action(&mut self, action: SearchBatchAction, ev: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (internal, external) = match self.navigation.search_panel.as_ref() {
            Some(panel) => partition_checked_internal(&panel.v3.checked_ids, &panel.title_hits),
            None => return,
        };
        if internal.is_empty() && external == 0 {
            self.show_notice(crate::i18n::t("请先选择图片").into());
            cx.notify();
            return;
        }
        if matches!(action, SearchBatchAction::Export) {
            let export_ids: Vec<String> = self.navigation.search_panel.as_ref().map(|panel| {
                panel.v3.checked_ids.iter()
                    .filter(|id| panel.title_hits.iter().any(|h| &h.id == *id))
                    .cloned().collect()
            }).unwrap_or_default();
            let pos = ev.position();
            let anchor = (pos.x.into(), pos.y.into());
            // 搜索批量导出复用统一导出浮层（含外部只读跳过提示），不再走旧文件夹直选。
            if internal.is_empty() {
                self.open_image_export_popover(export_ids, anchor, None, cx);
                cx.notify();
                return;
            }
            self.navigation.search_panel = None;
            self.grid_focus.focus(window, cx);
            self.open_image_export_popover(export_ids, anchor, None, cx);
            cx.notify();
            return;
        }
        if external > 0 {
            self.show_notice(crate::i18n::t("含外部只读图片，仅支持对 Fullfold 图片执行此操作").into());
            cx.notify();
            return;
        }
        self.close_search_panel(window, cx);
        if matches!(action, SearchBatchAction::Copy) {
            self.bg.send(Job::CopyItems(internal));
        } else {
            self.request_trash(internal, cx);
        }
        cx.notify();
    }
}
