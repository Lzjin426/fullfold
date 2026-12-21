//! Quiet export and synchronization state.

use crate::*;

/// Quiet 双向同步总闸：全仓唯一开关，默认关闭。
///
/// 关闭时只在入口层屏蔽所有双向同步能力：不自动扫描、不回焦核对、不自动回推批注、
/// 不渲染阅读器同步提示条，也不展示版本历史 / 更新到本文 / 解除或重建关联等入口。
/// 单向「导出到 Quiet」与侧栏「外部仓库」只读图库完整保留；底层同步实现与既有单测
/// 一律保持原样，日后把这里改回 `true` 即可一键恢复。
pub(crate) const QUIET_TWO_WAY_SYNC_ENABLED: bool = false;

/// 自动批注回推总闸：关闭时 `maybe_queue_quiet_notes` 立即返回，不发送 `QuietPushNotes`。
pub(crate) fn auto_note_push_enabled() -> bool {
    QUIET_TWO_WAY_SYNC_ENABLED
}

/// 回焦核对是否应当触发：只有双向同步开启、窗口从后台切回、当前阅读器有关联文章，
/// 且不在 5 秒节流内时才允许发送 `QuietSyncDoc`。
pub(crate) fn quiet_focus_sync_due(
    two_way_sync: bool,
    window_active: bool,
    was_active: bool,
    cli_missing: bool,
    has_linked_doc: bool,
    since_last_check: Option<std::time::Duration>,
) -> bool {
    if !two_way_sync || !window_active || was_active || cli_missing || !has_linked_doc {
        return false;
    }
    !matches!(
        since_last_check,
        Some(gap) if gap < std::time::Duration::from_secs(5)
    )
}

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
    /// 本次运行内「自选文件夹」导出最近选中的目录（不改核心配置格式）。
    pub(crate) last_export_folder: Option<PathBuf>,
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
            last_export_folder: None,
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

    /// 启动 / 换库自动扫描与回焦核对的总闸。
    /// 双向同步关闭时返回 `None`：不分配同步代次，调用方不得发送任何后台同步任务。
    pub(crate) fn begin_auto_sync(&mut self) -> Option<u64> {
        QUIET_TWO_WAY_SYNC_ENABLED.then(|| self.begin_sync(false))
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

    /// 统一清除单条目的运行时同步告警状态：失联标记与「有新改动」忽略记录一起清掉。
    /// 重新关联、解除关联、恢复版本与应用到本文后都必须走这里，避免提示条滞留。
    pub(crate) fn clear_item_sync_status(&mut self, id: &ItemId) {
        self.quiet_lost.remove(id);
        self.quiet_remote_dismissed.remove(id);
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
    use super::{
        auto_note_push_enabled, quiet_focus_sync_due, QuietIntegrationState,
        QUIET_TWO_WAY_SYNC_ENABLED,
    };

    #[test]
    fn two_way_sync_is_disabled_and_all_auto_triggers_stay_silent() {
        // 唯一开关默认关闭；关闭态下自动批注回推与自动扫描都不得触发。
        assert!(!QUIET_TWO_WAY_SYNC_ENABLED, "双向同步默认必须关闭");
        assert!(!auto_note_push_enabled(), "关闭态不得自动回推批注");

        let mut st = QuietIntegrationState::new();
        assert_eq!(st.begin_auto_sync(), None, "关闭态不得分配同步代次");
        assert_eq!(st.quiet_sync_gen, 0);
        assert!(st.quiet_sync_runs.is_empty());
        assert_eq!(st.quiet_manual_sync_gen, None);
    }

    #[test]
    fn focus_sync_requires_the_switch_and_all_preconditions() {
        // 开关关闭：即便窗口刚回到前台、当前文章已关联，也绝不核对。
        assert!(!quiet_focus_sync_due(false, true, false, false, true, None));
        // 开关打开且条件齐备才允许；其余前置条件与 5 秒节流保持原样。
        assert!(quiet_focus_sync_due(true, true, false, false, true, None));
        assert!(!quiet_focus_sync_due(true, false, false, false, true, None));
        assert!(!quiet_focus_sync_due(true, true, true, false, true, None));
        assert!(!quiet_focus_sync_due(true, true, false, true, true, None));
        assert!(!quiet_focus_sync_due(true, true, false, false, false, None));
        assert!(!quiet_focus_sync_due(
            true,
            true,
            false,
            false,
            true,
            Some(std::time::Duration::from_secs(1)),
        ));
        assert!(quiet_focus_sync_due(
            true,
            true,
            false,
            false,
            true,
            Some(std::time::Duration::from_secs(5)),
        ));
    }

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
