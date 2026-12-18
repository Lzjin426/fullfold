//! 搜索第四版全框高度预算：以整块面板（顶栏 + 分类/来源/筛选/提示/底栏 + 正文）为
//! 唯一预算，先扣除实际渲染的 chrome，再把剩余高度分配给结果列表或双栏正文。
//!
//! 对齐 `search-v4` `resizePanel()`：
//! - 双栏有结果时总高下限 568（选中图片）/ 365（其余）；
//! - 总高上限 660，同时受当前可用视口高度约束；
//! - 少量结果（few）隐藏分类与来源，空结果不占双栏/底栏，正文不被硬撑。

use crate::ui::menu::{est_text_width, wrapped_height};
use crate::ui::search_panel::v3::{
    ImageOrientation, ImageSizeBucket, PanelFilters, FILTER_EXTS,
};
use super::{PanelScope, PanelSourceFilter, PanelViewState};

pub(crate) const SEARCH_HEADER_H: f32 = 61.0;
pub(crate) const SEARCH_TOTAL_MAX_H: f32 = 660.0;
pub(crate) const SEARCH_SPLIT_MIN_TOTAL_IMAGE: f32 = 568.0;
pub(crate) const SEARCH_SPLIT_MIN_TOTAL_OTHER: f32 = 365.0;
pub(crate) const SEARCH_FRAME_BORDER_H: f32 = 1.0;
pub(crate) const SEARCH_SCOPES_H: f32 = 38.0;
pub(crate) const SEARCH_FOOTER_H: f32 = 38.0;
pub(crate) const SEARCH_MULTI_FOOTER_H: f32 = 38.0;
pub(crate) const SEARCH_BANNER_H: f32 = 36.0;
pub(crate) const SEARCH_MESSAGE_BODY_H: f32 = 60.0;
pub(crate) const SEARCH_RECENTS_BODY_H: f32 = 88.0;
/// 搜索筛选空态的真实构成：28 上下内边距 + 18 行高 + 10 间距 + 26 重置按钮。
pub(crate) const SEARCH_FILTERED_EMPTY_PAD_Y: f32 = 28.0;
pub(crate) const SEARCH_FILTERED_EMPTY_LINE_H: f32 = 18.0;
pub(crate) const SEARCH_FILTERED_EMPTY_GAP: f32 = 10.0;
pub(crate) const SEARCH_FILTERED_EMPTY_RESET_H: f32 = 26.0;
pub(crate) const SEARCH_FILTERED_EMPTY_BODY_H: f32 = SEARCH_FILTERED_EMPTY_PAD_Y * 2.0
    + SEARCH_FILTERED_EMPTY_LINE_H
    + SEARCH_FILTERED_EMPTY_GAP
    + SEARCH_FILTERED_EMPTY_RESET_H;
/// 结果列表内边距（search-v4 定稿 `#inside{padding:8px 10px 10px}`）。
pub(crate) const SEARCH_RESULT_LIST_PAD_X: f32 = 10.0;
pub(crate) const SEARCH_RESULT_LIST_PAD_TOP: f32 = 8.0;
pub(crate) const SEARCH_RESULT_LIST_PAD_BOTTOM: f32 = 10.0;
/// 结果行真实高度：50×42 缩略图 / 42×42 文档图标 + 上下各 10px 内边距
///（两行文字 22 + 19 + 1px 间距 = 42px）。
pub(crate) const SEARCH_RESULT_ROW_PAD_Y: f32 = 10.0;
pub(crate) const SEARCH_RESULT_ROW_PAD_X: f32 = 12.0;
pub(crate) const SEARCH_RESULT_ROW_GAP: f32 = 12.0;
pub(crate) const SEARCH_RESULT_ROW_CONTENT_H: f32 = 42.0;
pub(crate) const SEARCH_RESULT_THUMB_W: f32 = 50.0;
pub(crate) const SEARCH_RESULT_ROW_H: f32 =
    SEARCH_RESULT_ROW_PAD_Y * 2.0 + SEARCH_RESULT_ROW_CONTENT_H;
/// 分组标题真实高度：上 5/11 + 下 6 + 单行 18px 文字（首组上边距 5，其余 11）。
pub(crate) const SEARCH_RESULT_GROUP_HEADER_FIRST_H: f32 = 29.0;
pub(crate) const SEARCH_RESULT_GROUP_HEADER_H: f32 = 35.0;

/// 结果行两行文字可用宽度：扣除列表/行内边距、左右间距、媒体与右侧标记。
pub(crate) fn search_result_text_max_width(left_pane_w: f32, media_w: f32, marker_w: f32) -> f32 {
    (left_pane_w
        - SEARCH_RESULT_LIST_PAD_X * 2.0
        - SEARCH_RESULT_ROW_PAD_X * 2.0
        - media_w
        - SEARCH_RESULT_ROW_GAP * 2.0
        - marker_w
        - 4.0)
        .max(80.0)
}

/// 正文内容高度唯一判定：筛选空态用其真实内容高度，不能再套 60px 单行提示预算。
pub(crate) fn search_body_content_h(
    show_recents: bool,
    view: PanelViewState,
    filtered_empty: bool,
    list_content_h: f32,
) -> f32 {
    if show_recents {
        SEARCH_RECENTS_BODY_H
    } else if view == PanelViewState::Results {
        list_content_h
    } else if view == PanelViewState::Empty {
        0.0
    } else if view == PanelViewState::NoResults && filtered_empty {
        SEARCH_FILTERED_EMPTY_BODY_H
    } else {
        SEARCH_MESSAGE_BODY_H
    }
}

/// 浮层 chrome 的实际渲染高度（不含面板外安全边距与正文）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SearchChromeHeights {
    pub header: f32,
    pub scopes: f32,
    pub source: f32,
    pub filters: f32,
    pub chips: f32,
    pub banner: f32,
    pub footer: f32,
}

impl SearchChromeHeights {
    pub(crate) fn sum(&self) -> f32 {
        self.header
            + self.scopes
            + self.source
            + self.filters
            + self.chips
            + self.banner
            + self.footer
    }
}

/// 整框高度预算结果：`body_h` 是扣除实际 chrome 后真正能分给列表/预览的正文高度。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SearchFrameBudget {
    pub total_h: f32,
    pub max_total_h: f32,
    pub chrome_h: f32,
    pub body_h: f32,
    pub tray_h: f32,
}

/// 可用总高上限：660 与视口可用高度（顶部锚点 + 底部 24px 安全区）取小。
pub(crate) fn search_max_total_height(viewport_h: f32, panel_top: f32) -> f32 {
    let available = (viewport_h - panel_top - 24.0).max(220.0);
    available.min(SEARCH_TOTAL_MAX_H)
}

/// 全框高度预算。`chrome.sum()` 已包含顶栏、分类、来源、筛选、芯片、提示与底栏；
/// 双栏下限与 660 上限均作用在 **整框总高** 上，而不是分栏正文。
pub(crate) fn search_frame_budget(
    viewport_h: f32,
    panel_top: f32,
    expanded: bool,
    chrome: SearchChromeHeights,
    body_content_h: f32,
    split_active: bool,
    selected_is_image: bool,
) -> SearchFrameBudget {
    let max_total_h = search_max_total_height(viewport_h, panel_top);
    if !expanded {
        let total_h = chrome.header.min(max_total_h);
        return SearchFrameBudget {
            total_h,
            max_total_h,
            chrome_h: chrome.header,
            body_h: 0.0,
            tray_h: 0.0,
        };
    }
    let chrome_h = chrome.sum() + SEARCH_FRAME_BORDER_H;
    let mut need = chrome_h + body_content_h.max(0.0);
    if split_active {
        let floor = if selected_is_image {
            SEARCH_SPLIT_MIN_TOTAL_IMAGE
        } else {
            SEARCH_SPLIT_MIN_TOTAL_OTHER
        };
        need = need.max(floor);
    }
    let total_h = need.min(max_total_h);
    let body_h = (total_h - chrome_h).max(0.0);
    SearchFrameBudget {
        total_h,
        max_total_h,
        chrome_h,
        body_h,
        tray_h: (total_h - SEARCH_HEADER_H).max(0.0),
    }
}

pub(crate) fn search_scopes_height(is_few: bool) -> f32 {
    if is_few { 0.0 } else { SEARCH_SCOPES_H }
}

fn source_trigger_width(filter: PanelSourceFilter, count: usize) -> f32 {
    // 共享 select_box：左右 9px 内边距 + 3 段 6px 间距 + 标签/计数/12px 箭头。
    18.0 + 12.0 + est_text_width(filter.label(), 11.5) + est_text_width(&count.to_string(), 10.5) + 12.0
}

/// 来源下拉条内容行高（下拉触发器 28px；窄窗下清除/同步提示换行时如实增加）。
pub(crate) fn search_source_bar_row_height(
    width: f32,
    mounted: &[(PanelSourceFilter, usize)],
    source_filter: PanelSourceFilter,
    external_pending: bool,
) -> f32 {
    let active_count = mounted
        .iter()
        .find(|(filter, _)| *filter == source_filter)
        .map(|(_, count)| *count)
        .unwrap_or(0);
    let mut widths = vec![source_trigger_width(source_filter, active_count)];
    if source_filter != PanelSourceFilter::All {
        widths.push(8.0 * 2.0 + 10.0 + 4.0 + est_text_width(crate::i18n::t("清除来源"), 11.5));
    }
    if external_pending {
        widths.push(6.0 + est_text_width(crate::i18n::t("正在同步外部来源…"), 11.0));
    }
    let avail = (width - 28.0).max(80.0);
    wrapped_height(widths, avail, 28.0, 4.0, 4.0)
}

/// 独立来源下拉条实际高度：上下 7px + 顶部 1px 边 + 28px 共享下拉触发器行。
pub(crate) fn search_source_bar_height(
    width: f32,
    visible: bool,
    mounted: &[(PanelSourceFilter, usize)],
    source_filter: PanelSourceFilter,
    external_pending: bool,
) -> f32 {
    if !visible || (mounted.is_empty() && !external_pending) {
        return 0.0;
    }
    1.0 + 7.0 * 2.0 + search_source_bar_row_height(width, mounted, source_filter, external_pending)
}

fn filter_chip_width(label: &str) -> f32 {
    16.0 + est_text_width(label, 11.5)
}

fn filter_row_height(labels: &[&str], avail: f32) -> f32 {
    let widths = std::iter::once(40.0_f32).chain(labels.iter().map(|l| filter_chip_width(l)));
    wrapped_height(widths, avail, 24.0, 5.0, 5.0)
}

/// 筛选面板实际高度：按各条件行 `flex_wrap` 后的真实行数计算；内嵌来源下拉时追加
/// 「来源」标签行与 28px 下拉行（含换行），再受滚动视口上限约束。
pub(crate) fn search_filters_panel_height(
    width: f32,
    open: bool,
    cap: f32,
    source_row_h: f32,
) -> f32 {
    if !open {
        return 0.0;
    }
    let avail = (width - 28.0).max(80.0);
    let orient: Vec<&str> = ImageOrientation::ALL.iter().map(|o| o.label()).collect();
    let exts: Vec<&str> = FILTER_EXTS.to_vec();
    let sizes: Vec<&str> = ImageSizeBucket::ALL.iter().map(|s| s.label()).collect();
    let rows = filter_row_height(&orient, avail)
        + filter_row_height(&exts, avail)
        + filter_row_height(&sizes, avail);
    // py8*2 + 1px 顶边 + 标题行 17 + 3 个 6px 间距（标题 + 三行共 4 项）。
    // 内嵌来源控件多一项：额外 6px 间距 + 来源标签 17 + 4px 内间距 + 下拉行高。
    let embedded_source = if source_row_h > 0.0 {
        6.0 + 17.0 + 4.0 + source_row_h
    } else {
        0.0
    };
    let natural = 16.0 + 1.0 + 17.0 + 18.0 + embedded_source + rows;
    natural.min(cap.max(0.0))
}

pub(crate) fn search_filters_cap(base_body_max_h: f32) -> f32 {
    (base_body_max_h * 0.55).clamp(110.0, 260.0)
}

/// 已激活筛选/来源芯片行高度（可换行，含来源紧凑清除 chip）。
pub(crate) fn search_active_chips_height(
    width: f32,
    filters: &PanelFilters,
    show_source_chip: bool,
    source_filter: PanelSourceFilter,
) -> f32 {
    if !filters.is_active() && !show_source_chip {
        return 0.0;
    }
    let mut widths = Vec::new();
    if show_source_chip {
        widths.push(30.0 + est_text_width(source_filter.label(), 11.5));
    }
    if let Some(o) = filters.orientation {
        widths.push(16.0 + 14.0 + est_text_width(o.label(), 11.5));
    }
    if let Some(e) = filters.ext {
        widths.push(16.0 + 14.0 + est_text_width(e, 11.5));
    }
    if let Some(s) = filters.size {
        widths.push(16.0 + 14.0 + est_text_width(s.label(), 11.5));
    }
    widths.push(est_text_width(crate::i18n::t("清除筛选"), 11.5));
    let avail = (width - 28.0).max(80.0);
    12.0 + 1.0 + wrapped_height(widths, avail, 24.0, 6.0, 6.0)
}

pub(crate) fn search_banner_height(visible: bool) -> f32 {
    if visible { SEARCH_BANNER_H } else { 0.0 }
}

pub(crate) fn search_footer_height(multi_mode: bool, has_results_footer: bool) -> f32 {
    if multi_mode {
        SEARCH_MULTI_FOOTER_H
    } else if has_results_footer {
        SEARCH_FOOTER_H
    } else {
        0.0
    }
}

/// 来源条实际展示项（与 `render_search_source_bar` 同一可见性判定，供高度预算复用）。
pub(crate) fn search_source_bar_mounted(
    scope: PanelScope,
    has_text: bool,
    counts: [(PanelSourceFilter, usize); 6],
    repo_kinds: &[fullfold_core::config::settings::ExternalRepoKind],
    active_filter: PanelSourceFilter,
) -> Option<Vec<(PanelSourceFilter, usize)>> {
    if scope == PanelScope::Clips || !has_text {
        return None;
    }
    let has_external_hits = counts[2].1 + counts[3].1 + counts[4].1 + counts[5].1 > 0;
    if repo_kinds.is_empty() && !has_external_hits && active_filter == PanelSourceFilter::All {
        return None;
    }
    let mounted = |filter: PanelSourceFilter| -> bool {
        match filter {
            PanelSourceFilter::All | PanelSourceFilter::Local => true,
            PanelSourceFilter::Quiet => {
                repo_kinds.contains(&fullfold_core::config::settings::ExternalRepoKind::Quiet)
            }
            PanelSourceFilter::Obsidian => {
                repo_kinds.contains(&fullfold_core::config::settings::ExternalRepoKind::Obsidian)
            }
            PanelSourceFilter::Folder => {
                repo_kinds.contains(&fullfold_core::config::settings::ExternalRepoKind::Folder)
            }
            PanelSourceFilter::Eagle => {
                repo_kinds.contains(&fullfold_core::config::settings::ExternalRepoKind::Eagle)
            }
        }
    };
    let items: Vec<(PanelSourceFilter, usize)> = counts
        .into_iter()
        .filter(|(filter, count)| mounted(*filter) || *count > 0 || active_filter == *filter)
        .collect();
    (!items.is_empty() || active_filter != PanelSourceFilter::All).then_some(items)
}

/// 一次全框布局所需的全部输入（渲染层按实际状态填写）。
pub(crate) struct SearchFrameInput {
    pub width: f32,
    pub viewport_h: f32,
    pub panel_top: f32,
    pub base_body_max_h: f32,
    pub expanded: bool,
    pub is_few: bool,
    pub show_source_bar: bool,
    pub source_in_filters: bool,
    pub show_source_chip: bool,
    pub source_mounted: Option<Vec<(PanelSourceFilter, usize)>>,
    pub source_filter: PanelSourceFilter,
    pub external_pending: bool,
    pub filters_open: bool,
    pub filters: PanelFilters,
    pub banner_visible: bool,
    pub multi_mode: bool,
    pub results_footer_visible: bool,
    pub body_content_h: f32,
    pub split_active: bool,
    pub selected_is_image: bool,
}

pub(crate) struct SearchFrameLayout {
    pub chrome: SearchChromeHeights,
    pub budget: SearchFrameBudget,
    pub filters_cap: f32,
}

pub(crate) fn layout_search_frame(input: &SearchFrameInput) -> SearchFrameLayout {
    let filters_cap = search_filters_cap(input.base_body_max_h);
    let source = if input.show_source_bar {
        input
            .source_mounted
            .as_deref()
            .map(|m| search_source_bar_height(input.width, true, m, input.source_filter, input.external_pending))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let embedded_source_row = if input.source_in_filters {
        input
            .source_mounted
            .as_deref()
            .map(|m| search_source_bar_row_height(input.width, m, input.source_filter, input.external_pending))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let chrome = SearchChromeHeights {
        header: SEARCH_HEADER_H,
        scopes: search_scopes_height(input.is_few),
        source,
        filters: search_filters_panel_height(input.width, input.filters_open, filters_cap, embedded_source_row),
        chips: search_active_chips_height(input.width, &input.filters, input.show_source_chip, input.source_filter),
        banner: search_banner_height(input.banner_visible),
        footer: search_footer_height(input.multi_mode, input.results_footer_visible),
    };
    let budget = search_frame_budget(
        input.viewport_h,
        input.panel_top,
        input.expanded,
        chrome,
        input.body_content_h,
        input.split_active,
        input.selected_is_image,
    );
    SearchFrameLayout {
        chrome,
        budget,
        filters_cap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_filters() -> PanelFilters {
        PanelFilters {
            orientation: Some(ImageOrientation::Landscape),
            ext: Some("WEBP"),
            size: Some(ImageSizeBucket::Large),
        }
    }

    fn base_input(viewport_h: f32, width: f32) -> SearchFrameInput {
        SearchFrameInput {
            width,
            viewport_h,
            panel_top: super::super::model::SEARCH_PANEL_TOP_ANCHOR,
            base_body_max_h: (viewport_h - super::super::model::SEARCH_PANEL_TOP_ANCHOR - 118.0).max(120.0),
            expanded: true,
            is_few: false,
            show_source_bar: true,
            source_in_filters: false,
            show_source_chip: false,
            source_mounted: Some(vec![(PanelSourceFilter::All, 12), (PanelSourceFilter::Local, 8)]),
            source_filter: PanelSourceFilter::All,
            external_pending: false,
            filters_open: false,
            filters: PanelFilters::default(),
            banner_visible: false,
            multi_mode: false,
            results_footer_visible: true,
            body_content_h: 300.0,
            split_active: true,
            selected_is_image: true,
        }
    }

    #[::core::prelude::v1::test]
    fn full_frame_budget_caps_660_and_respects_900_viewport() {
        let input = base_input(900.0, 940.0);
        let layout = layout_search_frame(&input);
        // 900 高：可用 784，但总高上限仍为 660；chrome=61+38+来源+38+1。
        assert_eq!(layout.budget.max_total_h, 660.0);
        assert!(layout.budget.total_h <= 660.0);
        assert!(layout.budget.chrome_h > 61.0 + 38.0 + 38.0);
        assert!((layout.budget.body_h - (layout.budget.total_h - layout.budget.chrome_h)).abs() < 0.01);
        // 长内容顶满 660，正文拿到扣除实际 chrome 后的全部余量。
        let mut long = base_input(900.0, 940.0);
        long.body_content_h = 2000.0;
        let long_layout = layout_search_frame(&long);
        assert_eq!(long_layout.budget.total_h, 660.0);
        assert!(long_layout.budget.body_h < 660.0 - 61.0);
        // 短内容且未开双栏：不再硬撑 568/365，少量结果不多占位。
        let mut few = base_input(900.0, 626.0);
        few.is_few = true;
        few.show_source_bar = false;
        few.source_mounted = None;
        few.split_active = false;
        few.body_content_h = 96.0;
        let few_layout = layout_search_frame(&few);
        assert!(few_layout.budget.total_h < 365.0, "few={:?}", few_layout.budget);
        assert_eq!(few_layout.chrome.scopes, 0.0);
        assert_eq!(few_layout.chrome.source, 0.0);
    }

    #[::core::prelude::v1::test]
    fn split_floor_is_whole_frame_total_for_image_and_other() {
        let mut input = base_input(900.0, 940.0);
        input.body_content_h = 80.0;
        let img = layout_search_frame(&input);
        assert_eq!(img.budget.total_h, 568.0);
        assert!(img.budget.body_h >= 120.0);
        // 同为整框下限 365（不是正文 313 + chrome 另加）。
        input.selected_is_image = false;
        let other = layout_search_frame(&input);
        assert_eq!(other.budget.total_h, 365.0);
        // 扣除 chrome 后正文才是真正的分栏高度。
        assert!((other.budget.body_h - (365.0 - other.budget.chrome_h)).abs() < 0.01);
        assert!(img.budget.body_h > other.budget.body_h);
    }

    #[::core::prelude::v1::test]
    fn narrow_viewport_and_multiline_filters_reduce_body_before_660_cap() {
        // 窄窗：可用高度少，660 上限之下再受视口约束。
        let input = base_input(520.0, 360.0);
        let layout = layout_search_frame(&input);
        assert_eq!(layout.budget.max_total_h, 520.0 - super::super::model::SEARCH_PANEL_TOP_ANCHOR - 24.0);
        assert!(layout.budget.total_h <= layout.budget.max_total_h);
        assert!(layout.budget.body_h <= layout.budget.total_h);

        // 多行筛选：同样内容在窄窗把筛选行/芯片换行后，chrome 增高、正文相应减少。
        let mut wide = base_input(900.0, 940.0);
        wide.filters_open = true;
        wide.filters = image_filters();
        let mut narrow = wide_input_from(&wide);
        narrow.width = 240.0;
        let wide_layout = layout_search_frame(&wide);
        let narrow_layout = layout_search_frame(&narrow);
        assert!(
            narrow_layout.chrome.filters > wide_layout.chrome.filters,
            "narrow filters={} wide={}",
            narrow_layout.chrome.filters,
            wide_layout.chrome.filters
        );
        assert!(narrow_layout.chrome.chips > wide_layout.chrome.chips);
        assert!(narrow_layout.budget.body_h <= wide_layout.budget.body_h);
        // 多行来源条同样如实计入。
        let mut many = base_input(900.0, 300.0);
        many.source_filter = PanelSourceFilter::Local;
        many.external_pending = true;
        many.source_mounted = Some(vec![
            (PanelSourceFilter::All, 12),
            (PanelSourceFilter::Local, 8),
            (PanelSourceFilter::Quiet, 3),
            (PanelSourceFilter::Obsidian, 2),
            (PanelSourceFilter::Folder, 1),
            (PanelSourceFilter::Eagle, 1),
        ]);
        let single_line = search_source_bar_height(940.0, true, many.source_mounted.as_deref().unwrap(), PanelSourceFilter::Local, true);
        assert_eq!(single_line, 43.0, "独立来源下拉条实际高度 = 28 下拉框 + 14 内边距 + 1 顶边");
        let wrapped = search_source_bar_height(300.0, true, many.source_mounted.as_deref().unwrap(), PanelSourceFilter::Local, true);
        assert!(wrapped > single_line + 20.0);
        let layout_many = layout_search_frame(&many);
        assert!(layout_many.chrome.source > single_line);
        let mut embedded = wide_input_from(&wide);
        embedded.source_in_filters = true;
        embedded.source_mounted = Some(vec![(PanelSourceFilter::Local, 8)]);
        assert!(layout_search_frame(&embedded).chrome.filters > wide_layout.chrome.filters);
    }

    fn wide_input_from(input: &SearchFrameInput) -> SearchFrameInput {
        SearchFrameInput {
            width: input.width,
            viewport_h: input.viewport_h,
            panel_top: input.panel_top,
            base_body_max_h: input.base_body_max_h,
            expanded: input.expanded,
            is_few: input.is_few,
            show_source_bar: input.show_source_bar,
            source_in_filters: input.source_in_filters,
            show_source_chip: input.show_source_chip,
            source_mounted: input.source_mounted.clone(),
            source_filter: input.source_filter,
            external_pending: input.external_pending,
            filters_open: input.filters_open,
            filters: input.filters.clone(),
            banner_visible: input.banner_visible,
            multi_mode: input.multi_mode,
            results_footer_visible: input.results_footer_visible,
            body_content_h: input.body_content_h,
            split_active: input.split_active,
            selected_is_image: input.selected_is_image,
        }
    }

    #[::core::prelude::v1::test]
    fn single_result_and_zero_results_stay_compact() {
        // 单条结果：少量态隐藏分类/来源；未开双栏时不套 568/365 下限。
        let mut single = base_input(900.0, 626.0);
        single.is_few = true;
        single.show_source_bar = false;
        single.source_mounted = None;
        single.split_active = false;
        single.body_content_h = 84.0;
        let layout = layout_search_frame(&single);
        assert_eq!(layout.chrome.scopes, 0.0);
        assert_eq!(layout.chrome.source, 0.0);
        assert!(layout.budget.total_h < 365.0);

        // 空结果：无底栏、无分栏，只保留顶栏 + 紧凑提示，不占 568/365 也不受 660 撑大。
        let mut zero = base_input(900.0, 626.0);
        zero.is_few = true;
        zero.show_source_bar = false;
        zero.source_mounted = None;
        zero.split_active = false;
        zero.results_footer_visible = false;
        zero.body_content_h = SEARCH_MESSAGE_BODY_H;
        let zero_layout = layout_search_frame(&zero);
        assert_eq!(zero_layout.chrome.footer, 0.0);
        assert_eq!(zero_layout.chrome.scopes, 0.0);
        assert!(zero_layout.budget.total_h <= 61.0 + SEARCH_MESSAGE_BODY_H + 1.0);
        assert!(zero_layout.budget.total_h < 365.0);
    }

    #[::core::prelude::v1::test]
    fn collapsed_panel_keeps_single_header_line() {
        let mut input = base_input(900.0, 626.0);
        input.expanded = false;
        let layout = layout_search_frame(&input);
        assert_eq!(layout.budget.total_h, 61.0);
        assert_eq!(layout.budget.body_h, 0.0);
        assert_eq!(layout.budget.tray_h, 0.0);
    }
}
