//! Quiet export and synchronization state.

use crate::*;

/// 单次同步任务（按 `sync_gen` 隔离）的累计结果，避免并发自动扫描与手动同步互相串台。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct QuietSyncRun {
    pub(crate) manual: bool,
    pub(crate) versions: usize,
    pub(crate) remote: usize,
    pub(crate) pushed: usize,
    pub(crate) failures: Vec<String>,
}

pub(crate) struct QuietIntegrationState {
    pub(crate) quiet_dialog: Option<ui::quiet_modal::QuietExportDialog>,
    /// Quiet 版本历史弹窗。
    pub(crate) quiet_versions: Option<ui::quiet_versions_modal::QuietVersionsDialog>,
    /// 启动扫描发现的失联 Quiet 文档（运行时状态，不落盘）。
    pub(crate) quiet_lost: HashSet<ItemId>,
    /// 本机没有 quiet CLI（启动扫描报告）；入口显示不可用提示。
    pub(crate) quiet_cli_missing: bool,
    /// 单调递增同步代次：每次自动/手动同步各自独立计账。
    pub(crate) quiet_sync_gen: u64,
    /// 当前活跃手动同步的代次；并发自动扫描绝不清除或抢走它。
    pub(crate) quiet_manual_sync_gen: Option<u64>,
    /// 按 `sync_gen` 隔离的在途同步统计。
    pub(crate) quiet_sync_runs: HashMap<u64, QuietSyncRun>,
    /// 正在「更新到本文」的条目 ID（防双击重入并发备份覆盖）。
    pub(crate) quiet_applying_id: Option<ItemId>,
    /// 顶部「Quiet 中有新改动」被点「忽略/稍后」的 rev（同一条不重复打扰）。
    pub(crate) quiet_remote_dismissed: HashMap<ItemId, String>,
    /// 窗口上一帧是否处于激活态：重新获得焦点时轻量核对当前关联文章。
    pub(crate) focus_was_active: bool,
    /// 上次焦点核对时间：频繁切换窗口时做最小节流。
    pub(crate) last_focus_check: Option<web_time::Instant>,
}

impl QuietIntegrationState {
    pub(crate) fn new() -> Self {
        Self {
            quiet_dialog: None,
            quiet_versions: None,
            quiet_lost: HashSet::new(),
            quiet_cli_missing: false,
            quiet_sync_gen: 0,
            quiet_manual_sync_gen: None,
            quiet_sync_runs: HashMap::new(),
            quiet_applying_id: None,
            quiet_remote_dismissed: HashMap::new(),
            focus_was_active: false,
            last_focus_check: None,
        }
    }

    /// 分配新的同步代次并初始化该代次独立统计。
    pub(crate) fn begin_sync(&mut self, manual: bool) -> u64 {
        self.quiet_sync_gen = self.quiet_sync_gen.wrapping_add(1).max(1);
        let sync_gen = self.quiet_sync_gen;
        self.quiet_sync_runs.insert(
            sync_gen,
            QuietSyncRun {
                manual,
                ..Default::default()
            },
        );
        if manual {
            self.quiet_manual_sync_gen = Some(sync_gen);
        }
        sync_gen
    }

    /// 累加指定代次的单项同步结果；不同代次严格隔离。
    pub(crate) fn record_sync_item(
        &mut self,
        sync_gen: u64,
        manual: bool,
        has_version: bool,
        remote_pending: bool,
        pushed: usize,
        error: Option<&str>,
    ) {
        let run = self
            .quiet_sync_runs
            .entry(sync_gen)
            .or_insert_with(|| QuietSyncRun {
                manual,
                ..Default::default()
            });
        if has_version {
            run.versions += 1;
        }
        if remote_pending {
            run.remote += 1;
        }
        run.pushed += pushed;
        if let Some(err) = error {
            if run.failures.len() < 3 {
                run.failures.push(err.to_string());
            }
        }
    }

    /// 结算指定代次；返回该代次统计以及是否为当前活跃手动同步的回包。
    pub(crate) fn finish_sync(&mut self, sync_gen: u64, manual: bool) -> (QuietSyncRun, bool) {
        let run = self
            .quiet_sync_runs
            .remove(&sync_gen)
            .unwrap_or_else(|| QuietSyncRun {
                manual,
                ..Default::default()
            });
        let is_active_manual = manual && self.quiet_manual_sync_gen == Some(sync_gen);
        if is_active_manual {
            self.quiet_manual_sync_gen = None;
        }
        (run, is_active_manual)
    }

    /// Reset linked-document UI and scan results for a new library.
    pub(crate) fn reset_for_library(&mut self) {
        self.quiet_dialog = None;
        self.quiet_versions = None;
        self.quiet_lost.clear();
        self.quiet_cli_missing = false;
        self.quiet_manual_sync_gen = None;
        self.quiet_sync_runs.clear();
        self.quiet_applying_id = None;
        self.quiet_remote_dismissed.clear();
        self.focus_was_active = false;
        self.last_focus_check = None;
    }
}

#[cfg(test)]
mod tests {
    use super::QuietIntegrationState;

    #[test]
    fn concurrent_auto_scan_never_steals_manual_sync_or_mixes_counts() {
        let mut st = QuietIntegrationState::new();
        let auto_gen = st.begin_sync(false);
        let manual_gen = st.begin_sync(true);
        assert_eq!(st.quiet_manual_sync_gen, Some(manual_gen));

        // 自动扫描先收到一条远端改动和一条失败，并发手动同步只推送了 1 条批注。
        st.record_sync_item(auto_gen, false, true, true, 0, Some("自动扫描读另一篇失败"));
        st.record_sync_item(manual_gen, true, false, false, 1, None);

        // 自动扫描先完成：绝不能抢走手动同步标记，也不得吞掉手动同步计数。
        let (auto_run, auto_is_manual) = st.finish_sync(auto_gen, false);
        assert!(!auto_is_manual);
        assert_eq!((auto_run.versions, auto_run.remote, auto_run.pushed), (1, 1, 0));
        assert_eq!(auto_run.failures.len(), 1);
        assert_eq!(
            st.quiet_manual_sync_gen,
            Some(manual_gen),
            "自动扫描结束不得清除活跃手动同步"
        );

        // 手动同步随后完成：拿回自己的统计且清掉活跃手动同步标记。
        let (manual_run, manual_is_active) = st.finish_sync(manual_gen, true);
        assert!(manual_is_active);
        assert_eq!((manual_run.versions, manual_run.remote, manual_run.pushed), (0, 0, 1));
        assert!(manual_run.failures.is_empty());
        assert_eq!(st.quiet_manual_sync_gen, None);
    }
}
