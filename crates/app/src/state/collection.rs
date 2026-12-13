//! Collection data, selection, and layout state.

use crate::*;

pub(crate) struct CollectionState {
    pub(crate) items: Rc<Vec<ItemSummary>>,
    pub(crate) rows: Rc<Vec<Size<Pixels>>>,
    pub(crate) total: usize,
    pub(crate) counts: Counts,
    pub(crate) tags: Vec<TagCount>,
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
}

impl CollectionState {
    /// Reset the library-specific collection and current selection.
    pub(crate) fn reset_for_library(&mut self) {
        self.items = Rc::new(Vec::new());
        self.total = 0;
        self.selection.clear();
        self.anchor_ix = None;
        self.sel_item = None;
        self.sel_items.clear();
    }
}
