//! Collection data, selection, and layout state.

use crate::*;

pub(crate) struct CollectionState {
    pub(crate) items: Rc<Vec<ItemSummary>>,
    /// 内部图库查询返回的原始列表与总数（与外部命中合并前的基线）。
    pub(crate) base_items: Rc<Vec<ItemSummary>>,
    pub(crate) base_total: usize,
    pub(crate) rows: Rc<Vec<Size<Pixels>>>,
    pub(crate) total: usize,
    pub(crate) counts: Counts,
    /// 合并外部已验证标签计数后的统一标签计数（侧栏与标签选择器共用）。
    pub(crate) tags: Vec<TagCount>,
    /// 内部主库返回的原始标签计数。
    pub(crate) base_tags: Vec<TagCount>,
    /// 活跃外部来源的已验证标签计数（来自外部搜索索引，不按当前来源过滤）。
    pub(crate) external_tag_counts: HashMap<String, usize>,
    pub(crate) tag_counts_generation: u64,
    pub(crate) folders: Vec<Folder>,

    pub(crate) selection: Vec<ItemId>,
    pub(crate) anchor_ix: Option<usize>,
    pub(crate) sel_item: Option<(ItemId, Item, Option<Exif>)>,
    pub(crate) sel_items: Vec<Item>,
    /// 图库卡片当前悬停下标；空格无选中时用它回退。
    pub(crate) hovered_gallery_item: Option<usize>,
    /// 本次空格按下打开快看的时刻；松手 >=300ms 关闭，短按清标记并保留。
    pub(crate) space_hold_opened_at: Option<Instant>,

    pub(crate) list_handle: VirtualListScrollHandle,
    /// 图库框选：本次空白区按下后拖出的选框；None 表示未在框选。
    pub(crate) marquee: Option<MarqueeState>,
    /// 空白区按下时的锚点与组合键基线；拖拽真正开始时转成 `marquee`。
    pub(crate) marquee_anchor: Option<(Point<Pixels>, Vec<ItemId>)>,
    pub(crate) layout_sig: (u8, usize, usize, u32, bool),
    pub(crate) mason: Rc<Vec<CardPos>>,
    pub(crate) mason_bands: Rc<Vec<Vec<CardPos>>>,
    pub(crate) mason_h: f32,
    pub(crate) cols: usize,
    pub(crate) tile_w: f32,
    pub(crate) avail_w: f32,
    pub(crate) content_w: f32,
    pub(crate) reset_scroll_pending: bool,
    /// 按 `(空间, 导航)` 缓存的列表滚动偏移（逻辑像素，正数 = 向下滚过的高度）。
    /// 切空间 / 前进后退时恢复上次位置，不再强行弹回顶部。
    pub(crate) scroll_memory: HashMap<(AppSpace, String), f32>,
    /// 下一次列表换血后要恢复的滚动偏移；`None` = 按旧语义回到顶部。
    pub(crate) pending_scroll_restore: Option<f32>,
}

impl CollectionState {
    /// Reset the library-specific collection and current selection.
    pub(crate) fn reset_for_library(&mut self) {
        self.items = Rc::new(Vec::new());
        self.base_items = Rc::new(Vec::new());
        self.base_total = 0;
        self.total = 0;
        self.tags.clear();
        self.base_tags.clear();
        self.external_tag_counts.clear();
        self.tag_counts_generation = self.tag_counts_generation.wrapping_add(1);
        self.selection.clear();
        self.anchor_ix = None;
        self.sel_item = None;
        self.sel_items.clear();
        self.scroll_memory.clear();
        self.pending_scroll_restore = None;
    }
}
