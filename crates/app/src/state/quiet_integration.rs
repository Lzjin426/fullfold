//! Quiet export and synchronization state.

use crate::*;

pub(crate) struct QuietIntegrationState {
    pub(crate) quiet_dialog: Option<ui::quiet_modal::QuietExportDialog>,
    /// Quiet 版本历史弹窗。
    pub(crate) quiet_versions: Option<ui::quiet_versions_modal::QuietVersionsDialog>,
    /// 启动扫描发现的失联 Quiet 文档（运行时状态，不落盘）。
    pub(crate) quiet_lost: HashSet<ItemId>,
    /// 本机没有 quiet CLI（启动扫描报告）；入口显示不可用提示。
    pub(crate) quiet_cli_missing: bool,
    /// 本轮启动扫描新存的版本数，扫描结束一次性提示。
    pub(crate) quiet_scan_versions: usize,
}

impl QuietIntegrationState {
    /// Reset linked-document UI and scan results for a new library.
    pub(crate) fn reset_for_library(&mut self) {
        self.quiet_dialog = None;
        self.quiet_versions = None;
        self.quiet_lost.clear();
        self.quiet_cli_missing = false;
        self.quiet_scan_versions = 0;
    }
}
