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
    /// 本轮扫描发现的「Quiet 有新改动」条数，扫描结束汇总反馈。
    pub(crate) quiet_scan_remote: usize,
    /// 本轮扫描顺带推送成功的批注数。
    pub(crate) quiet_scan_pushed: usize,
    /// 本轮扫描里单项同步失败的摘要（扫描结束汇总成一条可读错误）。
    pub(crate) quiet_scan_failures: Vec<String>,
    /// 用户手动点了「立即同步」：结束时无论结果都要给明确反馈。
    pub(crate) quiet_manual_sync: bool,
    /// 顶部「Quiet 中有新改动」被点「忽略/稍后」的 rev（同一条不重复打扰）。
    pub(crate) quiet_remote_dismissed: HashMap<ItemId, String>,
    /// 窗口上一帧是否处于激活态：重新获得焦点时轻量核对当前关联文章。
    pub(crate) focus_was_active: bool,
    /// 上次焦点核对时间：频繁切换窗口时做最小节流。
    pub(crate) last_focus_check: Option<web_time::Instant>,
}

impl QuietIntegrationState {
    /// Reset linked-document UI and scan results for a new library.
    pub(crate) fn reset_for_library(&mut self) {
        self.quiet_dialog = None;
        self.quiet_versions = None;
        self.quiet_lost.clear();
        self.quiet_cli_missing = false;
        self.quiet_scan_versions = 0;
        self.quiet_scan_remote = 0;
        self.quiet_scan_pushed = 0;
        self.quiet_scan_failures.clear();
        self.quiet_manual_sync = false;
        self.quiet_remote_dismissed.clear();
        self.focus_was_active = false;
        self.last_focus_check = None;
    }
}
