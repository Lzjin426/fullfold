//! Active dialog and preview state.

use crate::*;

pub(crate) struct ModalState {
    pub(crate) dialog: Option<DialogState>,
    pub(crate) overlay: Option<PreviewState>,
    /// 快照正文图片灯箱（与 QuickLook 同款缩放交互，单图，不联动图库列表）。
    pub(crate) image_preview: Option<ImagePreview>,
}

impl ModalState {
    /// Drop the previous library preview before retiring its backdrop.
    pub(crate) fn reset_for_library(&mut self) {
        self.overlay = None;
    }
}
