//! 全局搜索浮层的纯逻辑：范围解析、视图状态与结果排序。
//!
//! 这里不碰 GPUI，渲染层、键盘层与单元测试共用同一套语义，
//! 避免「前缀 / 右侧范围开关 / 空态判断」各写一遍而漂移。

use crate::api::{ItemKind, ItemSummary, ScopeFilter};

/// 合并内部标题命中与外部图片命中：图像在前（内部图像 → 外部图像），剪藏/视频在后。
///
/// 外部只读图片命中保留 `origin` 来源信息，排序与分组只按 `kind`，不影响剪藏结果顺序。
pub fn merge_panel_title_hits(
    internal: &[ItemSummary],
    external: &[ItemSummary],
) -> Vec<ItemSummary> {
    let mut out = Vec::with_capacity(internal.len() + external.len());
    out.extend(
        internal
            .iter()
            .filter(|item| item.kind == ItemKind::Image)
            .cloned(),
    );
    out.extend(
        external
            .iter()
            .filter(|item| item.kind == ItemKind::Image)
            .cloned(),
    );
    out.extend(
        internal
            .iter()
            .filter(|item| item.kind != ItemKind::Image)
            .cloned(),
    );
    out
}

/// 面板状态判定（带外部图片异步查询）：内部有命中即可先展示，外部待回且零命中时显示搜索中。
pub fn panel_view_state_with_external(
    has_text: bool,
    querying: bool,
    external_pending: bool,
    has_error: bool,
    hit_count: usize,
) -> PanelViewState {
    if has_text && !querying && !has_error && hit_count > 0 {
        PanelViewState::Results
    } else {
        panel_view_state(
            has_text,
            querying || (external_pending && hit_count == 0),
            has_error,
            hit_count,
        )
    }
}

/// 面板作用域：全部 / 图像 / 剪藏。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PanelScope {
    #[default]
    All,
    Images,
    Clips,
}

impl PanelScope {
    pub fn scope_filter(self) -> Option<ScopeFilter> {
        match self {
            PanelScope::All => None,
            PanelScope::Images => Some(ScopeFilter::Gallery),
            PanelScope::Clips => Some(ScopeFilter::Clips),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PanelScope::All => crate::i18n::t("全部"),
            PanelScope::Images => crate::i18n::t("图像"),
            PanelScope::Clips => crate::i18n::t("剪藏"),
        }
    }

    /// Tab / Shift+Tab 循环：全部 → 图像 → 剪藏 → 全部。
    pub fn cycle(self, dir: i32) -> Self {
        let forward = [PanelScope::Images, PanelScope::Clips, PanelScope::All];
        let backward = [PanelScope::Clips, PanelScope::All, PanelScope::Images];
        let table = if dir < 0 { backward } else { forward };
        match self {
            PanelScope::All => table[0],
            PanelScope::Images => table[1],
            PanelScope::Clips => table[2],
        }
    }
}


/// Tab / Shift+Tab 在搜索面板内的方向判定：仅在无修饰、未组字、未收场且非长按时消费。
/// 返回 `Some(+1)`（Tab）或 `Some(-1)`（Shift+Tab）；其余情况返回 `None`（不切换）。
pub(crate) fn panel_tab_direction(
    key: &str,
    shift: bool,
    composing: bool,
    closing: bool,
    held: bool,
    cmd: bool,
    alt: bool,
) -> Option<i32> {
    if key != "tab" || composing || closing || held || cmd || alt {
        return None;
    }
    Some(if shift { -1 } else { 1 })
}

/// 解析「图: / 集:」前缀（兼容全角冒号与首尾空白）。返回作用域与去掉前缀的词。
pub fn parse_panel_query(raw: &str) -> (PanelScope, &str) {
    let trimmed = raw.trim_start();
    for (prefix, scope) in [(crate::i18n::t("图:"), PanelScope::Images), (crate::i18n::t("图："), PanelScope::Images)] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (scope, rest.trim());
        }
    }
    for (prefix, scope) in [(crate::i18n::t("集:"), PanelScope::Clips), (crate::i18n::t("集："), PanelScope::Clips)] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (scope, rest.trim());
        }
    }
    (PanelScope::All, raw.trim())
}

/// 实际生效的范围：输入框里的前缀优先，否则用右侧无槽开关的选择。
pub fn effective_panel_query(raw: &str, selected: PanelScope) -> (PanelScope, &str) {
    let (prefixed, text) = parse_panel_query(raw);
    if prefixed == PanelScope::All {
        (selected, text)
    } else {
        (prefixed, text)
    }
}

/// 点击右侧范围开关后要写回输入框的词：清掉冲突前缀，保留搜索词。
pub fn scope_switch_query(raw: &str) -> &str {
    parse_panel_query(raw).1
}

/// 搜索浮层距视口顶部的固定锚点（Spotlight / Raycast 风格向下生长）。
pub(crate) const SEARCH_PANEL_TOP_ANCHOR: f32 = 92.0;
/// 搜索浮层最大宽度。
pub(crate) const SEARCH_PANEL_WIDTH_MAX: f32 = 540.0;

/// 搜索浮层几何：位置只由视口决定，绝不随输入/结果数量/范围切换变化。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SearchPanelGeometry {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub max_h: f32,
    pub body_max_h: f32,
}

pub(crate) fn search_panel_geometry(viewport_w: f32, viewport_h: f32) -> SearchPanelGeometry {
    let width = SEARCH_PANEL_WIDTH_MAX.min((viewport_w - 24.0).max(240.0));
    let left = ((viewport_w - width) * 0.5).max(12.0);
    let top = SEARCH_PANEL_TOP_ANCHOR;
    SearchPanelGeometry {
        left,
        top,
        width,
        max_h: (viewport_h - top - 24.0).max(220.0),
        body_max_h: (viewport_h - top - 118.0).max(120.0),
    }
}

/// 浮层展开形态：空态自动收成 52px 单行，有命中才展开结果与底栏。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelViewState {
    Empty,
    Searching,
    Results,
    NoResults,
    Error,
}

/// 依据「有无关键词 / 是否仍在去抖查询 / 是否出错 / 展示命中数」判定形态。
pub fn panel_view_state(
    has_text: bool,
    querying: bool,
    has_error: bool,
    hit_count: usize,
) -> PanelViewState {
    if !has_text {
        PanelViewState::Empty
    } else if has_error {
        PanelViewState::Error
    } else if querying {
        PanelViewState::Searching
    } else if hit_count > 0 {
        PanelViewState::Results
    } else {
        PanelViewState::NoResults
    }
}

/// 结果列表的稳定展示顺序：图像标题命中在前，剪藏标题命中在后。
///
/// 返回的是 `kinds` 前 `shown` 项的下标。渲染与键盘选择共用它，
/// 保证 ↑↓ / Enter 与屏幕上看到的行严格一致。
pub fn ordered_title_indices(kinds: &[ItemKind], shown: usize) -> Vec<usize> {
    let shown = shown.min(kinds.len());
    let mut out: Vec<usize> = (0..shown)
        .filter(|&ix| kinds[ix] == ItemKind::Image)
        .collect();
    out.extend((0..shown).filter(|&ix| kinds[ix] != ItemKind::Image));
    out
}

/// 标题命中高亮：把查询按空白分词，返回忽略大小写匹配的字节区间（已合并重叠）。
pub fn title_highlight_spans(title: &str, query: &str) -> Vec<(usize, usize)> {
    let lower = title.to_lowercase();
    // 忽略大小写的匹配用同字节长度的 lower 视图；ASCII 逐字节小写，长度一致。
    let hay = if lower.len() == title.len() {
        lower.as_str()
    } else {
        title
    };
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for token in query.split_whitespace() {
        let token = token.to_lowercase();
        if token.is_empty() {
            continue;
        }
        let mut start = 0;
        while let Some(pos) = hay[start..].find(&token) {
            let begin = start + pos;
            let end = begin + token.len();
            spans.push((begin, end));
            start = end;
            if start >= hay.len() {
                break;
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (b, e) in spans {
        match merged.last_mut() {
            Some((_, pe)) if b <= *pe => *pe = (*pe).max(e),
            _ => merged.push((b, e)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::{
        PanelScope, PanelViewState, effective_panel_query, ordered_title_indices, panel_view_state,
        parse_panel_query, scope_switch_query, title_highlight_spans,
    };
    use crate::api::{ItemKind, ItemSummary, ScopeFilter};

    #[test]
    fn prefix_parses_scope_and_strips() {
        assert_eq!(parse_panel_query("图:猫"), (PanelScope::Images, "猫"));
        assert_eq!(parse_panel_query("集： 设计"), (PanelScope::Clips, "设计"));
        assert_eq!(parse_panel_query("  猫 "), (PanelScope::All, "猫"));
        assert_eq!(parse_panel_query("猫 图:"), (PanelScope::All, "猫 图:"));
        assert_eq!(parse_panel_query(""), (PanelScope::All, ""));
    }

    #[test]
    fn prefix_scope_maps_to_core_scope() {
        assert_eq!(PanelScope::All.scope_filter(), None);
        assert_eq!(
            PanelScope::Images.scope_filter(),
            Some(ScopeFilter::Gallery)
        );
        assert_eq!(PanelScope::Clips.scope_filter(), Some(ScopeFilter::Clips));
    }

    #[test]
    fn prefix_overrides_switch_and_switch_takes_over_when_prefix_cleared() {
        // 输入前缀优先，右侧开关保持同一语义。
        assert_eq!(
            effective_panel_query("图:猫", PanelScope::Clips),
            (PanelScope::Images, "猫")
        );
        assert_eq!(
            effective_panel_query("集：设计", PanelScope::All),
            (PanelScope::Clips, "设计")
        );
        // 没有前缀时，右侧开关决定范围。
        assert_eq!(
            effective_panel_query("猫", PanelScope::Images),
            (PanelScope::Images, "猫")
        );
        assert_eq!(
            effective_panel_query("猫", PanelScope::All),
            (PanelScope::All, "猫")
        );
    }

    #[test]
    fn switching_scope_cleans_conflicting_prefix_but_keeps_words() {
        assert_eq!(scope_switch_query("图:猫"), "猫");
        assert_eq!(scope_switch_query("集： 设计 "), "设计");
        assert_eq!(scope_switch_query("猫"), "猫");
        assert_eq!(scope_switch_query("图:"), "");
    }

    #[test]
    fn tab_cycle_visits_all_three_scopes_both_directions() {
        assert_eq!(PanelScope::All.cycle(1), PanelScope::Images);
        assert_eq!(PanelScope::Images.cycle(1), PanelScope::Clips);
        assert_eq!(PanelScope::Clips.cycle(1), PanelScope::All);
        assert_eq!(PanelScope::All.cycle(-1), PanelScope::Clips);
        assert_eq!(PanelScope::Clips.cycle(-1), PanelScope::Images);
    }

    #[test]
    fn repeated_tab_and_shift_tab_cycle_all_three_scopes_and_keep_input_focus() {
        use super::panel_tab_direction;
        // 连续 Tab：全部 → 图像 → 剪藏 → 全部 → 图像。
        let mut scope = PanelScope::All;
        let mut seen = vec![scope];
        for _ in 0..4 {
            let dir = panel_tab_direction("tab", false, false, false, false, false, false)
                .expect("Tab 必须切换范围");
            assert_eq!(dir, 1);
            scope = scope.cycle(dir);
            seen.push(scope);
        }
        assert_eq!(
            seen,
            vec![
                PanelScope::All,
                PanelScope::Images,
                PanelScope::Clips,
                PanelScope::All,
                PanelScope::Images,
            ]
        );
        // 连续 Shift+Tab：反向循环。
        let mut back = PanelScope::All;
        for want in [PanelScope::Clips, PanelScope::Images, PanelScope::All] {
            let dir = panel_tab_direction("tab", true, false, false, false, false, false)
                .expect("Shift+Tab 必须反向切换范围");
            assert_eq!(dir, -1);
            back = back.cycle(dir);
            assert_eq!(back, want);
        }
        // 输入法组字 / 收场 / 长按 / 带修饰键时绝不抢键。
        for (shift, composing, closing, held, cmd, alt) in [
            (false, true, false, false, false, false),
            (false, false, true, false, false, false),
            (false, false, false, true, false, false),
            (false, false, false, false, true, false),
            (false, false, false, false, false, true),
        ] {
            assert_eq!(
                panel_tab_direction("tab", shift, composing, closing, held, cmd, alt),
                None
            );
        }
        assert_eq!(
            panel_tab_direction("escape", false, false, false, false, false, false),
            None
        );
    }

    #[test]
    fn search_panel_anchor_is_fixed_regardless_of_result_content() {
        use super::{SEARCH_PANEL_TOP_ANCHOR, search_panel_geometry};
        let geo = search_panel_geometry(1360.0, 860.0);
        // 顶部固定锚点（88~110 区间），空态 / 有结果态共用同一几何。
        assert!((88.0..=110.0).contains(&SEARCH_PANEL_TOP_ANCHOR));
        assert_eq!(geo.top, SEARCH_PANEL_TOP_ANCHOR);
        assert_eq!(search_panel_geometry(1360.0, 860.0), geo);
        // 窗口宽度只影响水平居中；高度只影响下方最大可用高度，不动顶部。
        let narrow = search_panel_geometry(800.0, 600.0);
        assert_eq!(narrow.top, geo.top);
        assert_eq!(narrow.width, 540.0_f32.min(776.0));
        assert!(narrow.body_max_h <= geo.body_max_h);
    }

    #[test]
    fn view_state_collapses_empty_and_only_expands_with_content() {
        // 空态永远收成单行，不受残留命中影响。
        assert_eq!(
            panel_view_state(false, false, false, 3),
            PanelViewState::Empty
        );
        assert_eq!(
            panel_view_state(true, true, false, 0),
            PanelViewState::Searching
        );
        assert_eq!(
            panel_view_state(true, false, false, 2),
            PanelViewState::Results
        );
        assert_eq!(
            panel_view_state(true, false, false, 0),
            PanelViewState::NoResults
        );
        assert_eq!(
            panel_view_state(true, false, true, 0),
            PanelViewState::Error
        );
    }

    #[test]
    fn result_order_puts_images_before_clips_and_tracks_shown_cap() {
        let kinds = [
            ItemKind::Article,
            ItemKind::Image,
            ItemKind::Video,
            ItemKind::Image,
        ];
        assert_eq!(ordered_title_indices(&kinds, 4), vec![1, 3, 0, 2]);
        // 只展示前 2 条时，顺序仍稳定。
        assert_eq!(ordered_title_indices(&kinds, 2), vec![1, 0]);
        assert!(ordered_title_indices(&kinds, 0).is_empty());
    }

    #[test]
    fn highlight_spans_find_tokens_case_insensitive_and_merge() {
        let spans = title_highlight_spans("Sunset 海边 Sunset", "sunset 海");
        assert_eq!(spans, vec![(0, 6), (7, 10), (14, 20)]);
        // 重叠 tokens 合并。
        let spans = title_highlight_spans("abcde", "ab bc");
        assert_eq!(spans, vec![(0, 3)]);
        assert!(title_highlight_spans("标题", "").is_empty());
    }
}
