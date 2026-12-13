//! Editing, import, and transient interaction state.

use crate::*;

pub(crate) struct InteractionState {
    pub(crate) tag_picker_open: bool,
    pub(crate) folder_picker_open: bool,
    pub(crate) editing: Option<Editing>,
    pub(crate) import: Option<ImportAnim>,
    pub(crate) import_hint: Option<(String, Instant)>,
    pub(crate) exif_open: bool,
    pub(crate) clipboard_hint: Option<(String, Instant)>,
    /// 外部文件拖入的路径数（0 = 无拖放高亮）
    pub(crate) drag_count: usize,
    /// 全局捕获热键注册结果（false = 被占用，已提示）。
    pub(crate) capture_hotkey_ok: bool,
    /// 当前导入是否来自全局捕获（决定完成 toast 文案）。
    pub(crate) capture_import_pending: bool,
}

impl InteractionState {
    /// End editing tied to the previous library.
    pub(crate) fn reset_for_library(&mut self) {
        self.editing = None;
    }
}
