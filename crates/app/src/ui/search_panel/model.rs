//! 全局搜索浮层的纯逻辑：范围解析、视图状态与结果排序。
//!
//! 这里不碰 GPUI，渲染层、键盘层与单元测试共用同一套语义，
//! 避免「前缀 / 右侧范围开关 / 空态判断」各写一遍而漂移。

use super::{now_ms, PanelFilters, PanelHit, SearchPanel};
use crate::api::{
    AnnotationHit, BodyHit, ExternalItemOrigin, FolderHit, FolderId, ItemId, ItemKind,
    ItemSourceKind, ItemSummary, ScopeFilter,
};

/// 统一搜索的来源筛选维度（全部 / Fullfold 本地 / Quiet / Obsidian / 本机文件夹 / Eagle）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PanelSourceFilter {
    #[default]
    All,
    Local,
    Quiet,
    Obsidian,
    Folder,
    Eagle,
}

impl PanelSourceFilter {
    pub const ALL_OPTIONS: [Self; 6] = [
        Self::All,
        Self::Local,
        Self::Quiet,
        Self::Obsidian,
        Self::Folder,
        Self::Eagle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => crate::i18n::t("全部来源"),
            Self::Local => "Fullfold",
            Self::Quiet => "Quiet",
            Self::Obsidian => "Obsidian",
            Self::Folder => crate::i18n::t("本机文件夹"),
            Self::Eagle => "Eagle",
        }
    }

    pub fn matches_item(self, item: &ItemSummary) -> bool {
        match self {
            Self::All => true,
            Self::Local => item.origin.is_none(),
            Self::Quiet => item.origin.as_ref().is_some_and(|o| o.source == ItemSourceKind::Quiet),
            Self::Obsidian => item
                .origin
                .as_ref()
                .is_some_and(|o| o.source == ItemSourceKind::Obsidian),
            Self::Folder => item
                .origin
                .as_ref()
                .is_some_and(|o| o.source == ItemSourceKind::Folder),
            Self::Eagle => item
                .origin
                .as_ref()
                .is_some_and(|o| o.source == ItemSourceKind::Eagle),
        }
    }

    pub fn includes_internal_body(self) -> bool {
        matches!(self, Self::All | Self::Local)
    }
}

/// 按来源筛选合并后的标题命中列表。
pub fn filter_panel_title_hits(hits: &[ItemSummary], filter: PanelSourceFilter) -> Vec<ItemSummary> {
    if filter == PanelSourceFilter::All {
        return hits.to_vec();
    }
    hits.iter()
        .filter(|item| filter.matches_item(item))
        .cloned()
        .collect()
}

/// 统计各来源命中条数（用于筛选条角标；正文命中计入 All 与 Local）。
pub fn count_panel_sources(
    internal: &[ItemSummary],
    external: &[ItemSummary],
    body_count: usize,
) -> [(PanelSourceFilter, usize); 6] {
    let local = internal.len() + body_count;
    let mut quiet = 0usize;
    let mut obsidian = 0usize;
    let mut folder = 0usize;
    let mut eagle = 0usize;
    for item in external {
        if let Some(origin) = &item.origin {
            match origin.source {
                ItemSourceKind::Quiet => quiet += 1,
                ItemSourceKind::Obsidian => obsidian += 1,
                ItemSourceKind::Folder => folder += 1,
                ItemSourceKind::Eagle => eagle += 1,
                ItemSourceKind::Internal => {}
            }
        }
    }
    let all = local + quiet + obsidian + folder + eagle;
    [
        (PanelSourceFilter::All, all),
        (PanelSourceFilter::Local, local),
        (PanelSourceFilter::Quiet, quiet),
        (PanelSourceFilter::Obsidian, obsidian),
        (PanelSourceFilter::Folder, folder),
        (PanelSourceFilter::Eagle, eagle),
    ]
}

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
    has_criteria: bool,
    querying: bool,
    external_pending: bool,
    has_error: bool,
    hit_count: usize,
) -> PanelViewState {
    if has_criteria && !querying && !has_error && hit_count > 0 {
        PanelViewState::Results
    } else {
        panel_view_state(
            has_criteria,
            querying || (external_pending && hit_count == 0),
            has_error,
            hit_count,
        )
    }
}

/// 空词浏览态是否激活：类型标签、来源筛选、组合筛选或来源下拉任一处于活动。
/// 用于把空查询从「最近搜索」切到全库真实匹配结果，并驱动面板展开与多选入口。
pub fn panel_browse_active(
    scope: PanelScope,
    type_tab: PanelType,
    source_filter: PanelSourceFilter,
    filters_active: bool,
    multi_mode: bool,
) -> bool {
    scope != PanelScope::All
        || type_tab != PanelType::All
        || source_filter != PanelSourceFilter::All
        || filters_active
        || multi_mode
}

/// 分类行类型标签（第四版精修稿：全部 / 图片 / 文章 / 视频 / 批注 / 文件夹）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PanelType {
    #[default]
    All,
    Image,
    Article,
    Video,
    Annotation,
    Folder,
}

impl PanelType {
    pub const TABS: [Self; 6] = [
        Self::All,
        Self::Image,
        Self::Article,
        Self::Video,
        Self::Annotation,
        Self::Folder,
    ];
    /// 结果区分组顺序（全部时）：文章 → 图片 → 视频 → 批注 → 文件夹。
    pub const GROUPS: [Self; 5] = [
        Self::Article,
        Self::Image,
        Self::Video,
        Self::Annotation,
        Self::Folder,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => crate::i18n::t("全部"),
            Self::Image => crate::i18n::t("图片"),
            Self::Article => crate::i18n::t("文章"),
            Self::Video => crate::i18n::t("视频"),
            Self::Annotation => crate::i18n::t("批注"),
            Self::Folder => crate::i18n::t("文件夹"),
        }
    }
}

/// 可见结果行引用：标题命中下标或正文命中下标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelRowRef {
    Title(usize),
    Body(usize),
    Annotation(usize),
    Folder(usize),
}

/// 一个类型分组的可见切片（计数为截断前总数，用于「查看全部」与标签计数）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelGroupRows {
    pub kind: PanelType,
    pub count: usize,
    pub rows: Vec<PanelRowRef>,
    pub truncated: bool,
}

/// 分类计数（顺序同 [`PanelType::TABS`]：全部/图片/文章/视频/批注/文件夹）。
pub fn count_panel_types(
    titles: &[ItemSummary],
    body_count: usize,
    annotation_count: usize,
    folder_count: usize,
) -> [usize; 6] {
    let mut image = 0usize;
    let mut article = body_count;
    let mut video = 0usize;
    for item in titles {
        match item.kind {
            ItemKind::Image => image += 1,
            ItemKind::Article => article += 1,
            ItemKind::Video => video += 1,
        }
    }
    let all = titles.len() + body_count + annotation_count + folder_count;
    [all, image, article, video, annotation_count, folder_count]
}

/// 类型标签计数索引（`PanelType::All` 无枚举下标，单独换算）。
fn type_tab_index(kind: PanelType) -> usize {
    match kind {
        PanelType::All => 0,
        PanelType::Image => 1,
        PanelType::Article => 2,
        PanelType::Video => 3,
        PanelType::Annotation => 4,
        PanelType::Folder => 5,
    }
}

pub fn panel_type_count(counts: &[usize; 6], kind: PanelType) -> usize {
    counts[type_tab_index(kind)]
}

/// 全部标签时各类型可见上限（精修稿：图片 6，其余 2）；单类型标签显示全部已加载命中。
pub fn panel_type_slice_cap(kind: PanelType) -> usize {
    if kind == PanelType::Image { 6 } else { 2 }
}

/// 生成当前标签下的可见分组切片（全部：每组按上限截断并标 `truncated`；单类型：整组全显）。
/// `annotation_total` / `folder_total` 为真实命中总数，组头计数与截断标记始终按总数展示。
pub fn plan_panel_groups(
    type_tab: PanelType,
    titles: &[ItemSummary],
    body_count: usize,
    annotations: &[AnnotationHit],
    annotation_total: usize,
    folders: &[FolderHit],
    folder_total: usize,
) -> Vec<PanelGroupRows> {
    let mut groups = Vec::new();
    for group in PanelType::GROUPS {
        if type_tab != PanelType::All && type_tab != group {
            continue;
        }
        let mut raw: Vec<PanelRowRef> = Vec::new();
        match group {
            PanelType::Article => {
                for (ix, item) in titles.iter().enumerate() {
                    if item.kind == ItemKind::Article {
                        raw.push(PanelRowRef::Title(ix));
                    }
                }
                for ix in 0..body_count {
                    raw.push(PanelRowRef::Body(ix));
                }
            }
            PanelType::Image => {
                for (ix, item) in titles.iter().enumerate() {
                    if item.kind == ItemKind::Image {
                        raw.push(PanelRowRef::Title(ix));
                    }
                }
            }
            PanelType::Video => {
                for (ix, item) in titles.iter().enumerate() {
                    if item.kind == ItemKind::Video {
                        raw.push(PanelRowRef::Title(ix));
                    }
                }
            }
            PanelType::Annotation => {
                for ix in 0..annotations.len() {
                    raw.push(PanelRowRef::Annotation(ix));
                }
            }
            PanelType::Folder => {
                for ix in 0..folders.len() {
                    raw.push(PanelRowRef::Folder(ix));
                }
            }
            PanelType::All => {}
        }
        if raw.is_empty() {
            continue;
        }
        let count = match group {
            PanelType::Annotation => annotation_total.max(raw.len()),
            PanelType::Folder => folder_total.max(raw.len()),
            _ => raw.len(),
        };
        let cap = if type_tab == PanelType::All {
            panel_type_slice_cap(group)
        } else {
            count
        };
        let rows: Vec<PanelRowRef> = raw.into_iter().take(cap).collect();
        let truncated = count > rows.len();
        groups.push(PanelGroupRows { kind: group, count, rows, truncated });
    }
    groups
}

/// 「多选」按钮可用性：空查询态（最近搜索/空词浏览）可直接下载全库图片；
/// 有查询时仅当存在图片命中或已处于多选态才显示，无图片/无结果不占位。
pub fn search_multi_button_visible(multi_mode: bool, query_empty: bool, image_hits: usize) -> bool {
    multi_mode || query_empty || image_hits > 0
}

/// 会话内最近打开的命中（搜索面板「最近打开」分组；切库清空）。
#[derive(Clone, Debug)]
pub enum RecentOpenedEntry {
    Item(ItemSummary),
    Body(BodyHit),
    Annotation(AnnotationHit),
    Folder(FolderHit),
}

impl RecentOpenedEntry {
    pub fn id(&self) -> String {
        match self {
            Self::Item(item) => item.id.clone(),
            Self::Body(body) => body.id.clone(),
            Self::Annotation(hit) => format!("ann:{}:{}", hit.item_id, hit.highlight_id),
            Self::Folder(folder) => format!("folder:{}", folder.id),
        }
    }
    pub fn title(&self) -> &str {
        match self {
            Self::Item(item) => &item.title,
            Self::Body(body) => &body.title,
            Self::Annotation(hit) => {
                if !hit.note.trim().is_empty() {
                    &hit.note
                } else if !hit.quote.trim().is_empty() {
                    &hit.quote
                } else {
                    &hit.item_title
                }
            }
            Self::Folder(folder) => &folder.name,
        }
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
    // 第四版整框上限 660，并受当前可用视口高度约束；正文基准高度不高于整框上限。
    let available = (viewport_h - top - 24.0).max(220.0);
    let max_h = available.min(660.0);
    SearchPanelGeometry {
        left,
        top,
        width,
        max_h,
        body_max_h: (viewport_h - top - 118.0).max(120.0).min(max_h),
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

/// 搜索面板跳转后保留的返回状态：查询、筛选、预览与稳定命中身份。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchReturnState {
    pub query: String,
    pub scope: PanelScope,
    pub type_tab: PanelType,
    pub source_filter: PanelSourceFilter,
    pub filters: PanelFilters,
    pub preview_open: bool,
    pub hit: SearchReturnHit,
    /// 旧行号兜底：稳定命中未恢复时回到原平铺行。
    pub flat: usize,
}

/// 稳定命中身份：内部标题用条目 ID，外部图片用 origin，正文用条目 ID + 正文行位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchReturnHit {
    InternalId(ItemId),
    ExternalOrigin(ExternalItemOrigin),
    Body { item_id: ItemId, position: usize },
    Annotation { item_id: ItemId, highlight_id: String },
    Folder(FolderId),
}

impl SearchReturnState {
    pub fn capture(panel: &SearchPanel, flat: usize) -> Option<Self> {
        let hit = match panel.hit_at(flat)? {
            PanelHit::Title(item) => match item.origin.clone() {
                Some(origin) => SearchReturnHit::ExternalOrigin(origin),
                None => SearchReturnHit::InternalId(item.id.clone()),
            },
            PanelHit::Body(body) => SearchReturnHit::Body {
                item_id: body.id.clone(),
                position: panel
                    .body_hits
                    .iter()
                    .position(|b| b.id == body.id)
                    .unwrap_or(0),
            },
            PanelHit::Annotation(hit) => SearchReturnHit::Annotation {
                item_id: hit.item_id.clone(),
                highlight_id: hit.highlight_id.clone(),
            },
            PanelHit::Folder(folder) => SearchReturnHit::Folder(folder.id.clone()),
        };
        Some(Self {
            query: panel.query.clone(),
            scope: panel.scope,
            type_tab: panel.type_tab,
            source_filter: panel.source_filter,
            filters: panel.v3.filters.clone(),
            preview_open: panel.v3.preview_open,
            hit,
            flat,
        })
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/search_panel_model_tests.rs"]
mod tests;
