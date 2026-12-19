//! 搜索面板整框高度预算（第四版精修稿）。
//!
//! 以整块面板（顶栏 + 分类行/来源 + 提示条 + 正文/预览 + 底栏）为唯一预算：
//! - 双栏有结果总高下限 568（选中图片）/ 365（其余），上限 660 并受视口约束；
//! - 少量结果（few）隐藏分类行，空结果不占双栏/底栏，正文按真实内容高度分配。

use crate::ui::search_panel::PanelViewState;

pub(crate) const SEARCH_HEADER_H: f32 = 61.0;
pub(crate) const SEARCH_TOTAL_MAX_H: f32 = 660.0;
pub(crate) const SEARCH_SPLIT_MIN_TOTAL_IMAGE: f32 = 568.0;
pub(crate) const SEARCH_SPLIT_MIN_TOTAL_OTHER: f32 = 365.0;
pub(crate) const SEARCH_FRAME_BORDER_H: f32 = 1.0;
/// 分类行：27px 按钮 + 11px 下边距。
pub(crate) const SEARCH_SCOPES_H: f32 = 38.0;
pub(crate) const SEARCH_FOOTER_H: f32 = 38.0;
pub(crate) const SEARCH_MULTI_FOOTER_H: f32 = 38.0;
pub(crate) const SEARCH_BANNER_H: f32 = 36.0;
pub(crate) const SEARCH_MESSAGE_BODY_H: f32 = 60.0;
pub(crate) const SEARCH_RECENTS_BODY_H: f32 = 88.0;
/// 空结果块：「没有符合条件的结果」+「清除条件」按钮（上下 28 内边距 + 文案 19 + 间距 12 + 按钮 29）。
pub(crate) const SEARCH_FILTERED_EMPTY_PAD_Y: f32 = 28.0;
pub(crate) const SEARCH_FILTERED_EMPTY_LINE_H: f32 = 19.0;
pub(crate) const SEARCH_FILTERED_EMPTY_GAP: f32 = 12.0;
pub(crate) const SEARCH_FILTERED_EMPTY_RESET_H: f32 = 29.0;
pub(crate) const SEARCH_FILTERED_EMPTY_BODY_H: f32 = SEARCH_FILTERED_EMPTY_PAD_Y * 2.0
    + SEARCH_FILTERED_EMPTY_LINE_H
    + SEARCH_FILTERED_EMPTY_GAP
    + SEARCH_FILTERED_EMPTY_RESET_H;
pub(crate) const SEARCH_EMPTY_PAD_Y: f32 = SEARCH_FILTERED_EMPTY_PAD_Y;
pub(crate) const SEARCH_EMPTY_GAP: f32 = SEARCH_FILTERED_EMPTY_GAP;
pub(crate) const SEARCH_EMPTY_BUTTON_H: f32 = SEARCH_FILTERED_EMPTY_RESET_H;
/// 结果列表内边距（search-v4 定稿 `#inside{padding:8px 10px 10px}`）。
pub(crate) const SEARCH_RESULT_LIST_PAD_X: f32 = 10.0;
pub(crate) const SEARCH_RESULT_LIST_PAD_TOP: f32 = 8.0;
pub(crate) const SEARCH_RESULT_LIST_PAD_BOTTOM: f32 = 10.0;
pub(crate) const SEARCH_RESULT_ROW_PAD_Y: f32 = 10.0;
pub(crate) const SEARCH_RESULT_ROW_PAD_X: f32 = 12.0;
pub(crate) const SEARCH_RESULT_ROW_GAP: f32 = 12.0;
pub(crate) const SEARCH_RESULT_ROW_CONTENT_H: f32 = 42.0;
pub(crate) const SEARCH_RESULT_THUMB_W: f32 = 50.0;
pub(crate) const SEARCH_RESULT_ROW_H: f32 =
    SEARCH_RESULT_ROW_PAD_Y * 2.0 + SEARCH_RESULT_ROW_CONTENT_H;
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

/// 正文内容高度判定：空态块使用真实内容高度，不套 60px 单行提示预算。
pub(crate) fn search_body_content_h(
    show_recents: bool,
    view: PanelViewState,
    _filtered_empty: bool,
    list_content_h: f32,
) -> f32 {
    if show_recents {
        SEARCH_RECENTS_BODY_H
    } else if view == PanelViewState::Results {
        list_content_h
    } else if view == PanelViewState::Empty {
        0.0
    } else if view == PanelViewState::NoResults {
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
    pub chips: f32,
    pub banner: f32,
    pub footer: f32,
}

impl SearchChromeHeights {
    pub(crate) fn sum(&self) -> f32 {
        self.header + self.scopes + self.chips + self.banner + self.footer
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

pub(crate) fn search_scopes_height(expanded: bool, is_few: bool) -> f32 {
    if expanded && !is_few { SEARCH_SCOPES_H } else { 0.0 }
}

pub(crate) fn search_footer_height(expanded: bool, multi_mode: bool, has_footer: bool) -> f32 {
    if !expanded {
        0.0
    } else if multi_mode {
        SEARCH_MULTI_FOOTER_H
    } else if has_footer {
        SEARCH_FOOTER_H
    } else {
        0.0
    }
}

/// 全框高度预算：双栏下限与 660 上限均作用在整框总高上，而不是分栏正文。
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

/// 一次全框布局所需的全部输入（渲染层按实际状态填写）。
pub(crate) struct SearchFrameInput {
    pub width: f32,
    pub viewport_h: f32,
    pub panel_top: f32,
    pub expanded: bool,
    pub is_few: bool,
    pub chips_height: f32,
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
}

pub(crate) fn layout_search_frame(input: &SearchFrameInput) -> SearchFrameLayout {
    let _ = input.width;
    let chrome = SearchChromeHeights {
        header: SEARCH_HEADER_H,
        scopes: search_scopes_height(input.expanded, input.is_few),
        chips: if input.expanded { input.chips_height.max(0.0) } else { 0.0 },
        banner: if input.banner_visible && input.expanded {
            SEARCH_BANNER_H
        } else {
            0.0
        },
        footer: search_footer_height(input.expanded, input.multi_mode, input.results_footer_visible),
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
    SearchFrameLayout { chrome, budget }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input(viewport_h: f32, width: f32) -> SearchFrameInput {
        SearchFrameInput {
            width,
            viewport_h,
            panel_top: 92.0,
            expanded: true,
            is_few: false,
            chips_height: 0.0,
            banner_visible: false,
            multi_mode: false,
            results_footer_visible: true,
            body_content_h: 300.0,
            split_active: true,
            selected_is_image: true,
        }
    }

    #[test]
    fn full_frame_budget_caps_660_and_counts_real_chrome() {
        let layout = layout_search_frame(&base_input(900.0, 940.0));
        // 900 高：可用 784，但总高上限 660；chrome = 61 + 38 + 38 + 1。
        assert_eq!(layout.budget.max_total_h, 660.0);
        // 300 正文 + chrome 138 低于双栏下限 568；长内容才顶到 660。
        assert_eq!(layout.budget.total_h, 568.0);
        assert_eq!(layout.chrome.scopes, 38.0);
        assert_eq!(layout.budget.chrome_h, 61.0 + 38.0 + 38.0 + 1.0);
        assert!((layout.budget.body_h - (layout.budget.total_h - layout.budget.chrome_h)).abs() < 0.01);
        // 长内容顶满 660，正文拿到扣除实际 chrome 后的全部余量。
        let mut long = base_input(900.0, 940.0);
        long.body_content_h = 2000.0;
        assert_eq!(layout_search_frame(&long).budget.total_h, 660.0);
        // 少量结果隐藏分类行并保持紧凑。
        let mut few = base_input(900.0, 626.0);
        few.is_few = true;
        few.split_active = false;
        few.body_content_h = 96.0;
        let few_layout = layout_search_frame(&few);
        assert_eq!(few_layout.chrome.scopes, 0.0);
        assert!(few_layout.budget.total_h < 365.0);
    }

    #[test]
    fn split_floor_is_whole_frame_total_for_image_and_other() {
        let mut input = base_input(900.0, 940.0);
        input.body_content_h = 80.0;
        let img = layout_search_frame(&input);
        assert_eq!(img.budget.total_h, 568.0);
        assert!(img.budget.body_h >= 120.0);
        input.selected_is_image = false;
        let other = layout_search_frame(&input);
        assert_eq!(other.budget.total_h, 365.0);
        assert!((other.budget.body_h - (365.0 - other.budget.chrome_h)).abs() < 0.01);
    }

    #[test]
    fn narrow_viewport_banner_and_footer_reduce_body() {
        let layout = layout_search_frame(&base_input(520.0, 360.0));
        assert_eq!(layout.budget.max_total_h, 520.0 - 92.0 - 24.0);
        assert!(layout.budget.total_h <= layout.budget.max_total_h);
        assert!(layout.budget.body_h <= layout.budget.total_h);
        let mut with_banner = base_input(900.0, 940.0);
        with_banner.banner_visible = true;
        assert_eq!(layout_search_frame(&with_banner).chrome.banner, 36.0);
        let mut with_chips = base_input(900.0, 940.0);
        with_chips.chips_height = 39.0;
        let chips_layout = layout_search_frame(&with_chips);
        assert_eq!(chips_layout.chrome.chips, 39.0);
        let base_900 = layout_search_frame(&base_input(900.0, 940.0));
        assert!(chips_layout.budget.body_h < base_900.budget.body_h);
        let mut multi = base_input(900.0, 940.0);
        multi.multi_mode = true;
        assert_eq!(layout_search_frame(&multi).chrome.footer, 38.0);
    }

    #[test]
    fn collapsed_zero_empty_and_message_states_stay_compact() {
        let mut input = base_input(900.0, 626.0);
        input.expanded = false;
        let collapsed = layout_search_frame(&input);
        assert_eq!(collapsed.budget.total_h, 61.0);
        assert_eq!(collapsed.budget.body_h, 0.0);
        assert_eq!(collapsed.budget.tray_h, 0.0);

        // 空结果：无底栏、无分栏，只保留顶栏 + 空态块 + 分类行。
        let mut zero = base_input(900.0, 626.0);
        zero.split_active = false;
        zero.results_footer_visible = false;
        zero.body_content_h = super::search_body_content_h(false, PanelViewState::NoResults, true, 0.0);
        assert_eq!(zero.body_content_h, SEARCH_FILTERED_EMPTY_BODY_H);
        let zero_layout = layout_search_frame(&zero);
        assert_eq!(zero_layout.chrome.footer, 0.0);
        assert!(zero_layout.budget.total_h < 365.0);
        assert_eq!(
            super::search_body_content_h(false, PanelViewState::Searching, false, 0.0),
            SEARCH_MESSAGE_BODY_H
        );

        // 单类型标签虽只有 1 条也不进入 few（分类行保持可见，由 is_few 外部判定）。
        let few = search_scopes_height(true, true);
        assert_eq!(few, 0.0);
        assert_eq!(search_scopes_height(true, false), SEARCH_SCOPES_H);
    }
}
