//! 独立阅读窗的纯逻辑：拖出开窗判定、去重键、默认/记忆尺寸、安全态与跨窗同步模型。
//!
//! 不依赖窗口句柄或渲染上下文，主窗口与独立窗共用同一套判定，便于单元测试锁定边界。

use crate::api::{Highlight, HighlightOp, Item, ItemId, ItemKind, ItemStatus};

/// 独立阅读窗默认尺寸（约 760×820；窄于 780 时阅读器自动进入紧凑排版并退让边注为抽屉）。
pub(crate) const READER_POPOUT_DEFAULT_W: f32 = 760.0;
pub(crate) const READER_POPOUT_DEFAULT_H: f32 = 820.0;
/// 独立阅读窗可缩放硬下限（缩成一条缝没有阅读意义）。
pub(crate) const READER_POPOUT_MIN_W: f32 = 420.0;
pub(crate) const READER_POPOUT_MIN_H: f32 = 480.0;
/// 窗口落点距屏幕可用区边缘的统一留白。
pub(crate) const READER_POPOUT_EDGE_MARGIN: f32 = 12.0;
/// 窄于此宽度时阅读器自动切换紧凑档（退让随文边注为抽屉）。
pub(crate) const READER_POPOUT_NARROW_W: f32 = 780.0;

/// 独立阅读窗去重键：与图片对照窗的 `item:` / `file:` / `apple:` 命名空间隔离。
pub(crate) fn reader_popout_key(clip_id: &str) -> String {
    format!("clip:{clip_id}")
}

/// 拖出主窗口松手时的目标动作（窗内松手永远返回 `None`，交回侧栏归类）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DragOutTarget {
    /// 单张图片：打开独立单图对照窗（既有能力）。
    CompareImage,
    /// 单篇剪藏（文章 / 视频）：打开独立阅读窗。
    ReaderPopout,
}

/// 窗内归类 vs 窗外开窗的唯一判定：
///
/// - 未越出主窗口视口（含拖进侧栏文件夹/标签）→ `None`，只走窗内归类；
/// - 越界但命中内部投递目标 → `None`，绝不与归类重复触发；
/// - 多选（`count != 1`）→ `None`，批量拖出不炸出多个窗口；
/// - 单张图片 → 对照窗；单篇剪藏（文章 / 视频）→ 独立阅读窗。
pub(crate) fn drag_out_target(
    kind: Option<ItemKind>,
    count: usize,
    release_outside: bool,
    hit_internal_drop: bool,
) -> Option<DragOutTarget> {
    if !release_outside || hit_internal_drop || count != 1 {
        return None;
    }
    match kind? {
        ItemKind::Image => Some(DragOutTarget::CompareImage),
        ItemKind::Article | ItemKind::Video => Some(DragOutTarget::ReaderPopout),
    }
}

/// 拖拽资格快照：只看拖拽对象（kind + 数量），不含指针位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DragEligibility {
    pub eligible: bool,
    pub clip_popout: bool,
    pub compare_image: bool,
}

/// 拖拽资格：只看拖拽对象（kind + 数量），与指针是否越界无关。
///
/// 快速越界松手可能没有最后一帧 drag_move：资格必须始终为真，松手帧再用
/// `release_outside` 决定开窗，绝不因 `outside` 参与资格判定而漏开。
pub(crate) fn drag_eligibility(kind: Option<ItemKind>, count: usize) -> DragEligibility {
    let target = drag_out_target(kind, count, true, false);
    DragEligibility {
        eligible: target.is_some(),
        clip_popout: target == Some(DragOutTarget::ReaderPopout),
        compare_image: target == Some(DragOutTarget::CompareImage),
    }
}

/// 松手动作：以松手帧坐标（`release_outside`）与内部投递命中判定，绝不复用可能过期的
/// drag_move 越界位。
pub(crate) fn drag_release_action(
    eligibility: DragEligibility,
    release_outside: bool,
    hit_internal_drop: bool,
) -> Option<DragOutTarget> {
    if !release_outside || hit_internal_drop || !eligibility.eligible {
        return None;
    }
    if eligibility.clip_popout {
        Some(DragOutTarget::ReaderPopout)
    } else if eligibility.compare_image {
        Some(DragOutTarget::CompareImage)
    } else {
        None
    }
}

/// 拖拽松手时是否开独立阅读窗（必红考卷：窗内归类/多选/窗外开窗互斥）。
pub(crate) fn drag_release_opens_reader_popout(
    release_outside: bool,
    hit_internal_drop: bool,
    single_clip: bool,
) -> bool {
    drag_out_target(
        single_clip.then_some(ItemKind::Article),
        usize::from(single_clip),
        release_outside,
        hit_internal_drop,
    ) == Some(DragOutTarget::ReaderPopout)
}

/// 独立阅读窗尺寸：优先记忆尺寸，钳入硬下限，并在窄屏/小屏上自动退让到可用区以内。
///
/// 返回逻辑像素 `(宽, 高)`；`screen` 为该屏可用区尺寸（扣任务栏/菜单栏），无屏幕信息时不退让。
pub(crate) fn reader_popout_size(
    remembered: Option<(u32, u32)>,
    screen: Option<(f32, f32)>,
) -> (f32, f32) {
    let (mut w, mut h) = remembered
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| (w as f32, h as f32))
        .unwrap_or((READER_POPOUT_DEFAULT_W, READER_POPOUT_DEFAULT_H));
    w = w.max(READER_POPOUT_MIN_W);
    h = h.max(READER_POPOUT_MIN_H);
    if let Some((sw, sh)) = screen {
        let max_w = (sw - READER_POPOUT_EDGE_MARGIN * 2.0).max(320.0);
        let max_h = (sh - READER_POPOUT_EDGE_MARGIN * 2.0).max(320.0);
        w = w.min(max_w);
        h = h.min(max_h);
    }
    (w.round(), h.round())
}

/// 独立阅读窗的安全态：正常阅读 / 被移入回收站 / 被彻底删除。
///
/// 进入非 `Alive` 态后独立窗只展示柔和提示与「恢复 / 关闭窗口」，不再接受批注写入，
/// 绝不崩溃或向已删除条目录盘。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PopoutSafeState {
    #[default]
    Alive,
    Trashed,
    Purged,
}

/// 跨窗广播携带的条目快照（只需驱动阅读器与列表的关键字段，避免整对象搬运）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReaderItemDelta {
    pub id: ItemId,
    pub title: String,
    pub highlights: Vec<Highlight>,
    pub status: ItemStatus,
}

impl ReaderItemDelta {
    pub(crate) fn from_item(item: &Item) -> Self {
        Self {
            id: item.id.clone(),
            title: item.title.clone(),
            highlights: item.highlights.clone(),
            status: item.status,
        }
    }
}

/// 单条阅读会话的同步文档视图（主窗口阅读区与每个独立窗各持一份）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReaderSessionDoc {
    pub id: ItemId,
    pub title: String,
    pub highlights: Vec<Highlight>,
    pub safe: PopoutSafeState,
}

impl ReaderSessionDoc {
    pub(crate) fn from_item(item: &Item) -> Self {
        Self {
            id: item.id.clone(),
            title: item.title.clone(),
            highlights: item.highlights.clone(),
            safe: PopoutSafeState::Alive,
        }
    }

    pub(crate) fn delta(&self) -> ReaderItemDelta {
        ReaderItemDelta {
            id: self.id.clone(),
            title: self.title.clone(),
            highlights: self.highlights.clone(),
            status: ItemStatus::Filed,
        }
    }
}

/// 主窗与全部独立阅读窗之间广播的变更事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReaderSyncEvent {
    /// 高亮/批注、标题、状态等条目字段以落库后的权威快照更新。
    ItemUpdated(ReaderItemDelta),
    /// 主窗把正在阅读的剪藏移入回收站。
    Trashed(ItemId),
    /// 主窗彻底删除了正在阅读的剪藏。
    Purged(ItemId),
    /// 从回收站恢复，需要重新加载正文。
    Restored(ItemId),
    /// 同伴窗口更新了该剪藏的译文缓存：本窗需从缓存重载翻译显示。
    TranslationUpdated(ItemId),
    /// 强制重抓覆盖落盘：头像同路径内容已变，需定向失效并重载本窗正文。
    Recaptured(ItemId),
}

/// 事件套用到某条会话后的效果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SyncEffect {
    #[default]
    None,
    /// 条目字段（批注/标题）有变化，需要重绘并同步高亮层。
    Updated,
    /// 安全态变化，需要切到/退出安全提示页。
    SafeChanged,
    /// 从安全态恢复，需要重新拉取正文。
    Reload,
    /// 同伴窗口翻译已更新：从同一后端缓存重载译文显示（抑制回环广播）。
    TranslationReload,
    /// 强制重抓覆盖：立即失效本窗口头像缓存并重拉条目正文/引用头像标记。
    Recaptured,
}

/// 把广播事件套用到一条阅读会话（纯状态迁移，绝不写库、绝不 panic）。
pub(crate) fn apply_sync_event(
    doc: &mut ReaderSessionDoc,
    event: &ReaderSyncEvent,
) -> SyncEffect {
    match event {
        ReaderSyncEvent::ItemUpdated(delta) => {
            if delta.id != doc.id || doc.safe != PopoutSafeState::Alive {
                return SyncEffect::None;
            }
            let changed =
                doc.title != delta.title || doc.highlights != delta.highlights;
            doc.title = delta.title.clone();
            doc.highlights = delta.highlights.clone();
            if changed {
                SyncEffect::Updated
            } else {
                SyncEffect::None
            }
        }
        ReaderSyncEvent::Trashed(id) => {
            if id != &doc.id || doc.safe != PopoutSafeState::Alive {
                return SyncEffect::None;
            }
            doc.safe = PopoutSafeState::Trashed;
            // 安全态下立刻清掉本地高亮交互显示，避免继续画批注层。
            SyncEffect::SafeChanged
        }
        ReaderSyncEvent::Purged(id) => {
            if id != &doc.id || doc.safe == PopoutSafeState::Purged {
                return SyncEffect::None;
            }
            doc.safe = PopoutSafeState::Purged;
            SyncEffect::SafeChanged
        }
        ReaderSyncEvent::Restored(id) => {
            if id != &doc.id || doc.safe == PopoutSafeState::Alive {
                return SyncEffect::None;
            }
            doc.safe = PopoutSafeState::Alive;
            SyncEffect::Reload
        }
        ReaderSyncEvent::TranslationUpdated(id) => {
            if id != &doc.id || doc.safe != PopoutSafeState::Alive {
                return SyncEffect::None;
            }
            SyncEffect::TranslationReload
        }
        ReaderSyncEvent::Recaptured(id) => {
            if id != &doc.id || doc.safe != PopoutSafeState::Alive {
                return SyncEffect::None;
            }
            SyncEffect::Recaptured
        }
    }
}

/// 阅读会话同步迁移结果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReaderSyncApply {
    pub effect: SyncEffect,
    pub safe: PopoutSafeState,
    /// 正文尚未载入：条目字段更新需暂存，待载入后补放。
    pub pending: bool,
}

/// 跨窗事件套用到某窗口阅读会话的唯一迁移入口（不依赖正文是否已载入）。
///
/// - 回收站 / 彻底删除 / 恢复 / 翻译更新：即使 `current == None`（正文加载中）也立即生效；
/// - 条目字段更新：正文未载入时返回 `pending = true`，由调用方暂存待载入后补放；
/// - 其它剪藏的事件一律无效果。
pub(crate) fn apply_reader_sync_for_state(
    clip_id: &str,
    current: Option<&ReaderSessionDoc>,
    safe: PopoutSafeState,
    event: &ReaderSyncEvent,
) -> (ReaderSyncApply, Option<ReaderSessionDoc>) {
    let mut doc = current.cloned().unwrap_or_else(|| ReaderSessionDoc {
        id: clip_id.to_string(),
        title: String::new(),
        highlights: Vec::new(),
        safe,
    });
    // 显式安全态（独立窗 `PopoutWindowState::safe_state`）才是真实来源；`current` 由
    // `ReaderSessionDoc::from_item` 重建，其 safe 恒为 Alive，绝不能覆盖调用方的非 Alive 态，
    // 否则 Trashed 下会错误放行 ItemUpdated，且 Restored 因 safe == Alive 被吞掉无法回到正文。
    let current_safe = current.map(|doc| doc.safe).unwrap_or(PopoutSafeState::Alive);
    doc.safe = if safe != PopoutSafeState::Alive {
        safe
    } else {
        current_safe
    };
    match event {
        ReaderSyncEvent::ItemUpdated(delta) => {
            if delta.id != clip_id {
                return (
                    ReaderSyncApply { effect: SyncEffect::None, safe: doc.safe, pending: false },
                    None,
                );
            }
            if current.is_none() {
                return (
                    ReaderSyncApply { effect: SyncEffect::None, safe: doc.safe, pending: true },
                    None,
                );
            }
            let effect = apply_sync_event(&mut doc, event);
            (
                ReaderSyncApply { effect, safe: doc.safe, pending: false },
                Some(doc),
            )
        }
        ReaderSyncEvent::Trashed(id)
        | ReaderSyncEvent::Purged(id)
        | ReaderSyncEvent::Restored(id)
        | ReaderSyncEvent::Recaptured(id) => {
            if id != clip_id {
                return (
                    ReaderSyncApply { effect: SyncEffect::None, safe: doc.safe, pending: false },
                    current.cloned(),
                );
            }
            let effect = apply_sync_event(&mut doc, event);
            let safe = doc.safe;
            (
                ReaderSyncApply { effect, safe, pending: false },
                current.map(|_| doc),
            )
        }
        ReaderSyncEvent::TranslationUpdated(id) => {
            if id != clip_id {
                return (
                    ReaderSyncApply { effect: SyncEffect::None, safe: doc.safe, pending: false },
                    None,
                );
            }
            let effect = apply_sync_event(&mut doc, event);
            (
                ReaderSyncApply { effect, safe: doc.safe, pending: false },
                current.map(|_| doc),
            )
        }
    }
}

/// 供核心层同款语义的增量合入（测试与无后端场景复用的纯函数）。
pub(crate) fn apply_highlight_ops(highlights: &mut Vec<Highlight>, ops: &[HighlightOp]) {
    for op in ops {
        match op {
            HighlightOp::Add(hl) | HighlightOp::Update(hl) => {
                if let Some(slot) = highlights.iter_mut().find(|h| h.id == hl.id) {
                    *slot = hl.clone();
                } else {
                    highlights.push(hl.clone());
                }
                highlights.sort_by_key(|h| h.start);
            }
            HighlightOp::Delete(id) => highlights.retain(|h| h.id.as_str() != id.as_str()),
        }
    }
}

/// 多窗口阅读会话同步模型：主窗与所有存活独立窗各自一条会话，同一 clip 共享广播。
///
/// 真实 AppView 按同一语义（`apply_sync_event` + 后端写入后广播权威快照）落地；
/// 本模型用于在无窗口环境下锁死并发批注零覆盖、外部删除安全态与关闭清理行为。
#[derive(Default)]
pub(crate) struct ReaderSyncHub {
    sessions: Vec<(u64, ReaderSessionDoc)>,
    next_window: u64,
}

impl ReaderSyncHub {
    /// 登记一条阅读会话（window 0 可表示主窗），返回会话 ID。
    pub(crate) fn open(&mut self, window: Option<u64>, doc: ReaderSessionDoc) -> u64 {
        let id = window.unwrap_or_else(|| {
            self.next_window = self.next_window.wrapping_add(1);
            self.next_window
        });
        self.sessions.retain(|(w, _)| *w != id);
        self.sessions.push((id, doc));
        id
    }

    /// 关闭独立窗：清理登记项（主窗的同一篇会话不受影响）。
    pub(crate) fn close(&mut self, window: u64) {
        self.sessions.retain(|(w, _)| *w != window);
    }

    pub(crate) fn session(&self, window: u64) -> Option<&ReaderSessionDoc> {
        self.sessions
            .iter()
            .find(|(w, _)| *w == window)
            .map(|(_, doc)| doc)
    }

    pub(crate) fn highlights(&self, window: u64) -> Option<&[Highlight]> {
        self.session(window).map(|doc| doc.highlights.as_slice())
    }

    pub(crate) fn safe_state(&self, window: u64) -> Option<PopoutSafeState> {
        self.session(window).map(|doc| doc.safe)
    }

    /// 某窗口在本地写入批注（先乐观更新自己的内存，模拟 UI 即时反馈）。
    pub(crate) fn local_apply_ops(&mut self, window: u64, ops: &[HighlightOp]) {
        if let Some((_, doc)) = self.sessions.iter_mut().find(|(w, _)| *w == window) {
            apply_highlight_ops(&mut doc.highlights, ops);
        }
    }

    /// 把权威落库结果广播给除 `origin` 外的全部会话；返回受影响窗口。
    pub(crate) fn broadcast(
        &mut self,
        origin: u64,
        event: &ReaderSyncEvent,
    ) -> Vec<(u64, SyncEffect)> {
        let mut out = Vec::new();
        for (w, doc) in &mut self.sessions {
            if *w == origin {
                // 发起窗口已持有权威快照，不再回放自身事件（尤其不能把自己置为安全态）。
                continue;
            }
            let effect = apply_sync_event(doc, event);
            if effect != SyncEffect::None {
                out.push((*w, effect));
            }
        }
        out
    }

    /// 主窗关闭某篇剪藏时收集仍在阅读它的其他窗口（用于逐个广播与调试断言）。
    pub(crate) fn windows_reading(&self, clip_id: &str) -> Vec<u64> {
        self.sessions
            .iter()
            .filter(|(_, doc)| doc.id == clip_id)
            .map(|(w, _)| *w)
            .collect()
    }
}

/// 独立阅读窗窄于该宽度时，次要阅读工具收进共享「更多」菜单。
pub(crate) const READER_POPOUT_COMPACT_W: f32 = 560.0;

/// 独立阅读窗工具栏是否进入紧凑档（窄窗只留置顶 / 归档 / 更多 / 信息栏）。
pub(crate) fn popout_toolbar_compact(pane_w: f32) -> bool {
    pane_w < READER_POPOUT_COMPACT_W
}

/// 由共享阅读器工具清单派生独立窗单排工具栏：
/// - 左侧不放重复标题；窗口专属置顶（`popout:pin`）排在归档前；
/// - 紧凑档把查找 / 排版 / 翻译 / 标注收进共享「更多」菜单（菜单内保留同一入口）；
/// - macOS 走系统红绿灯关闭，不渲染冗余关闭 X；其它平台保留关闭 X。
pub(crate) fn popout_toolbar_tools(
    visible: Vec<&'static str>,
    compact: bool,
    mac: bool,
) -> Vec<&'static str> {
    let mut tools: Vec<&'static str> = visible
        .into_iter()
        .filter(|key| {
            !(compact
                && matches!(
                    *key,
                    "rp:find" | "rp:typo" | "rp:translate" | "rp:annotations"
                ))
        })
        .collect();
    let insert_at = tools
        .iter()
        .position(|key| *key == "rp:archive")
        .unwrap_or(tools.len());
    tools.insert(insert_at, "popout:pin");
    if !mac {
        tools.push("popout:close");
    }
    tools
}
