//! 设置 → 云同步：界面态、会话凭据、安全存储任务队列与非敏感偏好持久化。
//!
//! 凭据（WebDAV 密码、S3 Secret Key 与会话令牌）只保存在内存 `CloudSyncTarget`
//! 与系统安全存储（经用户显式允许）；`cloud-sync.json` 只写协议、地址、桶/前缀、
//! 自动同步/安全保存开关与上次成功摘要，绝不写凭据字段。

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use fullfold_core::{
    CloudSyncAction, CloudSyncConflict, CloudSyncErrorKind, CloudSyncLocalSummary,
    CloudSyncMergePreview, CloudSyncMergeProgress, CloudSyncMergeResult, CloudSyncPendingList,
    CloudSyncProgress, CloudSyncProvider, CloudSyncStatus, CloudSyncSummary, CloudSyncTarget,
    CloudSyncTargetInspection, ItemId, LibraryInfo,
};
use gpui_kit::Entity;
use gpui_kit::component::input::{InputState, TextareaState};
use serde_json::Value;

use super::cloud_credentials::CredentialLink;

/// 可持久化的非敏感云同步错误类别（不含凭据、地址路径或原始报错正文）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncErrorCategory {
    Offline,
    NeedsAuth,
    PermissionDenied,
    SpaceFull,
    RateLimited,
    Blocked,
    Unknown,
    SecureStoreFailed,
    CreateInterrupted,
}

impl CloudSyncErrorCategory {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::NeedsAuth => "needs_auth",
            Self::PermissionDenied => "permission_denied",
            Self::SpaceFull => "space_full",
            Self::RateLimited => "rate_limited",
            Self::Blocked => "blocked",
            Self::Unknown => "unknown",
            Self::SecureStoreFailed => "secure_store_failed",
            Self::CreateInterrupted => "create_interrupted",
        }
    }

    pub fn from_key(value: &str) -> Option<Self> {
        Some(match value {
            "offline" => Self::Offline,
            "needs_auth" => Self::NeedsAuth,
            "permission_denied" => Self::PermissionDenied,
            "space_full" => Self::SpaceFull,
            "rate_limited" => Self::RateLimited,
            "blocked" => Self::Blocked,
            "unknown" => Self::Unknown,
            "secure_store_failed" => Self::SecureStoreFailed,
            "create_interrupted" => Self::CreateInterrupted,
            _ => return None,
        })
    }

    pub fn from_core(kind: CloudSyncErrorKind) -> Self {
        match kind {
            CloudSyncErrorKind::Offline => Self::Offline,
            CloudSyncErrorKind::NeedsAuth => Self::NeedsAuth,
            CloudSyncErrorKind::PermissionDenied => Self::PermissionDenied,
            CloudSyncErrorKind::SpaceFull => Self::SpaceFull,
            CloudSyncErrorKind::RateLimited => Self::RateLimited,
            CloudSyncErrorKind::Blocked => Self::Blocked,
            CloudSyncErrorKind::Unknown => Self::Unknown,
        }
    }
}

/// 合并完成后显示在面板/偏好中的非敏感结果摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSyncMergeOutcome {
    pub source_library_name: String,
    pub imported_items: usize,
    pub skipped_identical: usize,
    pub same_id_conflict_rekey: usize,
    pub purged_rekey: usize,
    pub source_trash_skipped: usize,
}

impl CloudSyncMergeOutcome {
    pub fn from_result(result: &CloudSyncMergeResult) -> Self {
        Self {
            source_library_name: result.source_library_name.clone(),
            imported_items: result.imported_items,
            skipped_identical: result.skipped_identical,
            same_id_conflict_rekey: result.same_id_conflict_rekey,
            purged_rekey: result.purged_rekey,
            source_trash_skipped: result.source_trash_skipped,
        }
    }
}

/// 云同步页面当前阶段（已连接主面板/断开页由独立 page 表示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncPage {
    Home,
    Form,
    ChooseLibrary,
    LocalChoice,
    JoinConfirm,
    MergePreview,
    MergePreparing,
    SyncChoice,
    Connected,
    Disconnected,
}

/// 连接成功后的三种同步方式选择。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncSyncMode {
    AutoWithSecure,
    AutoSession,
    Manual,
}

/// 非空库合并准备完成后、切换图库前暂存的准备结果（仅内存，含本次目标凭据）。
#[derive(Clone)]
pub struct PendingCloudMergeReady {
    pub target: CloudSyncTarget,
    pub dest_root: PathBuf,
    pub dest_name: String,
    pub source_root: PathBuf,
    pub source_name: String,
    pub result: CloudSyncMergeResult,
}

/// 一次自动同步失败后的有界重试提示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSyncRetryInfo {
    pub attempt: u32,
    pub max_attempts: u32,
    pub delay_ms: u64,
}

/// 单图库的非敏感云同步偏好（不包含任何凭据）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSyncPrefs {
    pub provider: CloudSyncProvider,
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub prefix: String,
    pub auto_sync: bool,
    /// 用户是否显式允许把凭据写入系统安全存储（仅用于重启后自动连接）。
    pub secure_store: bool,
    pub last_success_at: Option<i64>,
    pub last_attempt_at: Option<i64>,
    pub last_error: Option<CloudSyncErrorCategory>,
    pub last_error_at: Option<i64>,
    pub retry_after_until_ms: Option<i64>,
    pub last_merge: Option<CloudSyncMergeOutcome>,
    pub pushed_batches: usize,
    pub pulled_batches: usize,
    pub pushed_changes: usize,
    pub pulled_changes: usize,
    pub items_created: usize,
    pub items_updated: usize,
    pub conflicts: usize,
}

impl Default for CloudSyncPrefs {
    fn default() -> Self {
        Self {
            provider: CloudSyncProvider::WebDav,
            endpoint: String::new(),
            bucket: String::new(),
            region: "auto".to_string(),
            prefix: "Fullfold".to_string(),
            auto_sync: false,
            secure_store: false,
            last_success_at: None,
            last_attempt_at: None,
            last_error: None,
            last_error_at: None,
            retry_after_until_ms: None,
            last_merge: None,
            pushed_batches: 0,
            pulled_batches: 0,
            pushed_changes: 0,
            pulled_changes: 0,
            items_created: 0,
            items_updated: 0,
            conflicts: 0,
        }
    }
}

impl CloudSyncPrefs {
    pub fn apply_target_nonsecret(&mut self, target: &CloudSyncTarget) {
        let service = super::cloud_credentials::CredentialService::from_target(target);
        self.provider = service.provider;
        self.endpoint = service.endpoint;
        self.bucket = service.bucket;
        self.region = service.region;
        self.prefix = service.prefix;
    }

    pub fn record_attempt(&mut self, now_ms: i64) {
        self.last_attempt_at = Some(now_ms);
    }

    pub fn record_failure(
        &mut self,
        kind: CloudSyncErrorCategory,
        now_ms: i64,
        retry_after_until_ms: Option<i64>,
    ) {
        self.last_attempt_at = Some(now_ms);
        self.last_error = Some(kind);
        self.last_error_at = Some(now_ms);
        self.retry_after_until_ms = retry_after_until_ms;
    }

    pub fn clear_failure(&mut self) {
        self.last_error = None;
        self.last_error_at = None;
        self.retry_after_until_ms = None;
    }

    pub fn record_success(&mut self, summary: &CloudSyncSummary, now_ms: i64) {
        self.last_success_at = Some(now_ms);
        self.last_attempt_at = Some(now_ms);
        self.clear_failure();
        self.pushed_batches = summary.pushed_batches;
        self.pulled_batches = summary.pulled_batches;
        self.pushed_changes = summary.pushed_changes;
        self.pulled_changes = summary.pulled_changes;
        self.items_created = summary.items_created;
        self.items_updated = summary.items_updated;
        self.conflicts = summary.conflicts;
    }
}

fn provider_key(provider: CloudSyncProvider) -> &'static str {
    match provider {
        CloudSyncProvider::WebDav => "webdav",
        CloudSyncProvider::S3 => "s3",
    }
}

fn provider_from_key(value: &str) -> Option<CloudSyncProvider> {
    match value {
        "webdav" => Some(CloudSyncProvider::WebDav),
        "s3" => Some(CloudSyncProvider::S3),
        _ => None,
    }
}

fn value_str<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
}

fn value_usize(value: &serde_json::Value, key: &str) -> usize {
    value
        .get(key)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize
}

fn parse_merge_outcome(value: &serde_json::Value) -> Option<CloudSyncMergeOutcome> {
    let source_library_name = value.get("source_library_name")?.as_str()?.to_string();
    Some(CloudSyncMergeOutcome {
        source_library_name,
        imported_items: value_usize(value, "imported_items"),
        skipped_identical: value_usize(value, "skipped_identical"),
        same_id_conflict_rekey: value_usize(value, "same_id_conflict_rekey"),
        purged_rekey: value_usize(value, "purged_rekey"),
        source_trash_skipped: value_usize(value, "source_trash_skipped"),
    })
}

/// 解析持久化文件内容（字段缺失或类型错误按空/默认处理，绝不读取凭据字段）。
pub fn parse_prefs_file(text: &str) -> BTreeMap<String, CloudSyncPrefs> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(text) else {
        return BTreeMap::new();
    };
    let Some(libraries) = root.get("libraries").and_then(serde_json::Value::as_object) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (key, value) in libraries {
        let Some(provider) = provider_from_key(value_str(value, "provider")) else {
            continue;
        };
        let region = value_str(value, "region");
        let prefix = value_str(value, "prefix");
        out.insert(
            key.clone(),
            CloudSyncPrefs {
                provider,
                endpoint: value_str(value, "endpoint").to_string(),
                bucket: value_str(value, "bucket").to_string(),
                region: if region.is_empty() {
                    "auto".to_string()
                } else {
                    region.to_string()
                },
                prefix: if prefix.is_empty() {
                    "Fullfold".to_string()
                } else {
                    prefix.to_string()
                },
                auto_sync: value
                    .get("auto_sync")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                secure_store: value
                    .get("secure_store")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                last_success_at: value
                    .get("last_success_at")
                    .and_then(serde_json::Value::as_i64),
                last_attempt_at: value
                    .get("last_attempt_at")
                    .and_then(serde_json::Value::as_i64),
                last_error: value
                    .get("last_error")
                    .and_then(serde_json::Value::as_str)
                    .and_then(CloudSyncErrorCategory::from_key),
                last_error_at: value
                    .get("last_error_at")
                    .and_then(serde_json::Value::as_i64),
                retry_after_until_ms: value
                    .get("retry_after_until_ms")
                    .and_then(serde_json::Value::as_i64),
                last_merge: value.get("last_merge").and_then(parse_merge_outcome),
                pushed_batches: value_usize(value, "pushed_batches"),
                pulled_batches: value_usize(value, "pulled_batches"),
                pushed_changes: value_usize(value, "pushed_changes"),
                pulled_changes: value_usize(value, "pulled_changes"),
                items_created: value_usize(value, "items_created"),
                items_updated: value_usize(value, "items_updated"),
                conflicts: value_usize(value, "conflicts"),
            },
        );
    }
    out
}

pub fn serialize_prefs_file(libraries: &BTreeMap<String, CloudSyncPrefs>) -> String {
    let mut object = serde_json::Map::new();
    for (key, prefs) in libraries {
        object.insert(
            key.clone(),
            serde_json::json!({
                "provider": provider_key(prefs.provider),
                "endpoint": prefs.endpoint,
                "bucket": prefs.bucket,
                "region": prefs.region,
                "prefix": prefs.prefix,
                "auto_sync": prefs.auto_sync,
                "secure_store": prefs.secure_store,
                "last_success_at": prefs.last_success_at,
                "last_attempt_at": prefs.last_attempt_at,
                "last_error": prefs.last_error.map(CloudSyncErrorCategory::as_key),
                "last_error_at": prefs.last_error_at,
                "retry_after_until_ms": prefs.retry_after_until_ms,
                "last_merge": prefs.last_merge.as_ref().map(|merge| serde_json::json!({
                    "source_library_name": merge.source_library_name,
                    "imported_items": merge.imported_items,
                    "skipped_identical": merge.skipped_identical,
                    "same_id_conflict_rekey": merge.same_id_conflict_rekey,
                    "purged_rekey": merge.purged_rekey,
                    "source_trash_skipped": merge.source_trash_skipped,
                })),
                "pushed_batches": prefs.pushed_batches,
                "pulled_batches": prefs.pulled_batches,
                "pushed_changes": prefs.pushed_changes,
                "pulled_changes": prefs.pulled_changes,
                "items_created": prefs.items_created,
                "items_updated": prefs.items_updated,
                "conflicts": prefs.conflicts,
            }),
        );
    }
    serde_json::json!({ "version": 1, "libraries": object }).to_string()
}

/// 设置弹窗 Esc：只有未组字且存在云同步确认时，才优先消费取消确认。
pub fn cloud_sync_escape_cancels(composing: bool, has_confirm: bool) -> bool {
    !composing && has_confirm
}

/// 当前是否为网页/wasm 演示构建（UI 不直接写平台条件，统一从这里取）。
pub fn cloud_sync_is_web_demo() -> bool {
    cfg!(target_family = "wasm")
}

/// 云同步在当前界面不可用的原因；演示数据、未打开图库、外部只读/iCloud 与网页端一律禁用。
pub fn cloud_sync_unavailable_reason(
    is_fake: bool,
    has_library: bool,
    quiet_gallery: bool,
    wasm: bool,
) -> Option<&'static str> {
    if wasm {
        Some("网页演示不支持云同步")
    } else if is_fake {
        Some("演示数据不支持云同步")
    } else if !has_library {
        Some("打开本地图库后可配置云同步")
    } else if quiet_gallery {
        Some("外部只读图库与 iCloud 照片不能启用云同步")
    } else {
        None
    }
}

pub fn prefs_path() -> Option<PathBuf> {
    #[cfg(not(target_family = "wasm"))]
    {
        crate::settings::config_dir().map(|dir| dir.join("cloud-sync.json"))
    }
    #[cfg(target_family = "wasm")]
    {
        None
    }
}

pub fn library_pref_key(info: &LibraryInfo) -> String {
    format!("{}|{}", info.id, info.root.display())
}

pub fn load_prefs_for(info: &LibraryInfo) -> Option<CloudSyncPrefs> {
    let path = prefs_path()?;
    let text = std::fs::read_to_string(path).ok()?;
    parse_prefs_file(&text).remove(&library_pref_key(info))
}

pub fn save_prefs_for(info: &LibraryInfo, prefs: Option<&CloudSyncPrefs>) {
    let Some(path) = prefs_path() else {
        return;
    };
    let mut all = std::fs::read_to_string(&path)
        .ok()
        .map(|text| parse_prefs_file(&text))
        .unwrap_or_default();
    let key = library_pref_key(info);
    match prefs {
        Some(prefs) => {
            all.insert(key, prefs.clone());
        }
        None => {
            all.remove(&key);
        }
    }
    let body = serialize_prefs_file(&all);
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &body).is_err() {
        return;
    }
    if std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::rename(&tmp, &path);
    }
}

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
    pub progress: Option<CloudSyncProgress>,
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
            region: "auto".to_string(),
            prefix: "fullfold".to_string(),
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
        self.region = "auto".to_string();
        self.prefix = "Fullfold".to_string();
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
        self.inspect_error = None;
        self.inspected_target = None;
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
        prefs.clear_failure();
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
        self.reconnect_confirm_secure = false;
        self.page = CloudSyncPage::Connected;
    }

    pub fn clear_connection(&mut self) {
        self.invalidate_credentials();
        self.active_target = None;
        self.profile = None;
        self.profile_key = None;
        self.username.clear();
        self.secret.clear();
        self.session_token.clear();
        self.page = CloudSyncPage::Home;
        self.inspected_target = None;
        self.inspection = None;
        self.local_summary = None;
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
        self.merge_preview = None;
        self.merge_progress = None;
        self.merge_error = None;
        self.merge_result = None;
        self.merge_dest_root = None;
        self.merge_dest_name.clear();
        self.merge_target = None;
        self.pending_merge_ready = None;
        self.pending_list = CloudSyncPendingList::default();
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

    pub fn build_target(&self) -> Result<CloudSyncTarget, &'static str> {
        let endpoint = self.endpoint.trim();
        if endpoint.is_empty() {
            return Err(if self.provider == CloudSyncProvider::WebDav {
                "请填写 WebDAV 服务地址"
            } else {
                "请填写 S3 Endpoint"
            });
        }
        match self.provider {
            CloudSyncProvider::WebDav => {
                let username = self.username.trim();
                if username.is_empty() {
                    return Err("请填写 WebDAV 账号");
                }
                if self.secret.is_empty() {
                    return Err("请填写 WebDAV 密码或应用密码");
                }
                let directory = match fullfold_core::sync::webdav::validate_webdav_directory(&self.prefix) {
                    Ok(value) => value,
                    Err(_) => {
                        return Err("同步目录需为单层安全名称（不含斜杠、反斜杠、控制字符，且不能为空或 . / ..）")
                    }
                };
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
                    return Err("请填写存储桶 Bucket");
                }
                let username = self.username.trim();
                if username.is_empty() {
                    return Err("请填写 Access Key ID");
                }
                if self.secret.is_empty() {
                    return Err("请填写 Secret Key");
                }
                let region = self.region.trim();
                let prefix = self.prefix.trim();
                if prefix.is_empty() {
                    return Err("请填写对象前缀（默认 Fullfold）");
                }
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

#[cfg(test)]
#[path = "../../tests/unit/cloud_sync_tests.rs"]
mod tests;
