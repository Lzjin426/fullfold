//! Navigation, filtering, search, and popup state.

use crate::color_space::Hsv;
use crate::*;

/// 筛选浮层里二维调色板的拖拽目标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FilterPickerDrag {
    /// 饱和度 × 明度面板。
    Sv,
    /// 彩虹色相条。
    Hue,
}

/// 筛选浮层「主色」调色板的纯 UI 状态（不持久化，关闭浮层即收起）。
pub(crate) struct FilterPickerState {
    pub(crate) open: bool,
    /// 紧凑筛选菜单是否进入「更多筛选」完整能力面板。
    pub(crate) more_open: bool,
    /// 当前调色板 HSV；第一次展开时从已选颜色继承。
    pub(crate) hsv: Option<Hsv>,
    /// 调色板最近写入条件条的自定义色，用于「替换」而不是无限叠加。
    pub(crate) custom_hex: Option<String>,
    pub(crate) drag: Option<FilterPickerDrag>,
    /// 拖拽节流：两次查询之间的最小间隔。
    pub(crate) last_query_at: Option<Instant>,
    /// 色号输入框与它的 Change 订阅（打开调色板时惰性创建）。
    pub(crate) hex_input: Option<(Entity<InputState>, Subscription)>,
    /// 程序回写输入框时置位，避免 Change 回调自我循环。
    pub(crate) hex_syncing: bool,
    /// HEX 输入框当前是否持有焦点；关闭浮层时据此归还主网格焦点。
    pub(crate) hex_focused: bool,
    /// 关闭浮层后待归还网格焦点（由下一帧 render 消费，close_popup 本身拿不到 window）。
    pub(crate) restore_grid_focus: bool,
    /// 当前悬停色名（标题行右侧的安静提示）。
    pub(crate) hover_name: Option<String>,
    /// 二维调色面 / 色相条在窗口坐标里的矩形，由 canvas 探针在 prepaint 回填。
    pub(crate) sv_rect: Rc<Cell<Option<[f32; 4]>>>,
    pub(crate) hue_rect: Rc<Cell<Option<[f32; 4]>>>,
}

impl Default for FilterPickerState {
    fn default() -> Self {
        Self {
            open: false,
            more_open: false,
            hsv: None,
            custom_hex: None,
            drag: None,
            last_query_at: None,
            hex_input: None,
            hex_syncing: false,
            hex_focused: false,
            restore_grid_focus: false,
            hover_name: None,
            sv_rect: Rc::new(Cell::new(None)),
            hue_rect: Rc::new(Cell::new(None)),
        }
    }
}

impl FilterPickerState {
    pub(crate) fn hsv(&self) -> Hsv {
        self.hsv.unwrap_or(Hsv::DEFAULT)
    }

    pub(crate) fn current_hex(&self) -> String {
        self.hsv().to_hex()
    }

    /// 收起调色板并清掉瞬时交互状态（输入框保留，下次展开复用）。
    pub(crate) fn collapse(&mut self) {
        self.open = false;
        self.more_open = false;
        self.drag = None;
        self.hover_name = None;
    }

    /// 清空筛选 / 切空间 / 切库：调色板与色号记忆一并归零，避免旧色复活。
    pub(crate) fn reset(&mut self) {
        self.collapse();
        self.hsv = None;
        self.custom_hex = None;
        self.last_query_at = None;
        self.hex_focused = false;
        self.restore_grid_focus = false;
    }
}

pub(crate) struct NavFilterState {
    pub(crate) nav: NavSel,
    pub(crate) sort: Sort,
    pub(crate) view_mode: ViewMode,
    pub(crate) tile_scale: f32,
    pub(crate) popup: Option<PopupKind>,
    pub(crate) popup_anchor_left: bool,
    /// 外部仓库 `+` 菜单的点击锚点（窗口逻辑像素）；None 时退回默认左上定位。
    pub(crate) popup_anchor: Option<(f32, f32)>,
    pub(crate) popup_anim: Tween,
    /// 浮层关闭后下一帧检查焦点是否随菜单项一起从渲染树移除，必要时补还根层焦点
    /// （`close_popup` 拿不到 window；不覆盖新弹窗/输入框已拿到的焦点）。
    pub(crate) popup_focus_restore: bool,
    pub(crate) context_menu: Option<ContextMenu>,
    /// 从主菜单进入「更多」子菜单时记录父菜单，Esc/左键逐层回退。
    pub(crate) context_menu_parent: Option<ContextMenu>,
    /// 菜单关闭后下一帧只归还网格焦点（不抢新打开的输入/弹窗）。
    pub(crate) context_menu_focus_restore: bool,
    /// 侧栏原位新建/重命名文件夹输入（场景 18/19）。
    pub(crate) inline_folder: Option<crate::ui::sidebar::folder_edit::InlineFolderEdit>,
    /// 信息栏局部锚定弹层（场景 20/64 标签编辑、场景 13 已选列表）。
    pub(crate) inspector_popover: Option<crate::ui::inspector::popovers::InspectorPopover>,
    /// 侧栏文件夹 / 标签图标选择浮层（方案 A 紧凑锚定浮层）。
    pub(crate) icon_picker: Option<crate::state::icon_picker::IconPickerState>,
    /// 阅读排版按钮最近一次点击的窗口横坐标，用于 `render_typography_popover` 真实锚定。
    pub(crate) typo_anchor_x: Option<f32>,
    /// 阅读顶栏「排版 / 更多」按钮右缘到阅读面板右缘的偏移（与 `ReaderHeaderPlan`
    /// 同源，含窗口控制避让与信息栏展开后的半宽变化）；真实矩形缺失时作定位兜底。
    pub(crate) reader_typo_right_inset: f32,
    pub(crate) reader_more_right_inset: f32,
    /// 可见缩略图窗口矩形登记表（场景 15 快看飞入/飞出）。
    pub(crate) tile_rects: crate::ui::shared::tile_rects::TileRectRegistry,
    /// 标签浮层批次提交递增号、在飞批次与按 (库根, 批次号) 独立保存的失败队列（场景 20/64）。
    pub(crate) tag_batch_seq: u64,
    pub(crate) pending_tag_batch: Vec<crate::ui::inspector::tag_batch::PendingTagBatch>,
    pub(crate) failed_tag_batches: Vec<crate::ui::inspector::tag_batch::FailedTagBatch>,
    pub(crate) failed_external_tag_batches:
        Vec<crate::ui::inspector::tag_batch::FailedExternalTagBatch>,
    /// 在飞的「撤回新建文件夹」条目：失败时压回 `undo_stack` 以便重试。
    pub(crate) pending_folder_undo: Option<(String, String, std::path::PathBuf)>,
    /// 筛选与排序浮层里主色调色板的交互状态。
    pub(crate) filter_picker: FilterPickerState,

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
    /// 面板批注命中点击后要定位的高亮 ID；打开剪藏阅读器时消费。
    pub(crate) pending_panel_highlight: Option<String>,
    /// 独立窗「查看网页快照」定位：目标正文提交后优先切快照并消费一次。
    pub(crate) pending_reader_snapshot: Option<ItemId>,
    /// 会话内最近搜索（不持久化）。
    pub(crate) panel_recents: Vec<String>,
    /// 会话内最近打开（搜索面板「最近打开」分组，不持久化）。
    pub(crate) panel_recent_opened: Vec<ui::search_panel::RecentOpenedEntry>,
    /// 搜索批量「移动」等待新建文件夹回包后归入的目标。
    pub(crate) panel_move_pending: Option<ui::search_panel::PendingFolderMove>,
    /// 从搜索面板跳转命中后保留的返回状态（查询、筛选、预览与稳定命中）。
    pub(crate) last_search_return: Option<ui::search_panel::SearchReturnState>,
    /// ⌘J 全局快捷跳转浮层（打开时独占按键，关闭归还焦点）。
    pub(crate) quick_jump: Option<ui::quick_jump::QuickJumpOverlay>,
    /// ⌘J「最近去过」：按图库维度持久化，最多 5 条。
    pub(crate) quick_jump_recents: state::quick_jump::QuickJumpRecents,
    /// ⌘J 全作用域目的地缓存（Gallery + Clips），随统计刷新同步更新。
    pub(crate) quick_jump_destinations: state::quick_jump::QuickJumpDestinationState,
}

impl NavFilterState {
    /// 统一收起右键菜单、信息栏锚定浮层与侧栏原位文件夹输入。
    pub(crate) fn clear_transients(&mut self) {
        self.context_menu = None;
        self.context_menu_parent = None;
        self.context_menu_focus_restore = false;
        self.popup_focus_restore = false;
        self.inspector_popover = None;
        self.icon_picker = None;
        self.inline_folder = None;
    }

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
        self.last_search_return = None;
        self.search_panel = None;
        // 换库：旧库浮层关闭；最近去过按库隔离保存在 recents 映射中。
        self.quick_jump = None;
        self.quick_jump_destinations.reset();
        self.pending_panel_open = None;
        self.pending_panel_find = None;
        self.pending_panel_highlight = None;
        self.pending_reader_snapshot = None;
        self.panel_recents.clear();
        self.panel_recent_opened.clear();
        self.panel_move_pending = None;
        self.inline_folder = None;
        self.inspector_popover = None;
        self.icon_picker = None;
        self.typo_anchor_x = None;
        self.reader_typo_right_inset = 0.0;
        self.reader_more_right_inset = 0.0;
        self.tile_rects.clear();
        self.pending_tag_batch.clear();
        self.failed_tag_batches.clear();
        self.failed_external_tag_batches.clear();
        self.pending_folder_undo = None;
        // 切库后旧库的调色板 / 自定义色 / 收起态全部作废。
        self.filter_picker.reset();
        self.popup_focus_restore = false;
    }
}
