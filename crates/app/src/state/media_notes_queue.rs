//! 媒体标注串行操作队列、草稿失败恢复与持久化数据模型。
//!
//! 同一时刻只允许一笔媒体标注补丁在途；后续保存/删除/撤销按入队顺序依次发送。
//! 每个请求绑定发起时的资料库代次、媒体目标与请求号，回包严格匹配后才生效；
//! 界面不在回包前乐观显示未确认结果，失败时把完整草稿放回草稿表且绝不覆盖
//! 正在编辑的另一条草稿。

use fullfold_core::media_notes::{clean_note_text, note_text_issue, NoteTextIssue, MEDIA_NOTES_MAX};
use fullfold_core::{ImageNote, VideoNote};

use crate::api::{Item, ItemId};
use crate::state::models::UndoAction;

use super::media_notes::{media_note_target_has_note, NoteDraft};
use super::media_notes::MediaNoteTarget;


/// 后台删除前捕获的权威记录：索引与记录均来自实际落盘前的最新条目，绝不用界面旧副本。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DeletedNoteSnapshot {
    Image {
        index: usize,
        note: ImageNote,
    },
    Video {
        index: usize,
        note: VideoNote,
    },
}

impl DeletedNoteSnapshot {
    pub(crate) fn into_parts(
        self,
    ) -> (
        Option<(usize, ImageNote)>,
        Option<(usize, VideoNote)>,
    ) {
        match self {
            Self::Image { index, note } => (Some((index, note)), None),
            Self::Video { index, note } => (None, Some((index, note))),
        }
    }
}

/// 删除操作捕获的权威快照；`Delete(None)` 表示磁盘上已不存在该记录（幂等空操作）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MediaNotesOpCapture {
    None,
    Delete(Option<DeletedNoteSnapshot>),
}

/// 当前 UI 代次下等待匹配回包的删除捕获。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CapturedDelete {
    pub library_generation: u64,
    pub item_id: ItemId,
    pub target: MediaNoteTarget,
    pub snapshot: Option<DeletedNoteSnapshot>,
}

/// 撤销恢复的完成反馈应落到哪里：指定 Toast 实例、键盘入口或无需反馈。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum RestoreFeedback {
    #[default]
    None,
    Toast { toast_id: u64, restore_index: usize },
    Keyboard { restore_index: usize },
}

/// 撤销 Toast 与其代表的精确动作绑定，防止后来通知/动作被串确认。
#[derive(Clone)]
pub(crate) struct ToastUndoBinding {
    pub toast_id: u64,
    pub action: UndoAction,
}

/// 后台执行的媒体标注原子操作（携带目标与内容；工作线程读取最新权威条目后应用）。
#[derive(Clone, Debug)]
pub(crate) enum MediaNotesJobOp {
    /// 保存/编辑一条草稿；`now` 是界面发起时的时间戳。
    Save {
        target: MediaNoteTarget,
        draft: NoteDraft,
        now: i64,
    },
    /// 删除目标媒体下指定 ID 的记录。
    Delete {
        target: MediaNoteTarget,
        note_id: String,
    },
    /// 按权威最新列表只恢复被删记录，保留其余记录与后来的编辑。
    Restore {
        target: MediaNoteTarget,
        image_note: Option<(usize, ImageNote)>,
        video_note: Option<(usize, VideoNote)>,
    },
}

/// 请求失败/成功时所需的状态恢复数据。
#[derive(Clone)]
pub(crate) enum PendingRecovery {
    /// 保存失败：放回完整草稿，并可重开编辑器继续修改/重试。
    Save {
        draft: NoteDraft,
        reopen_editor: bool,
    },
    /// 删除成功：由后台删除前捕获的权威快照生成可撤销项；失败时恢复编辑中草稿（若有）。
    Delete {
        restore_draft: Option<(NoteDraft, bool)>,
    },
    /// 恢复失败：把撤销项放回撤销栈，保留可重试入口。
    Restore { action: UndoAction },
}

/// 队列中的一条媒体标注请求。
#[derive(Clone)]
pub(crate) struct PendingMediaOp {
    pub request_id: u64,
    /// 发起请求时的资料库代次；切库后旧回包与旧任务一律作废。
    pub library_generation: u64,
    pub item_id: ItemId,
    pub target: MediaNoteTarget,
    pub op: MediaNotesJobOp,
    pub recovery: PendingRecovery,
}

/// 等待暂停捕获回传的请求；与资料库代次、视频目标和请求号严格绑定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingPenCapture {
    pub target: MediaNoteTarget,
    pub library_generation: u64,
    pub capture_id: u64,
}

impl PendingPenCapture {
    pub(crate) fn matches(
        &self,
        library_generation: u64,
        target: &MediaNoteTarget,
        capture_id: u64,
    ) -> bool {
        self.library_generation == library_generation
            && &self.target == target
            && self.capture_id == capture_id
    }
}

/// 保存前草稿校验问题（与核心校验同一套上限，供 UI 计数与内联错误显示）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MediaNotesDraftIssue {
    Empty,
    TooLong { count: usize },
    TooMany { existing: usize },
    MissingEdit,
}

/// 校验草稿文字长度与新增条数上限；校验不通过时绝不截断草稿或关闭编辑器。
pub(crate) fn draft_save_issue(
    target: &MediaNoteTarget,
    draft: &NoteDraft,
    item: &Item,
) -> Option<MediaNotesDraftIssue> {
    if let Some(issue) = note_text_issue(&draft.text) {
        return Some(match issue {
            NoteTextIssue::Empty => MediaNotesDraftIssue::Empty,
            NoteTextIssue::TooLong { count } => MediaNotesDraftIssue::TooLong { count },
        });
    }
    let notes_len = match target {
        MediaNoteTarget::Image { .. } => item.image_notes.len(),
        MediaNoteTarget::Video { .. } => item.video_notes.len(),
    };
    match &draft.edit_id {
        Some(id) if media_note_target_has_note(target, item, id) => None,
        Some(_) => Some(MediaNotesDraftIssue::MissingEdit),
        None if notes_len >= MEDIA_NOTES_MAX => Some(MediaNotesDraftIssue::TooMany {
            existing: notes_len,
        }),
        None => None,
    }
}

/// 失败草稿恢复结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestoredDraftOutcome {
    /// 放回当前草稿表（目标此前没有活动草稿）。
    Inserted,
    /// 活动草稿与失败草稿完全一致，无需重复插入。
    AlreadySame,
    /// 目标正在编辑另一份草稿：保留活动草稿原样，失败草稿转入待处理队列。
    Deferred,
}

impl super::media_notes::MediaNotesState {
    /// 入队一笔操作，返回 `(request_id, 是否应立即发送)`。
    pub(crate) fn enqueue_media_op(
        &mut self,
        item_id: ItemId,
        target: MediaNoteTarget,
        op: MediaNotesJobOp,
        recovery: PendingRecovery,
    ) -> (u64, bool) {
        self.enqueue_media_op_with_feedback(
            item_id,
            target,
            op,
            recovery,
            RestoreFeedback::None,
        )
    }

    /// 入队并绑定本次恢复的确认反馈去向。
    pub(crate) fn enqueue_media_op_with_feedback(
        &mut self,
        item_id: ItemId,
        target: MediaNoteTarget,
        op: MediaNotesJobOp,
        recovery: PendingRecovery,
        feedback: RestoreFeedback,
    ) -> (u64, bool) {
        let request_id = self.next_request_id();
        let library_generation = self.library_generation;
        let was_empty = self.pending_ops.is_empty();
        self.pending_ops.push_back(PendingMediaOp {
            request_id,
            library_generation,
            item_id,
            target,
            op,
            recovery,
        });
        if feedback != RestoreFeedback::None {
            self.restore_feedback.insert(request_id, feedback);
        }
        (request_id, was_empty)
    }

    pub(crate) fn take_restore_feedback(&mut self, request_id: u64) -> RestoreFeedback {
        self.restore_feedback
            .remove(&request_id)
            .unwrap_or_default()
    }

    /// 记录后台删除前捕获的权威快照；仅接受当前库代次，旧库迟到消息直接忽略。
    pub(crate) fn record_delete_capture(
        &mut self,
        library_generation: u64,
        item_id: ItemId,
        target: MediaNoteTarget,
        request_id: u64,
        snapshot: Option<DeletedNoteSnapshot>,
    ) {
        if library_generation != self.library_generation {
            return;
        }
        self.delete_captures.insert(
            request_id,
            CapturedDelete {
                library_generation,
                item_id,
                target,
                snapshot,
            },
        );
    }

    /// 取走与当前队首删除请求完全匹配的权威快照；任何字段不符都不采用。
    pub(crate) fn take_delete_capture(
        &mut self,
        library_generation: u64,
        item_id: &str,
        target: &MediaNoteTarget,
        request_id: u64,
    ) -> Option<Option<DeletedNoteSnapshot>> {
        let captured = self.delete_captures.remove(&request_id)?;
        if captured.library_generation != library_generation
            || captured.item_id != item_id
            || &captured.target != target
        {
            return None;
        }
        Some(captured.snapshot)
    }

    pub(crate) fn bind_toast_undo(&mut self, toast_id: u64, action: UndoAction) {
        self.toast_undo = Some(ToastUndoBinding { toast_id, action });
    }

    pub(crate) fn clear_toast_undo_if(&mut self, toast_id: u64) {
        if self
            .toast_undo
            .as_ref()
            .is_some_and(|binding| binding.toast_id == toast_id)
        {
            self.toast_undo = None;
        }
    }

    pub(crate) fn toast_undo_action(&self, toast_id: u64) -> Option<UndoAction> {
        self.toast_undo
            .as_ref()
            .filter(|binding| binding.toast_id == toast_id)
            .map(|binding| binding.action.clone())
    }

    pub(crate) fn has_pending_ops(&self) -> bool {
        !self.pending_ops.is_empty()
    }

    /// 是否有尚未落盘确认的媒体标注撤销恢复；在途期间键盘/Toast 不得继续撤更早动作。
    pub(crate) fn has_pending_restore(&self) -> bool {
        !self.restore_feedback.is_empty()
            || self
                .pending_ops
                .iter()
                .any(|op| matches!(op.recovery, PendingRecovery::Restore { .. }))
    }

    pub(crate) fn cancel_deferred_library_switch_on_failure(&mut self) -> bool {
        self.deferred_library_switch.take().is_some()
    }

    /// 回包严格匹配：资料库代次、媒体目标、条目与请求号全部一致且位于队首才取走。
    pub(crate) fn take_media_op_response(
        &mut self,
        library_generation: u64,
        item_id: &str,
        target: &MediaNoteTarget,
        request_id: u64,
    ) -> Option<PendingMediaOp> {
        if self.library_generation != library_generation {
            return None;
        }
        let front = self.pending_ops.front()?;
        if front.library_generation != library_generation
            || front.item_id != item_id
            || &front.target != target
            || front.request_id != request_id
        {
            return None;
        }
        self.inflight_request_id = None;
        self.pending_ops.pop_front()
    }

    /// 队首请求（供统一派发）。
    pub(crate) fn front_pending_op(&self) -> Option<&PendingMediaOp> {
        self.pending_ops.front()
    }

    /// 取走尚未发送的队首请求并登记为在途；重复调用绝不重复投递同一请求。
    pub(crate) fn claim_front_media_op_for_dispatch(&mut self) -> Option<PendingMediaOp> {
        let front = self.front_pending_op()?.clone();
        if self.inflight_request_id == Some(front.request_id) {
            return None;
        }
        self.inflight_request_id = Some(front.request_id);
        Some(front)
    }

    /// 失败草稿放回：绝不覆盖正在写的另一份草稿；同目标冲突时转存待处理集合。
    pub(crate) fn recover_failed_draft(
        &mut self,
        target: MediaNoteTarget,
        draft: NoteDraft,
    ) -> RestoredDraftOutcome {
        match self.drafts.get(&target) {
            None => {
                self.drafts.insert(target, draft);
                RestoredDraftOutcome::Inserted
            }
            Some(existing) if existing == &draft => RestoredDraftOutcome::AlreadySame,
            Some(_) => {
                if !self
                    .deferred_drafts
                    .iter()
                    .any(|(t, d)| t == &target && d == &draft)
                {
                    self.deferred_drafts.push((target, draft));
                }
                RestoredDraftOutcome::Deferred
            }
        }
    }

    /// 新开编辑框前取走同目标暂存失败草稿（若存在），避免永远不可达。
    pub(crate) fn take_deferred_draft(&mut self, target: &MediaNoteTarget) -> Option<NoteDraft> {
        let ix = self
            .deferred_drafts
            .iter()
            .position(|(t, _)| t == target)?;
        Some(self.deferred_drafts.remove(ix).1)
    }

    /// 新开标注前的草稿裁决：已有非空活动草稿优先，其次取回同目标暂存失败草稿，
    /// 两者都没有才使用刚构造的新草稿（图片坐标 / 视频时间点）。
    pub(crate) fn take_open_draft_or(
        &mut self,
        target: &MediaNoteTarget,
        fresh: NoteDraft,
    ) -> NoteDraft {
        if let Some(existing) = self.drafts.get(target) {
            if !existing.is_new() || !clean_note_text(&existing.text).is_empty() {
                return existing.clone();
            }
        }
        self.take_deferred_draft(target).unwrap_or(fresh)
    }

    /// 暂停捕获专用 ACK 消费：只认当前库代次/目标/请求号且合法非负秒数；
    /// 旧请求、切换后的迟到回包忽略；真实 0 秒合法返回 `Some(0)`。
    pub(crate) fn accept_video_pause_ack(
        &mut self,
        target: &MediaNoteTarget,
        capture_id: u64,
        sec: f64,
        context_is_target: bool,
    ) -> Option<u64> {
        if !target.is_video() || !sec.is_finite() || sec < 0.0 {
            return None;
        }
        let pending = self.pending_pen_capture.as_ref()?;
        if !pending.matches(self.library_generation, target, capture_id) {
            return None;
        }
        self.pending_pen_capture = None;
        if !context_is_target {
            return None;
        }
        Some((sec * 1000.0).round() as u64)
    }

    /// 等待超时：仅当挂起项仍与目标、库代次、请求号一致时清除，返回是否确实超时。
    pub(crate) fn expire_video_pause_capture(
        &mut self,
        target: &MediaNoteTarget,
        capture_id: u64,
    ) -> bool {
        let still_current = self.pending_pen_capture.as_ref().is_some_and(|pending| {
            pending.matches(self.library_generation, target, capture_id)
        });
        if still_current {
            self.pending_pen_capture = None;
        }
        still_current
    }

    /// 清理并判断是否存在在途恢复请求（保留用于稳定性测试/诊断）。
    #[cfg(test)]
    pub(crate) fn pending_len(&self) -> usize {
        self.pending_ops.len()
    }
}
