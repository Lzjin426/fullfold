//! Collection data, selection, and layout state.

use crate::*;

/// 某个空间上一次成功应用的内部查询结果快照。
///
/// 切空间时先用它同步换出正确空间的数据，再异步刷新；同 id 的查询回包不会重建行。
#[derive(Clone)]
pub(crate) struct SpaceListSnapshot {
    pub(crate) query_key: String,
    pub(crate) base_items: Rc<Vec<ItemSummary>>,
    pub(crate) base_total: usize,
}

/// 列表 diff 结果：决定是否需要重建虚拟列表行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListChange {
    /// 条目与顺序完全一致：沿用旧 Rc，不重建行。
    Unchanged,
    /// 同 id 同顺序、仅展示字段变化：更新条目但不重建行高模型。
    ContentOnly,
    /// 条目集合、顺序或行高相关字段变化：需要重建行。
    Relayout,
}

/// 计算当前查询的唯一键（筛选条件 + 排序）；用于判断空间缓存是否仍对应当前视图。
pub(crate) fn query_key_for(filter: &Filter, sort: Sort) -> String {
    format!("{filter:?}|{sort:?}")
}

/// 紧凑布局快照项：只保存行高/布局模型真正依赖的字段，不再与 `collection.items`
/// 共享整份 `Rc<Vec<ItemSummary>>`，避免已读状态等原地改写触发整列深拷贝。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayoutItem {
    pub(crate) id: String,
    pub(crate) kind: ItemKind,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) has_cover: bool,
    pub(crate) has_platform: bool,
    pub(crate) has_excerpt: bool,
}

impl LayoutItem {
    pub(crate) fn from_summary(item: &ItemSummary) -> Self {
        Self {
            id: item.id.clone(),
            kind: item.kind,
            width: item.width,
            height: item.height,
            has_cover: item.has_cover,
            has_platform: item.platform.is_some(),
            has_excerpt: item
                .excerpt
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty()),
        }
    }

    fn matches_summary(&self, next: &ItemSummary, space: AppSpace) -> bool {
        layout_fields_match(
            (&self.id, self.kind, self.width, self.height, self.has_cover, self.has_platform, self.has_excerpt),
            next,
            space,
        )
    }
}

/// 构造列表布局快照（紧凑字段副本）。
pub(crate) fn layout_snapshot(items: &[ItemSummary]) -> Rc<Vec<LayoutItem>> {
    Rc::new(items.iter().map(LayoutItem::from_summary).collect())
}

fn layout_fields_match(
    prev: (&str, ItemKind, u32, u32, bool, bool, bool),
    next: &ItemSummary,
    space: AppSpace,
) -> bool {
    let (id, kind, width, height, has_cover, has_platform, has_excerpt) = prev;
    if id != next.id {
        return false;
    }
    let next_excerpt = next
        .excerpt
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if space == AppSpace::Clips {
        // 剪藏卡片高度由类型 / 封面 / 平台视频 / 摘要存在性决定。
        return kind == next.kind
            && has_cover == next.has_cover
            && has_platform == next.platform.is_some()
            && has_excerpt == next_excerpt;
    }
    // 图库瀑布流按宽高算卡片高；方格/列表行高与条目细节无关。
    kind == next.kind && width == next.width && height == next.height
}

/// 行高模型是否依赖这些字段（仅此范围内变化可免重建行）。
fn same_layout_model(prev: &ItemSummary, next: &ItemSummary, space: AppSpace) -> bool {
    if prev.id != next.id {
        return false;
    }
    if space == AppSpace::Clips {
        // 剪藏卡片高度由类型 / 封面 / 平台视频 / 摘要存在性决定。
        return prev.kind == next.kind
            && prev.has_cover == next.has_cover
            && prev.platform.is_some() == next.platform.is_some()
            && prev
                .excerpt
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
                == next
                    .excerpt
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty());
    }
    // 图库瀑布流按宽高算卡片高；方格/列表行高与条目细节无关。
    prev.kind == next.kind && prev.width == next.width && prev.height == next.height
}

/// 比较前后列表并给出 diff 级别。
pub(crate) fn list_change(prev: &[ItemSummary], next: &[ItemSummary], space: AppSpace) -> ListChange {
    if prev == next {
        return ListChange::Unchanged;
    }
    if prev.len() != next.len() {
        return ListChange::Relayout;
    }
    let mut layout_same = true;
    for (a, b) in prev.iter().zip(next.iter()) {
        if a.id != b.id {
            return ListChange::Relayout;
        }
        if layout_same && !same_layout_model(a, b, space) {
            layout_same = false;
        }
    }
    if layout_same {
        ListChange::ContentOnly
    } else {
        ListChange::Relayout
    }
}

/// 列表外入口跳转到指定剪藏时挂起的一次性定位请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingReveal {
    pub(crate) id: ItemId,
    pub(crate) library_generation: u64,
}

/// 一次性 reveal 请求在当前帧的裁决结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RevealOutcome {
    /// 没有待处理请求。
    Idle,
    /// 目标空间/列表/布局尚未就绪：保留请求，等待下一帧。
    Wait,
    /// 已就绪：消费请求并返回目标下标；调用方仅此一次滚入视口。
    Reveal(usize),
    /// 换库/换空间/筛选后目标已不在列表：作废旧请求。
    Drop,
}

/// diff 合并列表：内容完全一致时复用原 `Rc`（列表对象与行都不重建）。
pub(crate) fn diff_items_rc(
    prev: &Rc<Vec<ItemSummary>>,
    next: Vec<ItemSummary>,
    space: AppSpace,
) -> (Rc<Vec<ItemSummary>>, ListChange) {
    let change = list_change(prev.as_slice(), &next, space);
    if change == ListChange::Unchanged {
        (prev.clone(), change)
    } else {
        (Rc::new(next), change)
    }
}

/// 应用新列表：展示列表可原地复用旧 `Rc`（内容相同），但布局变化必须对照
/// **上次重建行时的紧凑布局快照** `layout_basis`，防止原地改写后的 items 掩盖宽高变化。
pub(crate) fn apply_list_update(
    display: &Rc<Vec<ItemSummary>>,
    layout_basis: &Rc<Vec<LayoutItem>>,
    next: Vec<ItemSummary>,
    space: AppSpace,
) -> (Rc<Vec<ItemSummary>>, ListChange) {
    let layout_same = layout_basis.len() == next.len()
        && layout_basis
            .iter()
            .zip(next.iter())
            .all(|(prev, item)| prev.matches_summary(item, space));
    let same_content = display.as_slice() == next.as_slice();
    let change = if !layout_same {
        ListChange::Relayout
    } else if same_content {
        ListChange::Unchanged
    } else {
        ListChange::ContentOnly
    };
    let display = if same_content {
        display.clone()
    } else {
        Rc::new(next)
    };
    (display, change)
}

/// 把若干条目的已读状态原地写回列表：`layout_items` 已改为紧凑快照后不再共享
/// 整份 items，唯一持有时 `Rc::make_mut` 零深拷贝。
pub(crate) fn mark_items_read(items: &mut Rc<Vec<ItemSummary>>, ids: &[ItemId], read: bool) {
    if ids.is_empty() {
        return;
    }
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let list = Rc::make_mut(items);
    for item in list.iter_mut() {
        if wanted.contains(item.id.as_str()) {
            item.read = read;
        }
    }
}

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
    /// 上一次 `rebuild_rows` 时使用的紧凑布局快照（布局 diff 基线，不持有 items Rc）。
    pub(crate) layout_items: Rc<Vec<LayoutItem>>,
    /// 按空间缓存的上一份内部列表：切空间同步换数据，绝不把上一空间条目画进新空间。
    pub(crate) space_lists: HashMap<AppSpace, SpaceListSnapshot>,
    /// 最近一次发出的查询键（与 query_gen 同步推进）。
    pub(crate) query_key: String,
    /// 最近一次成功落地展示的查询键（空间快照以此为准）。
    pub(crate) applied_query_key: String,
    /// 最近一次已落地（成功或失败）的查询代际。
    pub(crate) applied_query_gen: u64,
    /// 待恢复滚动位置应等待落地的查询代际；`None` 表示不等待。
    pub(crate) scroll_restore_query_gen: Option<u64>,
    /// 列表外入口跳转挂起的一次性 reveal；列表内选择、手动滚动、换库/离开剪藏都会作废。
    pub(crate) pending_reveal: Option<PendingReveal>,
}

impl CollectionState {
    /// Reset the library-specific collection and current selection.
    /// 换库重置时一并隔离滚动句柄，确保旧库残留 deferred scroll 不污染新库。
    pub(crate) fn replace_scroll_handle_for_space(&mut self, _space: AppSpace) {
        self.list_handle = VirtualListScrollHandle::new();
    }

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
        self.list_handle = VirtualListScrollHandle::new();
        self.layout_items = Rc::new(Vec::new());
        self.space_lists.clear();
        self.query_key.clear();
        self.applied_query_key.clear();
        self.applied_query_gen = 0;
        self.scroll_restore_query_gen = None;
        self.pending_reveal = None;
    }

    /// 记录一次列表外跳转的 reveal 请求；同一目标重复请求按最新库代次覆盖。
    pub(crate) fn request_reveal(&mut self, id: ItemId, library_generation: u64) {
        self.pending_reveal = Some(PendingReveal {
            id,
            library_generation,
        });
    }

    /// 放弃尚未落地的一次性 reveal（列表内选择、用户手动滚动、空白点击等）。
    pub(crate) fn cancel_reveal(&mut self) {
        self.pending_reveal = None;
    }

    /// 只裁决并消费 reveal：不在旧列表/旧库上提前滚动，不在目标已消失后继续等待。
    pub(crate) fn resolve_reveal(
        &mut self,
        library_generation: u64,
        space: AppSpace,
        list_settled: bool,
        list_layout_ready: bool,
    ) -> RevealOutcome {
        let Some(req) = self.pending_reveal.as_ref() else {
            return RevealOutcome::Idle;
        };
        if req.library_generation != library_generation || space != AppSpace::Clips {
            self.pending_reveal = None;
            return RevealOutcome::Drop;
        }
        if !list_settled || !list_layout_ready {
            return RevealOutcome::Wait;
        }
        let Some(ix) = self.items.iter().position(|item| item.id == req.id) else {
            self.pending_reveal = None;
            return RevealOutcome::Drop;
        };
        self.pending_reveal = None;
        RevealOutcome::Reveal(ix)
    }

    /// 记下当前空间已展示的内部列表（切空间前调用；无已应用查询时不覆盖缓存）。
    pub(crate) fn remember_space_list(&mut self, space: AppSpace) {
        if self.applied_query_key.is_empty() && self.base_items.is_empty() {
            return;
        }
        self.space_lists.insert(
            space,
            SpaceListSnapshot {
                query_key: self.applied_query_key.clone(),
                base_items: self.base_items.clone(),
                base_total: self.base_total,
            },
        );
    }

    /// 按新空间当前查询键恢复同步列表；键不匹配时返回 false 并由调用方清空列表。
    pub(crate) fn restore_space_list(&mut self, space: AppSpace, query_key: &str) -> bool {
        let hit = self
            .space_lists
            .get(&space)
            .filter(|snapshot| !snapshot.query_key.is_empty() && snapshot.query_key == query_key)
            .cloned();
        match hit {
            Some(snapshot) => {
                self.base_items = snapshot.base_items;
                self.base_total = snapshot.base_total;
                self.applied_query_key = query_key.to_string();
                true
            }
            None => {
                self.base_items = Rc::new(Vec::new());
                self.base_total = 0;
                self.applied_query_key.clear();
                false
            }
        }
    }

    /// 记录一次查询已发出：若当前待恢复的滚动位置在等查询，则改为等待最新代际。
    pub(crate) fn note_query_requested(&mut self, generation: u64) {
        if self.scroll_restore_query_gen.is_some() {
            self.scroll_restore_query_gen = Some(generation);
        }
    }

    /// 明确要求滚动恢复等待某代际查询落地（切空间 / 切导航后调用）。
    pub(crate) fn arm_scroll_restore_query(&mut self, generation: u64) {
        self.scroll_restore_query_gen = Some(generation);
    }

    /// 查询已落地（成功或失败）：允许消费对应代际的滚动恢复。
    pub(crate) fn note_query_applied(&mut self, generation: u64) {
        self.applied_query_gen = generation;
    }

    /// 当前是否可消费待恢复滚动位置：等待的查询代际已落地或无等待。
    pub(crate) fn scroll_restore_ready(&self) -> bool {
        self.scroll_restore_query_gen
            .is_none_or(|generation| self.applied_query_gen == generation)
    }

    /// 取走待恢复滚动偏移（`Some(pending)` 表示已就绪并同步收敛状态机；
    /// `None` 表示仍需继续等待查询落地）。返回 `Some(None)` 代表直接回顶。
    pub(crate) fn take_scroll_restore_if_ready(&mut self) -> Option<Option<f32>> {
        if !self.scroll_restore_ready() {
            return None;
        }
        let pending = self.pending_scroll_restore.take();
        self.reset_scroll_pending = false;
        self.scroll_restore_query_gen = None;
        Some(pending)
    }

    /// 滚动偏移是否已经就位并消费完恢复状态（Query 回包据此避免二次重建）。
    pub(crate) fn scroll_restore_settled(&self) -> bool {
        !self.reset_scroll_pending && self.scroll_restore_query_gen.is_none()
    }

    /// 布局重建后消费滚动恢复：返回本帧应写入 `list_handle` 的偏移；
    /// 空间快照命中时首帧直接落到保存偏移，绝不先写 0 偏移闪画顶部行。
    pub(crate) fn take_layout_rebuild_scroll_offset(&mut self) -> Option<Point<Pixels>> {
        if !self.reset_scroll_pending {
            return None;
        }
        match self.take_scroll_restore_if_ready() {
            Some(pending) => Some(crate::masonry::reset_offset(pending)),
            None => Some(crate::masonry::reset_offset(None)),
        }
    }

    /// 布局重建后消费并直接应用到列表滚动句柄：空间快照命中时首帧一次落到保存偏移，
    /// 不经过 0 偏移的中间帧。
    pub(crate) fn apply_layout_rebuild_scroll_offset(&mut self) {
        if let Some(offset) = self.take_layout_rebuild_scroll_offset() {
            self.list_handle.set_offset(offset);
        }
    }

    /// 查询回包是否需要重置 layout_sig 重建行：列表结构变化，或滚动恢复仍未消费。
    pub(crate) fn query_needs_layout_reset(&self, generation: u64, change: ListChange) -> bool {
        change == ListChange::Relayout
            || (self.scroll_restore_due(generation) && !self.scroll_restore_settled())
    }

    /// 待恢复滚动位置是否应在本次查询落地后立即消费。
    pub(crate) fn scroll_restore_due(&self, generation: u64) -> bool {
        self.reset_scroll_pending
            && self
                .scroll_restore_query_gen
                .is_none_or(|armed| armed == generation)
    }

    #[cfg(test)]
    pub(crate) fn empty_for_test() -> Self {
        Self {
            items: Rc::new(Vec::new()),
            base_items: Rc::new(Vec::new()),
            base_total: 0,
            rows: Rc::new(Vec::new()),
            total: 0,
            counts: Counts::default(),
            tags: Vec::new(),
            base_tags: Vec::new(),
            external_tag_counts: HashMap::new(),
            tag_counts_generation: 0,
            folders: Vec::new(),
            selection: Vec::new(),
            anchor_ix: None,
            sel_item: None,
            sel_items: Vec::new(),
            hovered_gallery_item: None,
            space_hold_opened_at: None,
            list_handle: VirtualListScrollHandle::new(),
            marquee: None,
            marquee_anchor: None,
            layout_sig: (255, 0, 0, 0, false),
            mason: Rc::new(Vec::new()),
            mason_bands: Rc::new(Vec::new()),
            mason_h: 0.0,
            cols: 4,
            tile_w: 210.0,
            avail_w: 900.0,
            content_w: 932.0,
            reset_scroll_pending: false,
            scroll_memory: HashMap::new(),
            pending_scroll_restore: None,
            layout_items: Rc::new(Vec::new()),
            space_lists: HashMap::new(),
            query_key: String::new(),
            applied_query_key: String::new(),
            applied_query_gen: 0,
            scroll_restore_query_gen: None,
            pending_reveal: None,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/clip_reveal_tests.rs"]
mod clip_reveal_tests;
