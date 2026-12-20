//! Active dialog and preview state.

use std::collections::VecDeque;

use crate::*;

/// 待用户决定的旧剪藏重新抓取询问项。
#[derive(Clone)]
pub(crate) struct RecapturePromptItem {
    pub(crate) item_id: crate::api::ItemId,
    pub(crate) item_title: String,
    pub(crate) payload: crate::api::CapturePayload,
    pub(crate) preview: fullfold_core::recapture::RecapturePreview,
}

#[derive(Default)]
pub(crate) struct ModalState {
    pub(crate) dialog: Option<DialogState>,
    pub(crate) overlay: Option<PreviewState>,
    /// 快照正文图片灯箱（与 QuickLook 同款缩放交互，单图，不联动图库列表）。
    pub(crate) image_preview: Option<ImagePreview>,
    /// 旧剪藏重抓待确认队列（单条与批量多条共用，逐条询问「覆盖当前剪藏 / 新建一个剪藏」）。
    pub(crate) recapture_queue: VecDeque<RecapturePromptItem>,
    /// 当前队首重抓是否正在后台落盘，避免重复点击提交。
    pub(crate) recapture_busy: bool,
}

impl ModalState {
    /// Drop the previous library preview before retiring its backdrop.
    pub(crate) fn reset_for_library(&mut self) {
        self.overlay = None;
        self.recapture_queue.clear();
        self.recapture_busy = false;
    }
}
