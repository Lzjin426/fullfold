//! Editing, import, and transient interaction state.

use crate::*;

pub(crate) struct InteractionState {
    pub(crate) tag_picker_open: bool,
    pub(crate) folder_picker_open: bool,
    pub(crate) editing: Option<Editing>,
    pub(crate) import: Option<ImportAnim>,
    pub(crate) import_hint: Option<(String, Instant)>,
    pub(crate) exif_open: bool,
    /// 检查器「更多」折叠：评分 / 出处 / EXIF 默认收起，不删原有能力。
    pub(crate) meta_more_open: bool,
    pub(crate) clipboard_hint: Option<(String, Instant)>,
    /// 外部文件拖入的路径数（0 = 无拖放高亮）
    pub(crate) drag_count: usize,
    /// 当前导入是否来自全局捕获（决定完成 toast 文案）。
    pub(crate) capture_import_pending: bool,
    /// 主窗口图片拖拽是否越出视口（网格/外部仓库卡片拖出窗外打开对照窗）。
    pub(crate) copy_image_drag: bool,
    pub(crate) copy_drag_original: Option<crate::ui::compare_window::drag_out::DragOriginal>,
    pub(crate) compare_drag_preview: crate::platform::compare_window::DragPreview,
    pub(crate) compare_release: Option<(crate::ui::compare_window::drag_out::CompareRelease, (f32, f32))>,
    pub(crate) drag_out: Option<crate::ui::compare_window::DragOutState>,
    /// 详情预览从图片本体拖出窗外的候选状态。
    pub(crate) preview_drag_out: Option<crate::ui::compare_window::PreviewDragOutState>,
}

impl InteractionState {
    /// End editing tied to the previous library.
    pub(crate) fn reset_for_library(&mut self) {
        self.editing = None;
        self.copy_image_drag = false;
        self.copy_drag_original = None;
        self.compare_drag_preview = Default::default();
        self.drag_out = None;
        self.compare_release = None;
        self.preview_drag_out = None;
    }
}
