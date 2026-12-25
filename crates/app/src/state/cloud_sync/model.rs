//! 云同步界面状态模型（`CloudSyncState`）与快照/更新类型。

use std::collections::HashMap;
use std::time::Duration;

use fullfold_core::sync::{
    ConflictDetail, ConflictRecordDraft, SkippedOversize, SyncCapacity, SyncLogEntry,
    SyncProgress, SyncScope, SyncStartState, VersionEntry, VersionPreview,
};

use super::config::{CloudBackendKind, CloudConnectionConfig};
use super::format::{
    cloud_history_key_action, history_default_selection, history_restore_enabled,
    CloudHistoryFocus, CloudHistoryKeyAction,
};
use super::selfhost::{PairingCodeView, RevealedConnectionKey};
use super::status::{
    derive_status, deterministic_offset, sidebar_indicator, tick_seed, CloudFailure,
    CloudFailureKind, CloudForegroundAction, CloudSidebarIndicator, CloudStatusInput,
    CloudSyncOutcomeSummary, CloudSyncStatus, CloudSyncTrigger, CloudSyncUpdate, TestFeedback,
    BACKGROUND_TICK_MAX_MS, BACKGROUND_TICK_MIN_MS, FOREGROUND_TICK_MAX_MS, FOREGROUND_TICK_MIN_MS,
    FOREGROUND_TRIGGER_MIN_GAP_MS, LOCAL_CHANGE_DEBOUNCE_MS,
};

/// 版本正文预览加载状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionPreviewState {
    /// 正在向后台读取目标提交里的正文。
    Loading,
    /// 已取到标题与正文。
    Ready(VersionPreview),
    /// 读取失败的人话错误（可点击重试）。
    Failed(String),
}

/// 界面侧云同步状态（挂在 `AppView.cloud_sync`，M3b/M3c 直接读取）。
#[derive(Clone)]
pub struct CloudSyncState {
    /// 当前图库云同步代次（0 表示尚未绑定图库）。
    pub library_gen: u64,
    /// 当前图库 ID。
    pub library_id: Option<String>,
    pub connection: Option<CloudConnectionConfig>,
    pub status: CloudSyncStatus,
    /// 最近一次同步摘要。
    pub last_sync_summary: Option<String>,
    /// 最近一次成功同步时间。
    pub last_sync_ms: Option<i64>,
    /// 最近同步日志。
    pub recent_log: Vec<SyncLogEntry>,
    /// 待处理冲突草稿。
    pub open_conflicts: Vec<ConflictRecordDraft>,
    pub sync_videos: bool,
    pub sync_scope: SyncScope,
    pub sync_start: SyncStartState,
    pub capacity: Option<SyncCapacity>,
    /// 容量/预计上传查询是否在飞（仅界面展示，不落盘）。
    pub capacity_loading: bool,
    /// 自动同步开关。
    pub enabled: bool,
    /// 用户暂停开关。
    pub paused: bool,
    /// 任意云同步后台操作是否在飞。
    pub busy: bool,
    /// 连接测试反馈。
    pub test_feedback: Option<TestFeedback>,
    /// 是否有本地改动尚未同步成功。
    pub pending_local_change: bool,
    /// 退避截止时间（Unix 毫秒）。
    pub backoff_until: Option<i64>,
    /// 连续退避次数。
    pub backoff_attempts: u32,
    /// 最近一次失败（成功清空）。
    pub last_failure: Option<CloudFailure>,
    /// 最近一次同步结果摘要。
    pub last_outcome: Option<CloudSyncOutcomeSummary>,
    /// 当前同步的真实进度（完成后清空）。
    pub progress: Option<SyncProgress>,
    /// 最近一次同步因超限跳过的文件列表（本地原件保留）。
    pub skipped_oversize: Vec<SkippedOversize>,
    /// 版本历史（M3c 弹窗用）。
    pub history: Vec<VersionEntry>,
    /// 版本历史是否加载中。
    pub history_loading: bool,
    /// 版本历史加载错误。
    pub history_error: Option<String>,
    /// 当前读取到的冲突详情（词级差异，M3c 冲突卡用）。
    pub conflict_detail: Option<ConflictDetail>,
    /// 最近一次冲突解决结果（含撤销令牌，M3c 撤销条用）。
    pub last_conflict_resolution: Option<fullfold_core::sync::ConflictResolution>,
    /// 最近一次冲突操作（解决/撤销）的错误。
    pub last_conflict_error: Option<String>,
    /// 当前读取中的冲突详情 ID（用于丢弃旧条目回包）。
    pub conflict_detail_for: Option<String>,
    /// 冲突详情是否在飞。
    pub conflict_detail_loading: bool,
    /// 正在解决的冲突 ID（busy 时禁用三按钮）。
    pub conflict_resolving: Option<String>,
    /// 正在解决的冲突所属条目 ID（成功后绑定撤销条归属）。
    pub conflict_resolving_item: Option<String>,
    /// 当前撤销条归属的文章条目 ID。
    pub conflict_undo_item: Option<String>,
    /// 撤销请求是否在飞。
    pub conflict_undoing: bool,
    /// 冲突卡差异面板是否展开。
    pub conflict_diff_expanded: bool,
    /// 差异面板展开/收起进度（0 收起，1 展开）。
    pub conflict_diff_anim: crate::motion::Tween,
    /// 上一帧差异动画是否仍在进行（用于收尾补一帧）。
    pub conflict_diff_anim_running: bool,
    /// 冲突已解决但仍在播放收起动画的卡片详情。
    pub conflict_exit_detail: Option<ConflictDetail>,
    /// 收起动画进度（1 可见 → 0 收起）。
    pub conflict_exit_anim: crate::motion::Tween,
    /// 撤销条倒计时定时器代次。
    pub undo_tick_gen: u64,
    /// 版本历史弹窗是否打开（M3c 共享入口，设置页与阅读器共用）。
    pub history_open: bool,
    /// 当前选中的历史版本提交哈希。
    pub history_selected: Option<String>,
    /// 各提交的正文预览缓存 / 加载态。
    pub history_previews: HashMap<String, VersionPreviewState>,
    /// 历史恢复请求是否在飞。
    pub history_restoring: bool,
    /// 历史弹窗内错误人话（恢复失败等）。
    pub history_action_error: Option<String>,
    /// 历史弹窗内成功人话（恢复完成）。
    pub history_action_message: Option<String>,
    /// 历史弹窗内焦点位置（纯状态 + 手动焦点环）。
    pub history_focus: CloudHistoryFocus,
    /// 打开后下一帧把键盘焦点落到弹窗内。
    pub history_focus_pending: bool,
    /// 是否从阅读器页头打开（关闭时回焦阅读器按钮）。
    pub history_return_reader: bool,
    /// 打开弹窗时当前文章的条目目录相对路径（预览目标）。
    pub history_article_dir: Option<String>,
    /// 打开弹窗时当前文章标题（预览缺省标题）。
    pub history_article_title: Option<String>,
    /// 打开弹窗时当前文章 ID（恢复后重载）。
    pub history_article_id: Option<String>,
    /// 恢复成功并刷新历史后，落选新的当前版本。
    pub history_select_current_pending: bool,
    /// 最近一次按需下载视频结果。
    pub last_video_download: Option<(String, Result<Option<std::path::PathBuf>, String>)>,
    /// 最近一次恢复历史版本结果（提交哈希 + 摘要/错误）。
    pub last_restore_result: Option<(String, Result<String, String>)>,
    /// 同步请求是否在飞（状态机输入）。
    pub syncing: bool,
    /// 连接测试是否在飞。
    pub testing: bool,
    /// 是否处于前台（决定定时检查间隔）。
    pub foreground: bool,
    /// 定时器代次（旧计时回调失效）。
    pub timer_generation: u64,
    /// 下一次轻量检查时间（Unix 毫秒）。
    pub next_tick_at_ms: Option<i64>,
    /// 本地改动序号（每次记改动递增）。
    pub local_change_generation: u64,
    /// 最近一次派发同步时已包含的本地改动序号。
    pub last_dispatched_change_gen: u64,
    /// 上次前台触发同步时间（节流）。
    pub last_foreground_sync_ms: Option<i64>,
    /// 本次建库后是否已完成首次本地刷新。
    pub initial_refresh_done: bool,
    /// 本次建库后是否尚未完成首次全量同步（启动后首次自动同步做一次全量追赶）。
    pub initial_full_sync_pending: bool,
    /// 部署已完成、等待派发首次全量同步（连接快照尚未到达时保留，到达后派发一次）。
    pub deployment_sync_pending: bool,
    /// 本次部署是否已认领过首次全量同步（重复完成回包不重复派发）。
    pub deployment_sync_claimed: bool,
    /// 本地改动防抖令牌（旧防抖回调失效）。
    pub local_change_debounce_token: u64,
    /// 定时错峰轮换序号。
    pub timer_epoch: u64,
    /// 最近一次自部署健康检查结果（仅内存展示）。
    pub selfhost_health: Option<fullfold_core::sync::HealthInfo>,
    /// 最近一次自部署操作的人话错误（仅内存）。
    pub selfhost_error: Option<String>,
    /// 当前自部署连接密钥的脱敏尾号摘要（如 `qk_••••1a2b`，永不含明文）。
    pub key_hint: Option<String>,
    /// 最近一次生成的一次性配对码（仅内存展示，Debug 脱敏）。
    pub pairing_code: Option<PairingCodeView>,
    /// 显式「显示连接密钥」后的明文（仅内存、Debug 脱敏；任意快照刷新即清除）。
    pub revealed_connection_key: Option<RevealedConnectionKey>,
}

impl std::fmt::Debug for CloudSyncState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudSyncState")
            .field("library_gen", &self.library_gen)
            .field("library_id", &self.library_id)
            .field("connection", &self.connection)
            .field("status", &self.status)
            .field("enabled", &self.enabled)
            .field("paused", &self.paused)
            .field("busy", &self.busy)
            .field("history_open", &self.history_open)
            .field("history_loading", &self.history_loading)
            .field("pairing_code", &self.pairing_code)
            .field("revealed_connection_key", &self.revealed_connection_key)
            .finish_non_exhaustive()
    }
}

impl Default for CloudSyncState {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudSyncState {
    /// 构造未绑定图库的空状态。
    pub fn new() -> Self {
        Self {
            library_gen: 0,
            library_id: None,
            connection: None,
            status: CloudSyncStatus::Disabled,
            last_sync_summary: None,
            last_sync_ms: None,
            recent_log: Vec::new(),
            open_conflicts: Vec::new(),
            sync_videos: false,
            sync_scope: SyncScope::default(),
            sync_start: SyncStartState::NotStarted,
            capacity: None,
            capacity_loading: false,
            enabled: true,
            paused: false,
            busy: false,
            test_feedback: None,
            pending_local_change: false,
            backoff_until: None,
            backoff_attempts: 0,
            last_failure: None,
            last_outcome: None,
            progress: None,
            skipped_oversize: Vec::new(),
            history: Vec::new(),
            history_loading: false,
            history_error: None,
            conflict_detail: None,
            last_conflict_resolution: None,
            last_conflict_error: None,
            conflict_detail_for: None,
            conflict_detail_loading: false,
            conflict_resolving: None,
            conflict_resolving_item: None,
            conflict_undo_item: None,
            conflict_undoing: false,
            conflict_diff_expanded: false,
            conflict_diff_anim: crate::motion::Tween::new(0.0),
            conflict_diff_anim_running: false,
            conflict_exit_detail: None,
            conflict_exit_anim: crate::motion::Tween::new(1.0),
            undo_tick_gen: 0,
            history_open: false,
            history_selected: None,
            history_previews: HashMap::new(),
            history_restoring: false,
            history_action_error: None,
            history_action_message: None,
            history_focus: CloudHistoryFocus::Close,
            history_focus_pending: false,
            history_return_reader: false,
            history_article_dir: None,
            history_article_title: None,
            history_article_id: None,
            history_select_current_pending: false,
            last_video_download: None,
            last_restore_result: None,
            syncing: false,
            testing: false,
            foreground: true,
            timer_generation: 0,
            next_tick_at_ms: None,
            local_change_generation: 0,
            last_dispatched_change_gen: 0,
            last_foreground_sync_ms: None,
            initial_refresh_done: false,
            initial_full_sync_pending: true,
            deployment_sync_pending: false,
            deployment_sync_claimed: false,
            local_change_debounce_token: 0,
            timer_epoch: 0,
            selfhost_health: None,
            selfhost_error: None,
            key_hint: None,
            pairing_code: None,
            revealed_connection_key: None,
        }
    }

    /// 换库/打开图库时重置：代次递增，旧回包与旧计时/防抖回调一律失效。
    pub fn reset_for_library(&mut self, library_id: Option<String>) {
        let next_gen = self.library_gen.wrapping_add(1).max(1);
        let foreground = self.foreground;
        let timer_generation = self.timer_generation.wrapping_add(1).max(1);
        let local_change_generation = self.local_change_generation.wrapping_add(1).max(1);
        let local_change_debounce_token = self.local_change_debounce_token.wrapping_add(1).max(1);
        *self = Self::new();
        self.library_gen = next_gen;
        self.library_id = library_id;
        self.foreground = foreground;
        self.timer_epoch = next_gen;
        self.timer_generation = timer_generation;
        self.local_change_generation = local_change_generation;
        self.local_change_debounce_token = local_change_debounce_token;
        self.last_dispatched_change_gen = 0;
        self.recompute_status();
    }

    /// 回包/任务是否属于当前库代次。
    pub fn is_current_library(&self, library_gen: u64) -> bool {
        self.library_gen != 0 && library_gen == self.library_gen
    }

    /// 是否已保存连接。
    pub fn connected(&self) -> bool {
        self.connection.is_some()
    }

    /// 退避是否尚未到期。
    pub fn backoff_active(&self, now_ms: i64) -> bool {
        self.backoff_until.is_some_and(|until| now_ms < until)
    }

    pub fn scope_started(&self) -> bool { self.sync_start.is_started() && self.sync_scope.any_selected() }

    /// 是否允许自动发起网络同步。
    pub fn can_auto_request(&self, now_ms: i64) -> bool {
        self.connected()
            && self.enabled
            && self.scope_started()
            && !self.paused
            && !self.syncing
            && self.last_failure.as_ref().is_none_or(|failure| {
                matches!(
                    failure.kind,
                    CloudFailureKind::Transient | CloudFailureKind::Cancelled
                )
            })
            && !self.backoff_active(now_ms)
    }

    /// 是否允许手动立即同步（连接、启用、未暂停、未在同步；手动忽略退避）。
    pub fn can_manual_sync(&self) -> bool {
        self.connected()
            && self.enabled
            && self.scope_started()
            && !self.paused
            && !self.syncing
    }

    /// 定时检查是否应继续运行。
    pub fn timer_eligible(&self) -> bool {
        self.connected()
            && self.enabled
            && self.scope_started()
            && !self.paused
            && self.last_failure.as_ref().is_none_or(|failure| {
                matches!(
                    failure.kind,
                    CloudFailureKind::Transient | CloudFailureKind::Cancelled
                )
            })
    }

    /// 重新计算展示状态与 `busy`。
    pub fn recompute_status(&mut self) {
        self.busy = self.syncing || self.testing || self.history_loading;
        self.status = derive_status(&CloudStatusInput {
            connected: self.connected(),
            enabled: self.enabled && (self.scope_started() || self.last_failure.is_some()),
            paused: self.paused,
            syncing: self.syncing,
            open_conflicts: self.open_conflicts.len(),
            pending_local_change: self.pending_local_change,
            skipped_oversize: self.skipped_oversize.len(),
            last_failure: self.last_failure.as_ref(),
        });
    }

    /// 应用后台快照；代次不匹配返回 `false` 并忽略。
    pub fn apply_update(&mut self, update: CloudSyncUpdate, _now_ms: i64) -> bool {
        let snapshot = update.snapshot;
        if !self.is_current_library(snapshot.library_gen) {
            return false;
        }
        let previous_connection_id = self.connection.as_ref().map(|c| c.id().to_string());
        let previous_key_hint = self.key_hint.clone();
        self.library_id = Some(snapshot.library_id);
        self.connection = snapshot.connection;
        self.key_hint = snapshot.key_hint;
        // 显式揭示的连接密钥只在连接身份/密钥摘要变化或断开时清除；普通刷新快照
        // （前台回焦、定时轻量检查）不得把用户正在查看的明文秒清。
        let connection_changed =
            self.connection.as_ref().map(|c| c.id().to_string()) != previous_connection_id;
        if connection_changed || self.key_hint != previous_key_hint || self.connection.is_none() {
            self.revealed_connection_key = None;
        }
        if self
            .connection
            .as_ref()
            .is_none_or(|connection| connection.kind() != CloudBackendKind::SelfHosted)
        {
            self.pairing_code = None;
        }
        self.enabled = snapshot.enabled;
        self.paused = snapshot.paused;
        // 选择页未开始阶段的乐观勾选不被入口 Refresh/自动轻量快照的旧勾选覆盖；
        // 保存/稍后/开始/断开等显式快照仍以底层为准。
        let preserve_local_scope = !connection_changed
            && !self.sync_start.is_started()
            && !snapshot.sync_start.is_started()
            && matches!(update.trigger, CloudSyncTrigger::Refresh | CloudSyncTrigger::AutoSync);
        if !preserve_local_scope {
            self.sync_scope = snapshot.sync_scope;
        }
        self.sync_start = snapshot.sync_start;
        self.sync_videos = self.sync_scope.videos;
        self.last_sync_ms = snapshot.last_sync_ms;
        self.last_sync_summary = snapshot.last_sync_summary;
        self.recent_log = snapshot.recent_log;
        self.open_conflicts = snapshot.open_conflicts;
        self.skipped_oversize = snapshot.skipped_oversize;
        let cancelled_failure = snapshot
            .last_failure
            .as_ref()
            .is_some_and(|failure| failure.kind == CloudFailureKind::Cancelled);
        self.last_failure = snapshot
            .last_failure
            .filter(|failure| failure.kind != CloudFailureKind::Cancelled);
        if cancelled_failure {
            self.backoff_until = None;
            self.backoff_attempts = 0;
        } else {
            self.backoff_until = snapshot.backoff_until_ms;
            self.backoff_attempts = snapshot.backoff_attempts;
        }
        // `syncing` 只由派发入口与同步收尾触发维护，普通刷新快照不覆盖在飞标记。
        let _ = snapshot.syncing;
        self.next_tick_at_ms = None;
        let success_sync = update.outcome.is_some() && self.last_failure.is_none();
        if let Some(outcome) = update.outcome {
            self.last_outcome = Some(outcome);
        }
        match update.trigger {
            CloudSyncTrigger::ManualSync
            | CloudSyncTrigger::AutoSync
            | CloudSyncTrigger::SaveConnection
            | CloudSyncTrigger::SetOptions
            | CloudSyncTrigger::Disconnect
            | CloudSyncTrigger::ResolveConflict
            | CloudSyncTrigger::RestoreVersion => {
                self.syncing = false;
                self.progress = None;
            }
            CloudSyncTrigger::Refresh
            | CloudSyncTrigger::Conflicts
            | CloudSyncTrigger::UndoResolution => {}
        }
        if self.paused || !self.connected() {
            self.progress = None;
        }
        if update.trigger == CloudSyncTrigger::Refresh {
            self.initial_refresh_done = true;
        }
        if success_sync {
            self.initial_full_sync_pending = false;
            if self.last_dispatched_change_gen == self.local_change_generation {
                self.pending_local_change = false;
            }
        }
        if self.connection.is_none() {
            self.pending_local_change = false;
            self.backoff_until = None;
            self.backoff_attempts = 0;
        }
        self.recompute_status();
        true
    }

    /// 标记一次同步请求已派发（进入 Syncing；手动重置退避）。
    pub fn mark_sync_started(&mut self, library_gen: u64, manual: bool) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.syncing = true;
        self.progress = None;
        self.last_dispatched_change_gen = self.local_change_generation;
        if manual {
            self.backoff_until = None;
        }
        self.recompute_status();
        true
    }

    /// 新一轮部署开始：清除上一轮部署的首次同步认领标记。
    pub fn note_deploy_started(&mut self) {
        self.deployment_sync_pending = false;
        self.deployment_sync_claimed = false;
    }

    /// 部署成功完成（连接即将或已经落盘）：待派发一次首次全量同步。
    /// 同一轮部署的重复完成回包不重新置位。
    pub fn note_deploy_finished(&mut self) {
        if !self.deployment_sync_claimed {
            self.deployment_sync_pending = true;
        }
    }

    /// 是否存在待派发的部署后首次全量同步。
    pub fn has_pending_deploy_sync(&self) -> bool {
        self.deployment_sync_pending
    }

    /// 尝试认领部署后的首次全量同步：
    /// - 库代次不匹配或没有待派发任务 → false；
    /// - 连接快照尚未到达 → 保留待派发并返回 false（快照到达后再派发）；
    /// - 已关闭/暂停/已有同步在飞 → 不派发并清除待派发（尊重用户开关与串行队列）；
    /// - 认领成功 → 标记 `syncing` 并重置失败退避，返回 true（调用方派发 `force_full`）。
    pub fn try_claim_deploy_full_sync(&mut self, library_gen: u64) -> bool {
        if !self.is_current_library(library_gen) || !self.deployment_sync_pending {
            return false;
        }
        if !self.connected() || !self.scope_started() {
            return false;
        }
        self.deployment_sync_pending = false;
        self.deployment_sync_claimed = true;
        if !self.enabled || self.paused || self.syncing {
            return false;
        }
        self.last_failure = None;
        self.backoff_until = None;
        self.backoff_attempts = 0;
        self.initial_full_sync_pending = true;
        self.mark_sync_started(library_gen, true)
    }

    /// 标记开始连接测试。
    pub fn mark_test_started(&mut self, library_gen: u64) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.testing = true;
        self.test_feedback = None;
        self.recompute_status();
        true
    }

    /// 应用连接测试结果。
    pub fn apply_test_result(
        &mut self,
        library_gen: u64,
        result: Result<String, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.testing = false;
        self.test_feedback = Some(match result {
            Ok(message) => TestFeedback { ok: true, message },
            Err(message) => TestFeedback { ok: false, message },
        });
        self.recompute_status();
        true
    }

    /// 标记开始加载版本历史。
    pub fn mark_history_started(&mut self, library_gen: u64) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.history_loading = true;
        self.history_error = None;
        self.recompute_status();
        true
    }

    /// 应用版本历史结果，并清理不再存在的预览缓存。
    pub fn apply_history(
        &mut self,
        library_gen: u64,
        result: Result<Vec<VersionEntry>, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.history_loading = false;
        match result {
            Ok(entries) => {
                let live: std::collections::HashSet<&str> =
                    entries.iter().map(|entry| entry.commit.as_str()).collect();
                self.history_previews
                    .retain(|commit, _| live.contains(commit.as_str()));
                if self
                    .history_selected
                    .as_deref()
                    .is_some_and(|commit| !live.contains(commit))
                {
                    self.history_selected = None;
                }
                self.history = entries;
                self.history_error = None;
            }
            Err(message) => {
                self.history_error = Some(message);
            }
        }
        self.recompute_status();
        true
    }

    /// 应用按需下载视频结果。
    pub fn apply_video_download(
        &mut self,
        library_gen: u64,
        item_id: String,
        result: Result<Option<std::path::PathBuf>, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.last_video_download = Some((item_id, result));
        true
    }

    /// 记录一次本地数据变更：更新待同步标记；返回是否应立即安排防抖同步。
    pub fn note_local_change(&mut self) -> bool {
        if !self.connected() || !self.enabled || !self.scope_started() {
            return false;
        }
        self.pending_local_change = true;
        self.local_change_generation = self.local_change_generation.wrapping_add(1).max(1);
        self.next_tick_at_ms = None;
        self.recompute_status();
        !self.paused
    }

    /// 防抖到期：本次改动仍是最新、仍待同步且允许自动请求时才放行。
    pub fn should_flush_local_change(&self, generation: u64, now_ms: i64) -> bool {
        generation == self.local_change_generation
            && self.pending_local_change
            && self.can_auto_request(now_ms)
    }

    /// 生成新的本地改动防抖令牌（旧回调凭令牌失效）。
    pub fn next_debounce_token(&mut self) -> u64 {
        self.local_change_debounce_token = self.local_change_debounce_token.wrapping_add(1).max(1);
        self.local_change_debounce_token
    }

    /// 防抖令牌是否仍有效。
    pub fn debounce_token_matches(&self, token: u64) -> bool {
        self.local_change_debounce_token == token
    }

    /// 同步收尾后是否需要安排后续同步，以及延迟多久：
    /// - 成功后仍存在未被本次派发覆盖的本地改动 → 短防抖（约 1.5 秒）立即补同步；
    /// - 可重试失败且仍有待同步改动 → 等退避到期后再试（不早于短防抖）；
    /// - 不可重试失败保持 pending，不自动打网络。
    pub fn followup_delay_ms(&self, now_ms: i64) -> Option<u64> {
        if !self.connected()
            || !self.enabled
            || !self.scope_started()
            || self.paused
            || self.syncing
            || !self.pending_local_change
        {
            return None;
        }
        match &self.last_failure {
            None => {
                if self.local_change_generation > self.last_dispatched_change_gen {
                    Some(LOCAL_CHANGE_DEBOUNCE_MS)
                } else {
                    None
                }
            }
            Some(failure) if failure.retryable => {
                let remaining = self
                    .backoff_until
                    .map(|until| until.saturating_sub(now_ms))
                    .unwrap_or(LOCAL_CHANGE_DEBOUNCE_MS as i64);
                Some(remaining.max(LOCAL_CHANGE_DEBOUNCE_MS as i64) as u64)
            }
            Some(_) => None,
        }
    }

    /// 更新前台状态并在变化时重置定时计划。
    pub fn set_foreground(&mut self, foreground: bool) {
        if self.foreground != foreground {
            self.foreground = foreground;
            self.next_tick_at_ms = None;
        }
    }

    /// 回前台/应用激活：返回应立即执行的动作；网络类失败会清退避并立即补同步。
    pub fn take_foreground_action(&mut self, now_ms: i64) -> Option<CloudForegroundAction> {
        self.set_foreground(true);
        if !self.connected()
            || !self.enabled
            || !self.scope_started()
            || self.paused
            || self.syncing
        {
            return None;
        }
        if self
            .last_failure
            .as_ref()
            .is_some_and(|failure| failure.kind == CloudFailureKind::Transient)
        {
            self.backoff_until = None;
            self.last_foreground_sync_ms = Some(now_ms);
            return Some(CloudForegroundAction::RetryNow);
        }
        if self
            .last_failure
            .as_ref()
            .is_some_and(|failure| failure.kind != CloudFailureKind::Cancelled)
        {
            return None;
        }
        self.last_failure = None;
        let gap_ok = self
            .last_foreground_sync_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= FOREGROUND_TRIGGER_MIN_GAP_MS);
        if gap_ok && !self.backoff_active(now_ms) {
            self.last_foreground_sync_ms = Some(now_ms);
            Some(CloudForegroundAction::SyncNow)
        } else {
            None
        }
    }

    /// 定时轻量检查：返回下一次等待时长；不满足条件返回 `None`（停止定时）。
    pub fn next_tick_delay_ms(&mut self, now_ms: i64) -> Option<u64> {
        if !self.timer_eligible() {
            self.next_tick_at_ms = None;
            return None;
        }
        let due = match self.next_tick_at_ms {
            Some(due) => due,
            None => {
                let seed = tick_seed(self.library_id.as_deref().unwrap_or(""), self.timer_epoch);
                let interval = if self.foreground {
                    deterministic_offset(seed, FOREGROUND_TICK_MIN_MS, FOREGROUND_TICK_MAX_MS)
                } else {
                    deterministic_offset(seed, BACKGROUND_TICK_MIN_MS, BACKGROUND_TICK_MAX_MS)
                };
                let due = now_ms.saturating_add(interval as i64);
                self.next_tick_at_ms = Some(due);
                due
            }
        };
        Some((due - now_ms).max(1_000) as u64)
    }

    /// 定时器触发：到期且允许自动同步返回 `true` 并清空计划。
    pub fn tick_due(&mut self, now_ms: i64) -> bool {
        let Some(due) = self.next_tick_at_ms else {
            return false;
        };
        if now_ms < due {
            return false;
        }
        self.next_tick_at_ms = None;
        self.can_auto_request(now_ms)
    }

    /// 定时器到期但不发送网络请求时，仍推进下一次检查时间。
    pub fn timer_generation_bump(&mut self) -> u64 {
        self.timer_generation = self.timer_generation.wrapping_add(1).max(1);
        self.timer_generation
    }

    /// 退出/关闭时停止定时检查（使旧回调失效）。
    pub fn stop_timers(&mut self) {
        self.timer_generation = self.timer_generation.wrapping_add(1).max(1);
        self.next_tick_at_ms = None;
    }

    /// M3b 用：当前状态的侧栏状态点数据。
    pub fn sidebar_indicator(&self) -> CloudSidebarIndicator {
        sidebar_indicator(&self.status)
    }

    /// 供测试/界面读取的退避剩余时长。
    pub fn backoff_remaining(&self, now_ms: i64) -> Option<Duration> {
        self.backoff_until
            .map(|until| until.saturating_sub(now_ms))
            .filter(|ms| *ms > 0)
            .map(|ms| Duration::from_millis(ms as u64))
    }
}
