//! 云同步界面态与会话凭据状态（从 `cloud_sync.rs` 拆出保持单文件体量红线）。

use std::collections::VecDeque;
use std::path::PathBuf;

use fullfold_core::{
    CloudSyncAction, CloudSyncConflict, CloudSyncLocalSummary, CloudSyncMergePreview,
    CloudSyncMergeProgress, CloudSyncMergeResult, CloudSyncPendingList,
    CloudSyncProvider, CloudSyncStatus, CloudSyncSummary, CloudSyncTarget,
    CloudSyncTargetInspection, ItemId,
};
use gpui_kit::Entity;
use gpui_kit::component::input::{InputState, TextareaState};

use crate::state::cloud_credentials::CredentialLink;
use super::{
    CloudSyncErrorCategory, CloudSyncPage, CloudSyncPrefs, CloudSyncRetryInfo, CloudSyncSyncMode,
    CloudSyncProgressView, DEFAULT_CLOUD_PREFIX, PendingCloudMergeReady, plan_sync_mode,
    webdav_form_directory,
};

/// 输入框实体（懒创建；销毁与图库无关，凭据不落盘）。
#[derive(Clone)]
pub struct CloudSyncInputs {
    pub endpoint: Entity<InputState>,
    pub bucket: Entity<InputState>,
    pub region: Entity<InputState>,
    pub prefix: Entity<InputState>,
    pub username: Entity<InputState>,
    pub secret: Entity<InputState>,
    pub session_token: Entity<InputState>,
}

#[derive(Clone, Default)]
pub struct CloudSyncTestUi {
    pub pending: bool,
    pub request_id: u64,
    pub result: Option<Result<(), String>>,
}

#[derive(Clone, Default)]
pub struct CloudSyncRunUi {
    pub pending: bool,
    pub request_id: u64,
    pub auto: bool,
    pub action: Option<CloudSyncAction>,
    pub(crate) progress: Option<CloudSyncProgressView>,
    pub(crate) clock_scheduled: bool,
    pub error: Option<String>,
    pub retry: Option<CloudSyncRetryInfo>,
    pub last_summary: Option<CloudSyncSummary>,
    pub remaining_batches: usize,
    pub remaining_recovery: usize,
}

/// 安全存储队列操作类型（界面按类型展示进度；实际载荷不实现 Debug 输出）。
#[derive(Clone)]
pub enum CloudCredentialAction {
    Read {
        key: String,
        link: CredentialLink,
    },
    Write {
        key: String,
        link: CredentialLink,
        target: CloudSyncTarget,
    },
    Delete {
        key: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudCredentialKind {
    Read,
    Write,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudCredentialReason {
    Restore,
    Save,
    ToggleOff,
    Disconnect,
    CleanupInvalid,
}

/// 串行执行的一条系统安全存储任务：写/删严格按入队顺序完成，避免稍晚完成的写覆盖删除。
#[derive(Clone)]
pub struct CloudCredentialTask {
    pub id: u64,
    pub generation: u64,
    pub library_stamp: String,
    pub profile_key: String,
    pub reason: CloudCredentialReason,
    pub action: CloudCredentialAction,
}

impl CloudCredentialTask {
    pub fn kind(&self) -> CloudCredentialKind {
        match self.action {
            CloudCredentialAction::Read { .. } => CloudCredentialKind::Read,
            CloudCredentialAction::Write { .. } => CloudCredentialKind::Write,
            CloudCredentialAction::Delete { .. } => CloudCredentialKind::Delete,
        }
    }
}

/// 正文冲突副本的安全只读查看态（保留原文，不启动外部程序）。
#[derive(Default)]
pub struct CloudConflictBodyUi {
    pub request_id: u64,
    pub loading_id: Option<String>,
    pub loaded_id: Option<String>,
    pub error: Option<String>,
    pub text: Option<String>,
    pub input: Option<Entity<TextareaState>>,
}

impl CloudConflictBodyUi {
    pub fn reset(&mut self) {
        self.request_id = self.request_id.wrapping_add(1);
        self.loading_id = None;
        self.loaded_id = None;
        self.error = None;
        self.text = None;
        if let Some(input) = &self.input {
            // 清理由界面层在持有 window 时处理；这里仅断开显示，文本不留在状态里。
            let _ = input;
        }
    }
}

pub struct CloudSyncState {
    pub provider: CloudSyncProvider,
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub prefix: String,
    pub username: String,
    pub secret: String,
    pub session_token: String,
    pub inputs: Option<CloudSyncInputs>,
    pub profile: Option<CloudSyncPrefs>,
    pub profile_key: Option<String>,
    /// 仅在本次应用会话内保留的凭据目标；测试连接成功也不会设置它。
    pub active_target: Option<CloudSyncTarget>,
    pub status: CloudSyncStatus,
    pub status_loaded: bool,
    pub status_pending: bool,
    pub status_request_id: u64,
    pub test: CloudSyncTestUi,
    pub run: CloudSyncRunUi,
    /// 当前运行所带的目标（仅内存；成功后用于建立活动连接）。
    pub run_target: Option<CloudSyncTarget>,
    pub confirm_action: Option<CloudSyncAction>,
    pub confirm_disconnect: bool,
    pub page: CloudSyncPage,
    pub presets_open: bool,
    pub scope_open: bool,
    pub show_secret: bool,
    pub inspect_pending: bool,
    pub inspect_request_id: u64,
    pub inspection: Option<CloudSyncTargetInspection>,
    pub local_summary: Option<CloudSyncLocalSummary>,
    /// 本机图库摘要扫描请求序号（丢弃过期回包）。
    pub local_summary_request_id: u64,
    pub inspect_error: Option<String>,
    pub inspected_target: Option<CloudSyncTarget>,
    pub confirm_create: bool,
    pub confirm_join: bool,
    pub confirm_change_account: bool,
    pub confirm_disable_secure: bool,
    pub manage_open: bool,
    pub reconnect_mode: bool,
    pub reconnect_confirm_secure: bool,
    pub reconnecting: bool,
    pub awaiting_sync_choice: bool,
    pub sync_choice_is_merge: bool,
    pub merge_dest_root: Option<PathBuf>,
    pub merge_dest_name: String,
    pub merge_target: Option<CloudSyncTarget>,
    pub merge_preview_request_id: u64,
    pub merge_preview_pending: bool,
    pub merge_preview: Option<CloudSyncMergePreview>,
    pub merge_progress: Option<CloudSyncMergeProgress>,
    pub merge_apply_pending: bool,
    pub merge_error: Option<String>,
    pub merge_result: Option<CloudSyncMergeResult>,
    pub pending_merge_ready: Option<PendingCloudMergeReady>,
    pub pending_list: CloudSyncPendingList,
    pub pending_list_pending: bool,
    pub pending_list_request_id: u64,
    pub pending_list_error: Option<String>,
    pub pending_expanded: bool,
    pub conflicts: Vec<CloudSyncConflict>,
    pub conflicts_error: Option<String>,
    pub conflicts_loaded: bool,
    pub conflicts_pending: bool,
    pub conflicts_request_id: u64,
    pub conflicts_request_seq: u64,
    pub resolve_pending: Option<ItemId>,
    pub resolve_request_id: u64,
    /// 安全存储串行队列与代次校验状态。
    pub credential_queue: VecDeque<CloudCredentialTask>,
    pub credential_in_flight: Option<(u64, CloudCredentialKind)>,
    pub credential_generation: u64,
    pub credential_next_id: u64,
    pub credential_restoring: bool,
    /// 本次库加载是否已尝试过从安全存储恢复，避免失败后重复无效读取。
    pub credential_restore_attempted: bool,
    pub credential_saving: bool,
    pub credential_deleting: bool,
    pub credential_notice: Option<String>,
    pub credential_error: Option<String>,
    pub conflict_body: CloudConflictBodyUi,
}

impl Default for CloudSyncState {
    fn default() -> Self {
        Self {
            provider: CloudSyncProvider::WebDav,
            endpoint: String::new(),
            bucket: String::new(),
            region: String::new(),
            prefix: DEFAULT_CLOUD_PREFIX.to_string(),
            username: String::new(),
            secret: String::new(),
            session_token: String::new(),
            inputs: None,
            profile: None,
            profile_key: None,
            active_target: None,
            status: CloudSyncStatus::default(),
            status_loaded: false,
            status_pending: false,
            status_request_id: 0,
            test: CloudSyncTestUi::default(),
            run: CloudSyncRunUi::default(),
            run_target: None,
            confirm_action: None,
            confirm_disconnect: false,
            page: CloudSyncPage::Home,
            presets_open: false,
            scope_open: false,
            show_secret: false,
            inspect_pending: false,
            inspect_request_id: 0,
            inspection: None,
            local_summary: None,
            local_summary_request_id: 0,
            inspect_error: None,
            inspected_target: None,
            confirm_create: false,
            confirm_join: false,
            confirm_change_account: false,
            confirm_disable_secure: false,
            manage_open: false,
            reconnect_mode: false,
            reconnect_confirm_secure: false,
            reconnecting: false,
            awaiting_sync_choice: false,
            sync_choice_is_merge: false,
            merge_dest_root: None,
            merge_dest_name: String::new(),
            merge_target: None,
            merge_preview_request_id: 0,
            merge_preview_pending: false,
            merge_preview: None,
            merge_progress: None,
            merge_apply_pending: false,
            merge_error: None,
            merge_result: None,
            pending_merge_ready: None,
            pending_list: CloudSyncPendingList::default(),
            pending_list_pending: false,
            pending_list_request_id: 0,
            pending_list_error: None,
            pending_expanded: false,
            conflicts: Vec::new(),
            conflicts_error: None,
            conflicts_loaded: false,
            conflicts_pending: false,
            conflicts_request_id: 0,
            conflicts_request_seq: 0,
            resolve_pending: None,
            resolve_request_id: 0,
            credential_queue: VecDeque::new(),
            credential_in_flight: None,
            credential_generation: 0,
            credential_next_id: 0,
            credential_restoring: false,
            credential_restore_attempted: false,
            credential_saving: false,
            credential_deleting: false,
            credential_notice: None,
            credential_error: None,
            conflict_body: CloudConflictBodyUi::default(),
        }
    }
}

impl CloudSyncState {
    /// 过期写入的删除清理必须排在同键后续有效写入之前，避免误删刚保存的新凭据；
    /// 若队列里没有同键后续写入则按原顺序追加，确保关闭/断开/切库时旧记录仍会清理。
    pub fn queue_stale_write_cleanup(&mut self, key: String, library_stamp: String) -> u64 {
        self.credential_next_id = self.credential_next_id.wrapping_add(1);
        let id = self.credential_next_id;
        let task = CloudCredentialTask {
            id,
            generation: self.credential_generation,
            library_stamp,
            profile_key: String::new(),
            reason: CloudCredentialReason::CleanupInvalid,
            action: CloudCredentialAction::Delete { key: key.clone() },
        };
        let before_write = self.credential_queue.iter().position(|queued| {
            matches!(
                &queued.action,
                CloudCredentialAction::Write { key: pending, .. } if pending == &key
            )
        });
        match before_write {
            Some(index) => {
                self.credential_queue.insert(index, task);
            }
            None => self.credential_queue.push_back(task),
        }
        self.credential_deleting = true;
        id
    }

    /// 写/删是否仍在队列或执行中，由真实队列推导，避免旧代次删除回执让进度标志卡死。
    pub fn refresh_credential_busy_flags(&mut self) {
        let in_flight = self.credential_in_flight.map(|(_, kind)| kind);
        let has_write = in_flight == Some(CloudCredentialKind::Write)
            || self
                .credential_queue
                .iter()
                .any(|task| task.kind() == CloudCredentialKind::Write);
        let has_delete = in_flight == Some(CloudCredentialKind::Delete)
            || self
                .credential_queue
                .iter()
                .any(|task| task.kind() == CloudCredentialKind::Delete);
        if !has_write {
            self.credential_saving = false;
        }
        if !has_delete {
            self.credential_deleting = false;
        }
    }

    /// 作废当前界面的所有安全存储回执（保留已入队的写/删任务，由队列保证先后顺序）。
    fn invalidate_credentials(&mut self) {
        self.credential_generation = self.credential_generation.wrapping_add(1);
        self.credential_restoring = false;
        self.credential_saving = false;
        self.credential_deleting = false;
        self.credential_notice = None;
        self.credential_error = None;
        self.conflict_body.reset();
    }

    pub fn reset_for_library(&mut self) {
        self.invalidate_credentials();
        self.active_target = None;
        self.profile = None;
        self.profile_key = None;
        self.provider = CloudSyncProvider::WebDav;
        self.endpoint.clear();
        self.bucket.clear();
        self.region.clear();
        self.prefix = DEFAULT_CLOUD_PREFIX.to_string();
        self.username.clear();
        self.secret.clear();
        self.session_token.clear();
        self.status = CloudSyncStatus::default();
        self.status_loaded = false;
        self.status_pending = false;
        self.status_request_id = self.status_request_id.wrapping_add(1);
        self.test = CloudSyncTestUi {
            request_id: self.test.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.run = CloudSyncRunUi {
            request_id: self.run.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.run_target = None;
        self.confirm_action = None;
        self.confirm_disconnect = false;
        self.page = CloudSyncPage::Home;
        self.presets_open = false;
        self.scope_open = false;
        self.show_secret = false;
        self.inspect_pending = false;
        self.inspect_request_id = self.inspect_request_id.wrapping_add(1);
        self.inspection = None;
        self.local_summary = None;
        self.local_summary_request_id = self.local_summary_request_id.wrapping_add(1);
        self.inspect_error = None;
        self.inspected_target = None;
        self.credential_restore_attempted = false;
        self.confirm_create = false;
        self.confirm_join = false;
        self.confirm_change_account = false;
        self.confirm_disable_secure = false;
        self.manage_open = false;
        self.reconnect_mode = false;
        self.reconnect_confirm_secure = false;
        self.reconnecting = false;
        self.awaiting_sync_choice = false;
        self.sync_choice_is_merge = false;
        self.merge_dest_root = None;
        self.merge_dest_name.clear();
        self.merge_target = None;
        self.merge_preview_request_id = self.merge_preview_request_id.wrapping_add(1);
        self.merge_preview_pending = false;
        self.merge_preview = None;
        self.merge_progress = None;
        self.merge_apply_pending = false;
        self.merge_error = None;
        self.merge_result = None;
        self.pending_merge_ready = None;
        self.pending_list = CloudSyncPendingList::default();
        self.pending_list_pending = false;
        self.pending_list_request_id = self.pending_list_request_id.wrapping_add(1);
        self.pending_list_error = None;
        self.pending_expanded = false;
        self.conflicts.clear();
        self.conflicts_error = None;
        self.conflicts_loaded = false;
        self.conflicts_pending = false;
        self.conflicts_request_id = self.conflicts_request_id.wrapping_add(1);
        self.resolve_pending = None;
        self.resolve_request_id = self.resolve_request_id.wrapping_add(1);
    }

    pub fn apply_loaded_profile(&mut self, key: String, profile: Option<CloudSyncPrefs>) {
        self.reset_for_library();
        self.profile_key = Some(key);
        if let Some(profile) = profile {
            self.provider = profile.provider;
            self.endpoint = profile.endpoint.clone();
            self.bucket = profile.bucket.clone();
            self.region = profile.region.clone();
            self.prefix = profile.prefix.clone();
            self.profile = Some(profile);
            self.page = CloudSyncPage::Connected;
        } else {
            self.page = CloudSyncPage::Home;
        }
    }

    pub fn is_connected(&self) -> bool {
        self.profile.is_some() && self.active_target.is_some()
    }

    /// 加入远端图库后图库 ID 变化：把会话内偏好键迁到新身份，凭据仍只留内存。
    pub fn rekey_profile(&mut self, new_key: String) {
        self.profile_key = Some(new_key);
    }

    /// 断开后同会话重连不会重新加载偏好，连接成功时补回当前图库偏好键。
    pub fn ensure_profile_key(&mut self, key: String) {
        if self.profile_key.is_none() {
            self.profile_key = Some(key);
        }
    }

    /// 用户已确认连接且当前图库可同步时，才允许选择系统安全保存。
    pub fn can_use_secure_store(
        &self,
        is_fake: bool,
        has_library: bool,
        quiet_gallery: bool,
    ) -> bool {
        !is_fake && has_library && !quiet_gallery && self.is_connected()
    }

    pub fn mark_connected(&mut self, target: CloudSyncTarget) {
        let mut prefs = self.profile.clone().unwrap_or_default();
        prefs.apply_target_nonsecret(&target);
        self.provider = prefs.provider;
        self.endpoint = prefs.endpoint.clone();
        self.bucket = prefs.bucket.clone();
        self.region = prefs.region.clone();
        self.prefix = prefs.prefix.clone();
        self.profile = Some(prefs);
        self.active_target = Some(target);
        self.confirm_action = None;
        self.confirm_create = false;
        self.confirm_join = false;
        self.reconnect_mode = false;
        self.reconnect_confirm_secure = false;
        self.awaiting_sync_choice = false;
        self.page = CloudSyncPage::Connected;
    }

    /// 显式重新填写凭据/重连成功时才清除旧的持久错误，普通同步成功不调用。
    pub fn mark_connected_after_reauth(&mut self, target: CloudSyncTarget) {
        if let Some(profile) = self.profile.as_mut() {
            profile.clear_failure();
        }
        self.mark_connected(target);
    }

    pub fn clear_connection(&mut self) {
        self.invalidate_credentials();
        self.credential_restore_attempted = false;
        self.active_target = None;
        self.profile = None;
        self.profile_key = None;
        self.username.clear();
        self.secret.clear();
        self.session_token.clear();
        self.page = CloudSyncPage::Home;
        self.inspected_target = None;
        self.inspection = None;
        self.inspect_error = None;
        self.confirm_create = false;
        self.confirm_join = false;
        self.confirm_change_account = false;
        self.confirm_disable_secure = false;
        self.manage_open = false;
        self.reconnect_mode = false;
        self.reconnect_confirm_secure = false;
        self.reconnecting = false;
        self.awaiting_sync_choice = false;
        self.sync_choice_is_merge = false;
        self.merge_preview_pending = false;
        self.merge_apply_pending = false;
        self.merge_preview_request_id = self.merge_preview_request_id.wrapping_add(1);
        self.merge_preview = None;
        self.merge_progress = None;
        self.merge_error = None;
        self.merge_result = None;
        self.merge_dest_root = None;
        self.merge_dest_name.clear();
        self.merge_target = None;
        self.pending_merge_ready = None;
        self.pending_list = CloudSyncPendingList::default();
        self.pending_list_pending = false;
        self.pending_list_request_id = self.pending_list_request_id.wrapping_add(1);
        self.pending_list_error = None;
        self.test = CloudSyncTestUi {
            request_id: self.test.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.run = CloudSyncRunUi {
            request_id: self.run.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.run_target = None;
        self.confirm_action = None;
        self.confirm_disconnect = false;
        self.conflicts.clear();
        self.conflicts_error = None;
        self.conflicts_loaded = false;
        self.conflicts_pending = false;
        self.conflicts_request_id = self.conflicts_request_id.wrapping_add(1);
        self.resolve_pending = None;
        self.resolve_request_id = self.resolve_request_id.wrapping_add(1);
    }

    /// 断开连接后保留非敏感配置意愿，但清掉本次会话凭据与合并/进行中状态。
    pub fn mark_disconnected(&mut self) {
        self.invalidate_credentials();
        self.active_target = None;
        self.username.clear();
        self.secret.clear();
        self.session_token.clear();
        self.test = CloudSyncTestUi {
            request_id: self.test.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.run = CloudSyncRunUi {
            request_id: self.run.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.run_target = None;
        self.confirm_action = None;
        self.confirm_disconnect = false;
        self.confirm_create = false;
        self.confirm_join = false;
        self.confirm_change_account = false;
        self.confirm_disable_secure = false;
        self.manage_open = false;
        self.reconnect_mode = false;
        self.reconnect_confirm_secure = false;
        self.reconnecting = false;
        self.awaiting_sync_choice = false;
        self.sync_choice_is_merge = false;
        self.merge_preview_pending = false;
        self.merge_apply_pending = false;
        self.merge_preview_request_id = self.merge_preview_request_id.wrapping_add(1);
        self.merge_preview = None;
        self.merge_progress = None;
        self.merge_error = None;
        self.merge_result = None;
        self.merge_dest_root = None;
        self.merge_dest_name.clear();
        self.merge_target = None;
        self.pending_merge_ready = None;
        self.pending_list = CloudSyncPendingList::default();
        self.pending_list_pending = false;
        self.pending_list_request_id = self.pending_list_request_id.wrapping_add(1);
        self.pending_list_error = None;
        self.pending_expanded = false;
        self.conflicts.clear();
        self.conflicts_error = None;
        self.conflicts_loaded = false;
        self.conflicts_pending = false;
        self.conflicts_request_id = self.conflicts_request_id.wrapping_add(1);
        self.resolve_pending = None;
        self.resolve_request_id = self.resolve_request_id.wrapping_add(1);
        if self.profile.is_some() {
            self.page = CloudSyncPage::Disconnected;
        } else {
            self.page = CloudSyncPage::Home;
        }
    }

    /// 表单字段变化：作废在途/已完成测试与目录检查结果，并清掉所有确认标志。
    pub fn invalidate_form_checks(&mut self) {
        self.test.result = None;
        if self.test.pending {
            self.test.pending = false;
            self.test.request_id = self.test.request_id.wrapping_add(1);
        }
        if self.inspect_pending {
            self.inspect_pending = false;
            self.inspect_request_id = self.inspect_request_id.wrapping_add(1);
        }
        self.inspection = None;
        self.inspect_error = None;
        self.inspected_target = None;
        self.confirm_action = None;
        self.confirm_disconnect = false;
        self.confirm_create = false;
        self.confirm_join = false;
        self.confirm_change_account = false;
        self.confirm_disable_secure = false;
        self.reconnect_confirm_secure = false;
        if !self.run.pending {
            self.run_target = None;
        }
    }

    /// 安全保存失败只记录错误并回到仅本次会话，绝不断开当前连接或关闭自动同步意愿。
    pub fn record_secure_store_failure(&mut self, message: &str, now_ms: i64) {
        if let Some(profile) = self.profile.as_mut() {
            profile.secure_store = false;
            profile.record_failure(
                CloudSyncErrorCategory::SecureStoreFailed,
                message,
                now_ms,
                None,
            );
        }
    }

    /// 重启恢复失败：暂停本次连接（需重新输入凭据），保留自动同步意愿与安全保存标记。
    pub fn pause_for_restore_failure(
        &mut self,
        category: CloudSyncErrorCategory,
        message: &str,
        now_ms: i64,
    ) {
        self.credential_restoring = false;
        self.active_target = None;
        if let Some(profile) = self.profile.as_mut() {
            profile.record_failure(category, message, now_ms, None);
        }
        if self.profile.is_some() {
            self.page = CloudSyncPage::Connected;
        }
    }

    /// 云端授权失效：暂停当前连接，保留 profile 的 auto_sync/secure_store 意愿等待重新授权。
    pub fn pause_for_auth_failure(&mut self) {
        self.active_target = None;
    }

    /// 当前限流等待剩余毫秒（未到期返回 `Some(>0)`）。
    pub fn limit_wait_ms(&self, now_ms: i64) -> Option<u64> {
        self.profile.as_ref().and_then(|profile| profile.limit_wait_ms(now_ms))
    }

    /// 只切自动同步意愿，不清除安全保存授权与当前会话连接。
    pub fn set_auto_sync_wish(&mut self, auto_sync: bool) {
        if let Some(profile) = self.profile.as_mut() {
            profile.auto_sync = auto_sync;
        }
    }

    /// 用户关闭安全保存：只清授权标记，保留当前会话连接与自动同步意愿。
    pub fn clear_secure_store_flag(&mut self) {
        if let Some(profile) = self.profile.as_mut() {
            profile.secure_store = false;
        }
    }

    /// 切换模式时记录非敏感偏好（凭据写入/删除由调用方异步执行）。
    pub fn apply_sync_mode_prefs(
        &mut self,
        mode: CloudSyncSyncMode,
        target: &CloudSyncTarget,
    ) -> CloudSyncPrefs {
        let mut prefs = self.profile.clone().unwrap_or_default();
        let was_secure = prefs.secure_store;
        let plan = plan_sync_mode(mode, was_secure);
        prefs.apply_target_nonsecret(target);
        prefs.auto_sync = plan.auto_sync;
        prefs.secure_store = plan.secure_store;
        prefs.clear_failure();
        self.provider = prefs.provider;
        self.endpoint = prefs.endpoint.clone();
        self.bucket = prefs.bucket.clone();
        self.region = prefs.region.clone();
        self.prefix = prefs.prefix.clone();
        self.profile = Some(prefs.clone());
        prefs
    }

    pub fn build_target(&self) -> Result<CloudSyncTarget, String> {
        let endpoint = self.endpoint.trim();
        if endpoint.is_empty() {
            let message = if self.provider == CloudSyncProvider::WebDav {
                "请填写 WebDAV 服务地址"
            } else {
                "请填写 S3 Endpoint"
            };
            return Err(message.into());
        }
        match self.provider {
            CloudSyncProvider::WebDav => {
                let username = self.username.trim();
                if username.is_empty() {
                    return Err("请填写 WebDAV 账号".into());
                }
                if self.secret.is_empty() {
                    return Err("请填写 WebDAV 密码或应用密码".into());
                }
                let directory = webdav_form_directory(&self.prefix)?;
                Ok(CloudSyncTarget {
                    provider: CloudSyncProvider::WebDav,
                    endpoint: endpoint.to_string(),
                    bucket: String::new(),
                    region: "auto".to_string(),
                    prefix: directory,
                    path_style: None,
                    username: username.to_string(),
                    secret: self.secret.clone(),
                    session_token: None,
                })
            }
            CloudSyncProvider::S3 => {
                let bucket = self.bucket.trim();
                if bucket.is_empty() {
                    return Err("请填写存储桶 Bucket".into());
                }
                let username = self.username.trim();
                if username.is_empty() {
                    return Err("请填写 Access Key ID".into());
                }
                if self.secret.is_empty() {
                    return Err("请填写 Secret Key".into());
                }
                let region = self.region.trim();
                let prefix = self.prefix.trim();
                let prefix = if prefix.is_empty() {
                    DEFAULT_CLOUD_PREFIX
                } else {
                    prefix
                };
                let token = self.session_token.trim();
                Ok(CloudSyncTarget {
                    provider: CloudSyncProvider::S3,
                    endpoint: endpoint.to_string(),
                    bucket: bucket.to_string(),
                    region: if region.is_empty() {
                        "auto".to_string()
                    } else {
                        region.to_string()
                    },
                    prefix: prefix.to_string(),
                    path_style: None,
                    username: username.to_string(),
                    secret: self.secret.clone(),
                    session_token: (!token.is_empty()).then(|| token.to_string()),
                })
            }
        }
    }
}
