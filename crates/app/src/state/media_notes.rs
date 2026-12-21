//! 媒体标注（图片坐标标注 / 视频时间线笔记）的界面状态与纯几何/时间辅助。
//!
//! 持久化真相源是 `item.json` 的 `image_notes` / `video_notes`；这里只保存
//! 瞬态面板、草稿隔离、视频时钟与保存失败恢复所需的挂起快照。

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use fullfold_core::{ImageNote, VideoNote};
use gpui_kit::component::input::TextareaState;
use gpui_kit::{Entity, Subscription};

use crate::api::{Item, ItemId};
use crate::ui::image_viewer::ViewerRect;
use crate::{PreviewMode, PreviewSource};

pub(crate) use super::media_notes_queue::{
    PendingMediaOp, PendingPenCapture, RestoreFeedback, ToastUndoBinding,
};

/// 页内标注浮层操作与串行队列请求号的绑定：回包时按目标与操作号回传结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoOverlayOpBinding {
    pub target: MediaNoteTarget,
    pub op_id: String,
}

/// 暂停捕获专用 ACK 的等待上限；超时后清除挂起并提示可恢复重试。
pub(crate) const MEDIA_NOTE_CAPTURE_TIMEOUT: Duration = Duration::from_millis(1600);
/// 退出/切库前等待页内浮层冲刷 ACK 的上限；超时取消屏障并保留内容可重试。
pub(crate) const VIDEO_OVERLAY_FLUSH_TIMEOUT: Duration = Duration::from_millis(1500);

/// 视频进度轨左右内缩与滑块半径一致，填充/标记/点击/浮卡锚点全部共用。
pub(crate) const VIDEO_RAIL_INSET_X: f32 = 4.5;
/// 图片标注编号圆半径（21px 直径）。
pub(crate) const MEDIA_NOTE_PIN_RADIUS: f32 = 10.5;
/// 新标注草稿蓝点半径（13px 直径）。
pub(crate) const MEDIA_NOTE_DRAFT_PIN_RADIUS: f32 = 6.5;

/// 媒体标注的稳定定位键：图片按条目，视频按条目 + 视频槽位。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MediaNoteTarget {
    Image { item_id: ItemId },
    Video { item_id: ItemId, video_id: String },
}

impl MediaNoteTarget {
    pub(crate) fn image(item_id: impl Into<ItemId>) -> Self {
        Self::Image {
            item_id: item_id.into(),
        }
    }

    pub(crate) fn video(item_id: impl Into<ItemId>, video_id: impl Into<String>) -> Self {
        let video_id = video_id.into();
        let video_id = {
            let trimmed = video_id.trim();
            if trimmed.is_empty() {
                fullfold_core::media_notes::VIDEO_NOTE_DEFAULT_VIDEO_ID.to_string()
            } else {
                trimmed.to_string()
            }
        };
        Self::Video {
            item_id: item_id.into(),
            video_id,
        }
    }

    pub(crate) fn item_id(&self) -> &str {
        match self {
            Self::Image { item_id } | Self::Video { item_id, .. } => item_id,
        }
    }

    pub(crate) fn video_id(&self) -> Option<&str> {
        match self {
            Self::Image { .. } => None,
            Self::Video { video_id, .. } => Some(video_id),
        }
    }

    pub(crate) fn is_video(&self) -> bool {
        matches!(self, Self::Video { .. })
    }
}

/// 单条未保存草稿；`edit_id` 为空表示新建，非空表示编辑已有记录。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NoteDraft {
    pub edit_id: Option<String>,
    pub x: f32,
    pub y: f32,
    pub at_ms: u64,
    pub text: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl NoteDraft {
    pub(crate) fn new_image(x: f32, y: f32, now: i64) -> Self {
        Self {
            edit_id: None,
            x: fullfold_core::media_notes::clamp_note_coord(x),
            y: fullfold_core::media_notes::clamp_note_coord(y),
            at_ms: 0,
            text: String::new(),
            created_at: now,
            updated_at: 0,
        }
    }

    pub(crate) fn new_video(at_ms: u64, now: i64) -> Self {
        Self {
            edit_id: None,
            x: 0.0,
            y: 0.0,
            at_ms,
            text: String::new(),
            created_at: now,
            updated_at: 0,
        }
    }

    pub(crate) fn from_image_note(note: &ImageNote) -> Self {
        Self {
            edit_id: Some(note.id.clone()),
            x: note.x,
            y: note.y,
            at_ms: 0,
            text: note.text.clone(),
            created_at: note.created_at,
            updated_at: note.updated_at,
        }
    }

    pub(crate) fn from_video_note(note: &VideoNote) -> Self {
        Self {
            edit_id: Some(note.id.clone()),
            x: 0.0,
            y: 0.0,
            at_ms: note.at_ms,
            text: note.text.clone(),
            created_at: note.created_at,
            updated_at: note.updated_at,
        }
    }

    pub(crate) fn is_new(&self) -> bool {
        self.edit_id.is_none()
    }
}

/// 正在编辑的输入框实体；订阅句柄存活期间持续把文本变化同步进草稿。
pub(crate) struct NoteEditor {
    pub target: MediaNoteTarget,
    pub input: Entity<TextareaState>,
    pub _observe: Option<Subscription>,
}

/// 条目上两类媒体标注的完整快照。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NotesSnapshot {
    pub image_notes: Vec<ImageNote>,
    pub video_notes: Vec<VideoNote>,
}

/// 单条视频的宿主时钟（来自播放页进度 / 状态 IPC）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct VideoClock {
    pub current_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
}

/// 进度轨拖动中的瞬时预览位置（松手才真正 seek，避免拖动期间刷屏 IPC）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoRailDrag {
    pub target: MediaNoteTarget,
    pub at_ms: u64,
}

pub(crate) struct MediaNotesState {
    /// 当前打开的标注面板目标（只对当前上下文同目标生效）。
    pub panel_target: Option<MediaNoteTarget>,
    pub editor: Option<NoteEditor>,
    /// 草稿按完整目标键隔离：图片按条目、视频按条目 + 视频槽位。
    pub drafts: HashMap<MediaNoteTarget, NoteDraft>,
    /// 最近选中的标注记录（用于面板蓝描边与图上蓝点）。
    pub selected: Option<(MediaNoteTarget, String)>,
    /// 串行操作队列：队首为当前唯一在途请求，其余按发起顺序等待。
    pub pending_ops: VecDeque<PendingMediaOp>,
    /// 失败草稿与同目标活动草稿冲突时的暂存列表（不丢字）。
    pub deferred_drafts: Vec<(MediaNoteTarget, NoteDraft)>,
    /// 后台回传的删除前权威快照（按请求号，与回包同通道严格先到）。
    pub delete_captures: HashMap<u64, super::media_notes_queue::CapturedDelete>,
    /// 撤销恢复请求的完成反馈去向（Toast 实例或键盘入口），随请求匹配消费。
    pub restore_feedback: HashMap<u64, RestoreFeedback>,
    /// 当前撤销 Toast 绑定的具体媒体标注撤销动作，避免误处理后来通知。
    pub toast_undo: Option<ToastUndoBinding>,
    /// 切库请求已发出（等待 Opened）：期间拒绝任何媒体标注修改与新切库请求。
    pub library_switch_in_flight: bool,
    /// 等待未发送队列清空后要切换到的资料库路径。
    pub deferred_library_switch: Option<PathBuf>,
    /// 已真正发给后台的队首请求号（等待退出/重复派发时避免重复投递）。
    pub inflight_request_id: Option<u64>,
    pub next_request_id: u64,
    /// 资料库代次：换库递增，旧请求/旧回包/旧捕获一律作废。
    pub library_generation: u64,
    /// 视频时钟按 `(条目, 视频槽位)` 隔离，切换不串。
    pub video_clocks: HashMap<MediaNoteTarget, VideoClock>,
    /// 暂停捕获请求：绑定目标、库代次与请求号，等待专用 ACK。
    pub pending_pen_capture: Option<PendingPenCapture>,
    /// 当前上下文（由渲染/按键入口同步）；用于及时收起面板/编辑器并保留草稿。
    pub context_target: Option<MediaNoteTarget>,
    pub context_initialized: bool,
    /// 视频控制条与进度轨实测矩形（编辑浮卡锚定用）。
    pub bar_bounds: Rc<Cell<Option<ViewerRect>>>,
    pub rail_bounds: Rc<Cell<Option<ViewerRect>>>,
    /// 标注面板 / 编辑浮卡实测矩形（原生 WebView 裁剪避让用）。
    pub panel_bounds: Rc<Cell<Option<ViewerRect>>>,
    pub editor_bounds: Rc<Cell<Option<ViewerRect>>>,
    /// 当前进度轨拖动预览（目标隔离；切换目标/松手后清空）。
    pub rail_drag: Option<VideoRailDrag>,
    /// 页内标注浮层发起的在途操作（按请求号绑定目标与页面操作号）。
    pub video_overlay_ops: HashMap<u64, VideoOverlayOpBinding>,
    /// 页内标注浮层输入框是否处于编辑态（宿主侧按键守卫）。
    pub video_overlay_editing: bool,
    /// 页内输入是否已与宿主草稿对齐；任一编辑/暂存后置 false，冲刷 ACK 后才恢复 true。
    pub video_overlay_draft_synced: bool,
    /// 已发出、等待 `video-note-flush` ACK 的冲刷请求号（0 表示无）。
    pub video_overlay_flush_inflight: Option<u64>,
    /// 直接收起灯箱/卸载视频后暂存的旧目标：接受该页迟到的一条草稿消息，避免丢字。
    pub video_overlay_teardown_target: Option<MediaNoteTarget>,
}

/// 页内暂存写入宿主草稿表后的结果（用于冲突提示与恢复同步）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlayStashOutcome {
    Stored,
    Cleared,
    PreservedExisting,
    ConflictDeferred,
    RestoredDeferred,
}

/// 页内保存入队前检查：同目标已有不同 `edit_id` 的非空草稿时阻止静默覆盖/丢弃。
pub(crate) fn overlay_draft_blocks_save(existing: Option<&NoteDraft>, incoming: &NoteDraft) -> bool {
    existing.is_some_and(|old| {
        old.edit_id != incoming.edit_id
            && !fullfold_core::media_notes::clean_note_text(&old.text).is_empty()
    })
}

/// 将页内暂存写入目标草稿：同 `edit_id` 覆盖；不同 `edit_id` 的非空旧草稿绝不静默丢弃，
/// 先移入 `deferred_drafts` 再保留新草稿；取消当前草稿时优先恢复待恢复草稿。
pub(crate) fn apply_overlay_stash_draft(
    state: &mut MediaNotesState,
    target: MediaNoteTarget,
    draft: NoteDraft,
) -> OverlayStashOutcome {
    let non_empty = |value: &NoteDraft| {
        !fullfold_core::media_notes::clean_note_text(&value.text).is_empty()
    };
    let existing = state.drafts.get(&target).cloned();
    if !non_empty(&draft) {
        let Some(old) = existing else {
            return OverlayStashOutcome::Cleared;
        };
        if old.edit_id == draft.edit_id || !non_empty(&old) {
            state.drafts.remove(&target);
            if let Some(restored) = state.take_deferred_draft(&target)
                && (non_empty(&restored) || !restored.is_new())
            {
                state.drafts.insert(target, restored);
                return OverlayStashOutcome::RestoredDeferred;
            }
            return OverlayStashOutcome::Cleared;
        }
        return OverlayStashOutcome::PreservedExisting;
    }
    match existing {
        None => {
            state.drafts.insert(target, draft);
            OverlayStashOutcome::Stored
        }
        Some(old) if old.edit_id == draft.edit_id || !non_empty(&old) => {
            state.drafts.insert(target, draft);
            OverlayStashOutcome::Stored
        }
        Some(old) => {
            if !state
                .deferred_drafts
                .iter()
                .any(|(t, d)| t == &target && d == &old)
            {
                state.deferred_drafts.push((target.clone(), old));
            }
            state.drafts.insert(target, draft);
            OverlayStashOutcome::ConflictDeferred
        }
    }
}

impl Default for MediaNotesState {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaNotesState {
    pub(crate) fn new() -> Self {
        Self {
            panel_target: None,
            editor: None,
            drafts: HashMap::new(),
            selected: None,
            pending_ops: VecDeque::new(),
            deferred_drafts: Vec::new(),
            delete_captures: HashMap::new(),
            restore_feedback: HashMap::new(),
            toast_undo: None,
            library_switch_in_flight: false,
            deferred_library_switch: None,
            inflight_request_id: None,
            next_request_id: 1,
            library_generation: 0,
            video_clocks: HashMap::new(),
            pending_pen_capture: None,
            context_target: None,
            context_initialized: false,
            bar_bounds: Rc::new(Cell::new(None)),
            rail_bounds: Rc::new(Cell::new(None)),
            panel_bounds: Rc::new(Cell::new(None)),
            editor_bounds: Rc::new(Cell::new(None)),
            rail_drag: None,
            video_overlay_ops: HashMap::new(),
            video_overlay_editing: false,
            video_overlay_draft_synced: true,
            video_overlay_flush_inflight: None,
            video_overlay_teardown_target: None,
        }
    }

    pub(crate) fn video_overlay_needs_flush(&self) -> bool {
        self.video_overlay_editing && !self.video_overlay_draft_synced
    }

    /// 退出/切库屏障：页内输入未同步或冲刷 ACK 仍在途都必须先跨过。
    pub(crate) fn video_overlay_flush_barrier_pending(&self) -> bool {
        self.video_overlay_flush_inflight.is_some() || self.video_overlay_needs_flush()
    }

    pub(crate) fn reset_video_overlay_runtime(&mut self) {
        self.video_overlay_editing = false;
        self.video_overlay_draft_synced = true;
        self.video_overlay_flush_inflight = None;
    }

    pub(crate) fn reset_for_library(&mut self) {
        let next_generation = self.library_generation.wrapping_add(1).max(1);
        // 请求号跨库保持单调，避免旧库迟到回包与新库请求撞号。
        let next_request_id = self.next_request_id;
        *self = Self::new();
        self.library_generation = next_generation;
        self.next_request_id = next_request_id;
    }


    pub(crate) fn panel_open_for(&self, target: &MediaNoteTarget) -> bool {
        self.panel_target.as_ref() == Some(target)
    }

    pub(crate) fn draft_for(&self, target: &MediaNoteTarget) -> Option<&NoteDraft> {
        self.drafts.get(target)
    }

    pub(crate) fn selected_note_id(&self, target: &MediaNoteTarget) -> Option<&str> {
        self.selected
            .as_ref()
            .filter(|(t, _)| t == target)
            .map(|(_, id)| id.as_str())
    }

    pub(crate) fn set_selected(&mut self, target: &MediaNoteTarget, note_id: Option<String>) {
        self.selected = note_id.map(|id| (target.clone(), id));
    }

    pub(crate) fn clock(&self, target: &MediaNoteTarget) -> VideoClock {
        self.video_clocks.get(target).copied().unwrap_or_default()
    }

    pub(crate) fn update_clock(
        &mut self,
        target: &MediaNoteTarget,
        update: impl FnOnce(&mut VideoClock),
    ) {
        if !target.is_video() {
            return;
        }
        let clock = self.video_clocks.entry(target.clone()).or_default();
        update(clock);
    }

    pub(crate) fn update_editor_text(&mut self, target: &MediaNoteTarget, text: &str) -> bool {
        let same_editor = self
            .editor
            .as_ref()
            .is_some_and(|editor| &editor.target == target);
        if !same_editor {
            return false;
        }
        let Some(draft) = self.drafts.get_mut(target) else {
            return false;
        };
        if draft.text == text {
            return false;
        }
        draft.text = text.to_string();
        true
    }

    pub(crate) fn remove_draft(&mut self, target: &MediaNoteTarget) -> Option<NoteDraft> {
        self.drafts.remove(target)
    }

    pub(crate) fn next_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    pub(crate) fn track_video_overlay_op(
        &mut self,
        request_id: u64,
        target: MediaNoteTarget,
        op_id: String,
    ) {
        self.video_overlay_ops
            .insert(request_id, VideoOverlayOpBinding { target, op_id });
    }

    pub(crate) fn take_video_overlay_op(&mut self, request_id: u64) -> Option<VideoOverlayOpBinding> {
        self.video_overlay_ops.remove(&request_id)
    }
}

/// 指针是否位于图片显示矩形内；在则返回 clamp 到 0.01..0.99 的原图归一化坐标。
pub(crate) fn image_note_point(pointer: (f32, f32), image_rect: ViewerRect) -> Option<(f32, f32)> {
    if image_rect.w <= 0.0 || image_rect.h <= 0.0 {
        return None;
    }
    let inside = pointer.0 >= image_rect.x
        && pointer.0 <= image_rect.x + image_rect.w
        && pointer.1 >= image_rect.y
        && pointer.1 <= image_rect.y + image_rect.h;
    if !inside {
        return None;
    }
    let x = ((pointer.0 - image_rect.x) / image_rect.w).clamp(0.01, 0.99);
    let y = ((pointer.1 - image_rect.y) / image_rect.h).clamp(0.01, 0.99);
    Some((x, y))
}

/// 图片标注在画布内的相对坐标（中心对齐用 21px 编号圆）。
pub(crate) fn pin_local_position(
    image_rect: ViewerRect,
    canvas_rect: ViewerRect,
    x: f32,
    y: f32,
) -> (f32, f32) {
    let local_x = image_rect.x - canvas_rect.x + image_rect.w * x.clamp(0.01, 0.99);
    let local_y = image_rect.y - canvas_rect.y + image_rect.h * y.clamp(0.01, 0.99);
    (local_x, local_y)
}

/// 编号图钉视觉中心钳制：锚点在画布可见范围内时，保证完整 21px 图钉不被画布边裁掉；
/// 锚点本身已在画布外（平移/缩放滚出视口）时保持原坐标，由画布正常裁切、不误吸附到边缘。
pub(crate) fn clamp_pin_center(
    local_center: (f32, f32),
    canvas: ViewerRect,
    radius: f32,
) -> (f32, f32) {
    let within_x = local_center.0 >= 0.0 && local_center.0 <= canvas.w;
    let within_y = local_center.1 >= 0.0 && local_center.1 <= canvas.h;
    let clamp_axis = |value: f32, extent: f32, inside: bool| {
        if !inside {
            return value;
        }
        let radius = radius.max(0.0);
        let max = (extent - radius).max(radius);
        value.clamp(radius, max)
    };
    (
        clamp_axis(local_center.0, canvas.w, within_x),
        clamp_axis(local_center.1, canvas.h, within_y),
    )
}

/// 进度轨实际可点轨道（左右各内缩 [`VIDEO_RAIL_INSET_X`]），返回 `(起点 x, 宽度)`。
pub(crate) fn rail_track_bounds(rail: ViewerRect) -> (f32, f32) {
    (rail.x + VIDEO_RAIL_INSET_X, (rail.w - VIDEO_RAIL_INSET_X * 2.0).max(0.0))
}

/// 按进度轨矩形与指针绝对 x 换算毫秒（统一使用实际内缩后的轨道）。
#[cfg(test)]
pub(crate) fn rail_pointer_to_ms(pointer_x: f32, rail: ViewerRect, duration_ms: u64) -> u64 {
    let (track_x, track_w) = rail_track_bounds(rail);
    rail_x_to_ms(pointer_x - track_x, track_w, duration_ms)
}

/// 浮动编辑卡定位（对应定稿 `ffPlace` 语义）：图片在点击点侧上方，视频在进度轨上方居中。
pub(crate) fn place_note_editor(
    anchor: (f32, f32),
    size: (f32, f32),
    view: ViewerRect,
    up: bool,
) -> (f32, f32) {
    let (w, h) = (size.0.max(1.0), size.1.max(1.0));
    let raw_left = if up {
        anchor.0 - w * 0.5
    } else if anchor.0 + w + 22.0 > view.x + view.w {
        anchor.0 - w - 15.0
    } else {
        anchor.0 + 15.0
    };
    let raw_top = if up {
        anchor.1 - (h + 10.0)
    } else {
        anchor.1 - 22.0
    };
    let min_x = view.x + 10.0;
    let max_x = (view.x + view.w - w - 10.0).max(min_x);
    let min_y = view.y + 10.0;
    let max_y = (view.y + view.h - h - 12.0).max(min_y);
    (raw_left.clamp(min_x, max_x), raw_top.clamp(min_y, max_y))
}

/// 视频时间戳文本：`0:00.3`（十分位，截断而非四舍五入，与定稿 `ffStamp` 一致）。
pub(crate) fn format_note_timestamp(ms: u64) -> String {
    let total_tenths = ms / 100;
    let tenths = total_tenths % 10;
    let total_secs = total_tenths / 10;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}.{tenths}")
}

/// 总时长文本：`0:05`。
pub(crate) fn format_note_duration(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}")
}

/// 视频进度比例（0..1），时长未知时返回 0，绝不除零。
pub(crate) fn video_progress_ratio(at_ms: u64, duration_ms: u64) -> f32 {
    if duration_ms == 0 {
        return 0.0;
    }
    (at_ms as f64 / duration_ms as f64).clamp(0.0, 1.0) as f32
}

/// 按进度轨 x 坐标换算目标毫秒（输入为相对轨道原点与宽度，clamp 到 0..duration）。
pub(crate) fn rail_x_to_ms(offset_x: f32, width: f32, duration_ms: u64) -> u64 {
    if width <= 0.0 || duration_ms == 0 {
        return 0;
    }
    let ratio = (offset_x / width).clamp(0.0, 1.0);
    (ratio as f64 * duration_ms as f64).round().max(0.0) as u64
}

/// 视频快看是否由宿主笔记时间轴承担唯一控制体系：仅主图库（本地静态目录）的
/// QuickLook、未关闭、有可编辑的时间点笔记目标且宿主平台支持内嵌视频时为真。
/// 详情、灯箱、正文原位、外部/Apple/Quiet 预览与不可编辑目标（回收站/外源结果）
/// 一律为假，继续使用网页原生 `<video controls>`，可用性不降级。
pub(crate) fn quicklook_host_timeline_branch(
    webview_supported: bool,
    overlay_closing: bool,
    overlay_mode: Option<PreviewMode>,
    overlay_source: Option<PreviewSource>,
    has_note_target: bool,
    target_is_current: bool,
) -> bool {
    webview_supported
        && !overlay_closing
        && overlay_mode == Some(PreviewMode::QuickLook)
        && overlay_source == Some(PreviewSource::Gallery)
        && has_note_target
        && target_is_current
}

/// 判断目标媒体下是否已有指定 ID 的记录（不改写任何字段）。
pub(crate) fn media_note_target_has_note(
    target: &MediaNoteTarget,
    item: &Item,
    note_id: &str,
) -> bool {
    match target {
        MediaNoteTarget::Image { .. } => item.image_notes.iter().any(|note| note.id == note_id),
        MediaNoteTarget::Video { video_id, .. } => item.video_notes.iter().any(|note| {
            note.id == note_id
                && fullfold_core::media_notes::normalized_video_id(&note.video_id) == *video_id
        }),
    }
}

/// 过滤指定视频槽位的笔记（空槽位按 `v0` 归属），只读排序、不截断不改写。
pub(crate) fn notes_for_video(notes: &[VideoNote], video_id: &str) -> Vec<VideoNote> {
    let wanted = fullfold_core::media_notes::normalized_video_id(video_id);
    let mut out: Vec<VideoNote> = notes
        .iter()
        .filter(|note| fullfold_core::media_notes::normalized_video_id(&note.video_id) == wanted)
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        (a.at_ms, a.created_at, a.id.as_str()).cmp(&(b.at_ms, b.created_at, b.id.as_str()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_clamps_and_flips_like_design() {
        let view = ViewerRect::new(0.0, 0.0, 600.0, 400.0);
        let (x, y) = place_note_editor((100.0, 100.0), (275.0, 120.0), view, false);
        assert_eq!((x, y), (115.0, 78.0));
        let (x, y) = place_note_editor((520.0, 100.0), (275.0, 120.0), view, false);
        assert_eq!(x, 520.0 - 275.0 - 15.0);
        let (x, y) = place_note_editor((300.0, 390.0), (275.0, 120.0), view, true);
        assert_eq!(x, 300.0 - 137.5);
        assert_eq!(y, 390.0 - 130.0);
    }

    #[test]
    fn timestamp_and_ratio_helpers_are_total() {
        assert_eq!(format_note_timestamp(700), "0:00.7");
        assert_eq!(format_note_timestamp(3_250), "0:03.2");
        assert_eq!(format_note_duration(5_055), "0:05");
        assert_eq!(video_progress_ratio(500, 0), 0.0);
        assert_eq!(rail_x_to_ms(50.0, 100.0, 5_000), 2_500);
    }

    #[test]
    fn image_point_clamps_and_rejects_outside() {
        let rect = ViewerRect::new(10.0, 20.0, 200.0, 100.0);
        assert_eq!(image_note_point((5.0, 20.0), rect), None);
        assert_eq!(image_note_point((110.0, 70.0), rect), Some((0.5, 0.5)));
        let (x, y) = image_note_point((10.0, 20.0), rect).unwrap();
        assert_eq!((x, y), (0.01, 0.01));
    }

    #[test]
    fn corner_pins_stay_fully_reachable_but_offscreen_anchors_are_not_snapped() {
        let canvas = ViewerRect::new(0.0, 0.0, 400.0, 300.0);
        // 1%/99% 锚点贴画布四角：视觉中心钳到半径内，21px 图钉完整落在画布内。
        let local = pin_local_position(canvas, canvas, 0.01, 0.01);
        let (cx, cy) = clamp_pin_center(local, canvas, MEDIA_NOTE_PIN_RADIUS);
        assert_eq!((cx, cy), (10.5, 10.5));
        assert!(cx - MEDIA_NOTE_PIN_RADIUS >= 0.0 && cy - MEDIA_NOTE_PIN_RADIUS >= 0.0);
        let local = pin_local_position(canvas, canvas, 0.99, 0.99);
        let (cx, cy) = clamp_pin_center(local, canvas, MEDIA_NOTE_PIN_RADIUS);
        assert_eq!((cx, cy), (389.5, 289.5));
        assert!(cx + MEDIA_NOTE_PIN_RADIUS <= canvas.w + 1e-4);
        assert!(cy + MEDIA_NOTE_PIN_RADIUS <= canvas.h + 1e-4);
        // 草稿蓝点使用较小半径。
        let (dx, dy) = clamp_pin_center((2.0, 298.0), canvas, MEDIA_NOTE_DRAFT_PIN_RADIUS);
        assert_eq!((dx, dy), (6.5, 293.5));
        // 平移/缩放滚出画布的锚点保持原坐标，不吸附到边缘。
        let off = pin_local_position(
            ViewerRect::new(-300.0, -160.0, 1600.0, 1200.0),
            canvas,
            0.01,
            0.01,
        );
        assert!(off.0 < 0.0 && off.1 < 0.0);
        assert_eq!(clamp_pin_center(off, canvas, MEDIA_NOTE_PIN_RADIUS), off);
        let outside_axis = clamp_pin_center((-5.0, 20.0), canvas, MEDIA_NOTE_PIN_RADIUS);
        assert_eq!(outside_axis.0, -5.0, "画布外轴不吸附");
        assert_eq!(outside_axis.1, 20.0);
    }

    #[test]
    fn rail_click_uses_inset_track_bounds_for_all_fill_markers_and_pointer() {
        let rail = ViewerRect::new(100.0, 0.0, 109.0, 26.0);
        let (track_x, track_w) = rail_track_bounds(rail);
        assert_eq!((track_x, track_w), (104.5, 100.0));
        assert_eq!(rail_pointer_to_ms(104.5, rail, 5_000), 0);
        assert_eq!(rail_pointer_to_ms(154.5, rail, 5_000), 2_500);
        assert_eq!(rail_pointer_to_ms(204.5, rail, 5_000), 5_000);
        // 越界指针夹到两端，且与内缩后的宽度一致（旧实现用整宽会偏到约 2.3s/4.9s）。
        assert_eq!(rail_pointer_to_ms(100.0, rail, 5_000), 0);
        assert_eq!(rail_pointer_to_ms(209.0, rail, 5_000), 5_000);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/media_notes_tests.rs"]
mod media_notes_tests;

#[cfg(test)]
#[path = "../../tests/unit/media_notes_recovery_tests.rs"]
mod media_notes_recovery_tests;
