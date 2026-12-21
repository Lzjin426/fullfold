//! Active dialog and preview state.

use std::collections::VecDeque;

use crate::*;

/// 待用户决定的旧剪藏重新抓取询问项。
#[derive(Clone)]
pub(crate) struct RecapturePromptItem {
    pub(crate) library_stamp: String,
    pub(crate) request_id: u64,
    pub(crate) item_version: String,
    pub(crate) item_id: crate::api::ItemId,
    pub(crate) item_title: String,
    pub(crate) payload: crate::api::CapturePayload,
    pub(crate) preview: fullfold_core::recapture::RecapturePreview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrashOpKind {
    Trash,
    Restore,
}

/// 在途的移入回收站/恢复请求：回包必须匹配库身份与请求号才驱动提示/撤销栈。
#[derive(Clone, Debug)]
pub(crate) struct PendingTrashOp {
    pub(crate) library_stamp: String,
    pub(crate) request_id: u64,
    pub(crate) ids: Vec<crate::api::ItemId>,
    pub(crate) kind: TrashOpKind,
}

#[derive(Default)]
pub(crate) struct ModalState {
    pub(crate) dialog: Option<DialogState>,
    pub(crate) return_focus: Option<FocusHandle>,
    pub(crate) overlay: Option<PreviewState>,
    /// 快照正文图片灯箱（与 QuickLook 同款缩放交互，单图，不联动图库列表）。
    pub(crate) image_preview: Option<ImagePreview>,
    /// 旧剪藏重抓待确认队列（单条与批量多条共用，逐条询问「覆盖当前剪藏 / 新建一个剪藏」）。
    pub(crate) recapture_queue: VecDeque<RecapturePromptItem>,
    /// 当前队首重抓是否正在后台落盘，避免重复点击提交。
    pub(crate) recapture_busy: bool,
    /// 已发往后台、尚未收到逐项结果的回收站/恢复请求。
    pub(crate) pending_trash_ops: VecDeque<PendingTrashOp>,
}

impl ModalState {
    /// Drop the previous library preview before retiring its backdrop.
    pub(crate) fn reset_for_library(&mut self) {
        self.return_focus = None;
        self.overlay = None;
        self.recapture_queue.clear();
        self.recapture_busy = false;
        self.pending_trash_ops.clear();
    }

    pub(crate) fn begin_trash_op(&mut self, op: PendingTrashOp) {
        self.pending_trash_ops.push_back(op);
    }

    /// 只有当前库且请求号匹配的在途请求才接收回包；旧库/旧请求结果直接丢弃。
    pub(crate) fn finish_trash_op(
        &mut self,
        current_library_stamp: Option<&str>,
        library_stamp: &str,
        request_id: u64,
    ) -> Option<PendingTrashOp> {
        if current_library_stamp != Some(library_stamp) {
            return None;
        }
        let ix = self.pending_trash_ops.iter().position(|op| {
            op.request_id == request_id && op.library_stamp == library_stamp
        })?;
        self.pending_trash_ops.remove(ix)
    }

    pub(crate) fn has_pending_restore(&self) -> bool {
        self.pending_trash_ops
            .iter()
            .any(|op| op.kind == TrashOpKind::Restore)
    }

    /// 只接收属于当前图库的确认请求；迟到旧库回包直接丢弃。
    pub(crate) fn accept_recapture_prompt(
        &mut self,
        current_library_stamp: Option<&str>,
        item: RecapturePromptItem,
    ) -> bool {
        if current_library_stamp != Some(item.library_stamp.as_str()) {
            return false;
        }
        self.recapture_queue.push_back(item);
        true
    }

    /// 只有图库与请求号都匹配当前队首时才消费完成回包并弹出队列项。
    pub(crate) fn finish_recapture(
        &mut self,
        current_library_stamp: Option<&str>,
        library_stamp: &str,
        request_id: u64,
    ) -> bool {
        if current_library_stamp != Some(library_stamp) {
            return false;
        }
        let Some(front) = self.recapture_queue.front() else {
            return false;
        };
        if front.request_id != request_id || front.library_stamp != library_stamp {
            return false;
        }
        self.recapture_busy = false;
        self.recapture_queue.pop_front();
        true
    }
}

#[cfg(test)]
#[path = "../../tests/unit/recapture_identity_tests.rs"]
mod tests;
