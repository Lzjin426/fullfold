//! Navigation, filtering, search, and popup state.

use crate::*;

pub(crate) struct NavFilterState {
    pub(crate) nav: NavSel,
    pub(crate) sort: Sort,
    pub(crate) view_mode: ViewMode,
    pub(crate) tile_scale: f32,
    pub(crate) popup: Option<PopupKind>,
    pub(crate) popup_anchor_left: bool,
    pub(crate) popup_anim: Tween,
    pub(crate) context_menu: Option<ContextMenu>,

    pub(crate) search: Entity<InputState>,
    pub(crate) search_focused: bool,
    pub(crate) search_text: String,
    pub(crate) search_open: bool,
    pub(crate) search_dirty_at: Option<Instant>,
    /// 输入去抖：到期后才发查询（芯片点击等显式动作立即查询）。
    pub(crate) search_debounce_at: Option<Instant>,
    /// 最近一次真正发查询时的搜索词，去抖到期用它判断是否需要再查。
    pub(crate) last_query_text: String,
    /// 唯一的就地筛选条件状态（标签 / 文件夹 / 类型 / 颜色 / 格式 / 整理状态）。
    pub(crate) conds: Conditions,
    pub(crate) hist: Vec<NavSnap>,
    pub(crate) hist_ix: usize,
    /// 打开库后的首屏落点待定（计数回来后决定 收件箱 / 全部）。
    pub(crate) landing_pending: bool,
    pub(crate) tags_expanded: bool,
    pub(crate) collapsed_folders: HashSet<FolderId>,

    /// Ctrl+K 全局搜索面板。
    pub(crate) search_panel: Option<ui::search_panel::SearchPanel>,
    /// 面板打开条目后等待列表查询落地，按 id 打开。
    pub(crate) pending_panel_open: Option<ItemId>,
    /// 面板正文命中点击后要定位的词；打开剪藏阅读器时消费。
    pub(crate) pending_panel_find: Option<String>,
    /// 会话内最近搜索（不持久化）。
    pub(crate) panel_recents: Vec<String>,
}

impl NavFilterState {
    /// Reset the library-specific navigation and search inputs.
    pub(crate) fn reset_for_library(&mut self, landing_pending: bool) {
        self.nav = NavSel::All;
        // 首屏落点：计数回来后收件箱有货则切到收件箱，否则留在全部。
        // 宣发场景与性能基准（FULLFOLD_PERF）保持「全部」，避免实测对象被收件箱子集替换。
        self.landing_pending = landing_pending;
        self.search_open = false;
        self.search_focused = false;
        self.search_dirty_at = None;
        self.search_debounce_at = None;
        self.search_text.clear();
    }
}
