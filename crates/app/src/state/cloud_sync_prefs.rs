//! 云同步非敏感偏好：持久化字段、脱敏与错误分类。
//!
//! 本模块绝不保存任何凭据；解析旧偏好时缺失字段按默认处理，且持久化错误文案
//! 统一经过脱敏，去掉 URL 查询串、本地绝对路径与常见敏感键值。

use std::collections::BTreeMap;
use std::path::PathBuf;

use fullfold_core::{
    CloudSyncErrorKind, CloudSyncMergeResult, CloudSyncProvider, CloudSyncSummary,
    CloudSyncTarget, LibraryInfo,
};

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
    /// 重启后没有可用的已保存凭据，需要重新输入（不是云端授权失效）。
    RestartNeedsCreds,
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
            Self::RestartNeedsCreds => "restart_needs_creds",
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
            "restart_needs_creds" => Self::RestartNeedsCreds,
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
    pub last_error_message: Option<String>,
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
            region: String::new(),
            prefix: super::DEFAULT_CLOUD_PREFIX.to_string(),
            auto_sync: false,
            secure_store: false,
            last_success_at: None,
            last_attempt_at: None,
            last_error: None,
            last_error_message: None,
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

/// 启动时是否尝试从系统安全存储恢复：只要用户显式允许安全保存且未处于
/// 需要重新授权/重输凭据/安全存储读取失败的持久暂停态，就恢复本次连接；
/// 恢复后是否自动同步由 `auto_sync` 单独决定（手动模式只重连、不自动同步）。
pub fn restore_from_secure_store(prefs: &CloudSyncPrefs) -> bool {
    prefs.secure_store
        && !matches!(
            prefs.last_error,
            Some(
                CloudSyncErrorCategory::NeedsAuth
                    | CloudSyncErrorCategory::RestartNeedsCreds
                    | CloudSyncErrorCategory::SecureStoreFailed
            )
        )
}

/// 恢复成功后是否触发同步：手动模式保持仅重连，自动模式恢复后触发一次同步。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudSyncRestorePlan {
    pub trigger_sync: bool,
}

pub fn restore_session_plan(prefs: &CloudSyncPrefs) -> Option<CloudSyncRestorePlan> {
    restore_from_secure_store(prefs).then_some(CloudSyncRestorePlan {
        trigger_sync: prefs.auto_sync,
    })
}

/// 三选/Prefs 状态机计划（纯函数，供动作与单测共用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudSyncModePlan {
    pub auto_sync: bool,
    pub secure_store: bool,
    pub write_secure: bool,
    pub delete_secure: bool,
    pub trigger_sync: bool,
}

pub fn plan_sync_mode(
    mode: crate::state::cloud_sync::CloudSyncSyncMode,
    was_secure: bool,
) -> CloudSyncModePlan {
    use crate::state::cloud_sync::CloudSyncSyncMode;
    match mode {
        CloudSyncSyncMode::AutoWithSecure => CloudSyncModePlan {
            auto_sync: true,
            secure_store: true,
            write_secure: true,
            delete_secure: false,
            trigger_sync: true,
        },
        CloudSyncSyncMode::AutoSession => CloudSyncModePlan {
            auto_sync: true,
            secure_store: false,
            write_secure: false,
            delete_secure: was_secure,
            trigger_sync: true,
        },
        CloudSyncSyncMode::Manual => CloudSyncModePlan {
            auto_sync: false,
            secure_store: false,
            write_secure: false,
            delete_secure: was_secure,
            trigger_sync: false,
        },
    }
}

/// 合并库切换后的初始偏好：只保留目标非敏感信息与合并结果，绝不静默默认开启自动同步/安全保存。
pub fn merge_ready_prefs(target: &CloudSyncTarget, result: &CloudSyncMergeResult) -> CloudSyncPrefs {
    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(target);
    prefs.auto_sync = false;
    prefs.secure_store = false;
    prefs.last_merge = Some(CloudSyncMergeOutcome::from_result(result));
    prefs
}

impl CloudSyncPrefs {
    pub fn apply_target_nonsecret(&mut self, target: &CloudSyncTarget) {
        let service = crate::state::cloud_credentials::CredentialService::from_target(target);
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
        message: &str,
        now_ms: i64,
        retry_after_until_ms: Option<i64>,
    ) {
        self.last_attempt_at = Some(now_ms);
        self.last_error = Some(kind);
        self.last_error_message = Some(sanitize_error_message(message));
        self.last_error_at = Some(now_ms);
        self.retry_after_until_ms = retry_after_until_ms;
    }

    pub fn clear_failure(&mut self) {
        self.last_error = None;
        self.last_error_message = None;
        self.last_error_at = None;
        self.retry_after_until_ms = None;
    }

    pub fn record_success(&mut self, summary: &CloudSyncSummary, now_ms: i64) {
        let preserved_secure_failure = (self.last_error
            == Some(CloudSyncErrorCategory::SecureStoreFailed))
        .then(|| {
            (
                self.last_error_message.clone(),
                self.last_error_at,
                self.retry_after_until_ms,
            )
        });
        let blocked = summary.status.blocked_changes.max(summary.blocked_changes);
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
        if let Some((message, error_at, retry_after)) = preserved_secure_failure {
            // 安全保存失败只能由重新保存成功、关闭安全保存删除成功或显式重新授权清除；
            // 普通同步成功只更新同步摘要与成功时间，且优先于同时出现的 Blocked 保留，
            // 超限条目仍由 status.blocked_changes 展示，待安全保存恢复后在状态刷新/下次运行重建 Blocked。
            self.last_error = Some(CloudSyncErrorCategory::SecureStoreFailed);
            self.last_error_message = message;
            self.last_error_at = error_at;
            self.retry_after_until_ms = retry_after;
        } else if blocked > 0 {
            self.record_blocked(blocked, now_ms, true);
        }
    }

    fn record_blocked(&mut self, blocked_changes: usize, now_ms: i64, update_attempt: bool) {
        self.last_error = Some(CloudSyncErrorCategory::Blocked);
        self.last_error_message = Some(sanitize_error_message(&format!(
            "仍有 {blocked_changes} 条超限条目未上传，原件已保留并隔离"
        )));
        self.last_error_at = Some(now_ms);
        self.retry_after_until_ms = None;
        if update_attempt {
            self.last_attempt_at = Some(now_ms);
        }
    }

    /// 按后端状态刷新持久化的 Blocked 分类（不覆盖其它更具体的错误）。
    pub fn reconcile_blocked_status(
        &mut self,
        enabled: bool,
        blocked_changes: usize,
        now_ms: i64,
    ) -> bool {
        if !enabled {
            return false;
        }
        if blocked_changes > 0 {
            match self.last_error {
                Some(CloudSyncErrorCategory::Blocked) => {
                    let message = sanitize_error_message(&format!(
                        "仍有 {blocked_changes} 条超限条目未上传，原件已保留并隔离"
                    ));
                    if self.last_error_message.as_deref() == Some(message.as_str()) {
                        return false;
                    }
                    self.record_blocked(blocked_changes, now_ms, false);
                    true
                }
                None => {
                    self.record_blocked(blocked_changes, now_ms, false);
                    true
                }
                _ => false,
            }
        } else if self.last_error == Some(CloudSyncErrorCategory::Blocked) {
            self.clear_failure();
            true
        } else {
            false
        }
    }

    /// 安全保存成功或关闭安全保存删除成功后清除 SecureStoreFailed。
    pub fn clear_secure_store_failure(&mut self) -> bool {
        if self.last_error == Some(CloudSyncErrorCategory::SecureStoreFailed) {
            self.clear_failure();
            true
        } else {
            false
        }
    }

    /// 当前限流等待剩余毫秒（未到期返回 `Some(>0)`）。
    pub fn limit_wait_ms(&self, now_ms: i64) -> Option<u64> {
        let until = self.retry_after_until_ms?;
        if until > now_ms {
            Some((until - now_ms) as u64)
        } else {
            None
        }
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
        let webdav_root = provider == CloudSyncProvider::WebDav
            && value
                .get("webdav_root")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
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
                prefix: if prefix.is_empty() && !webdav_root {
                    super::DEFAULT_CLOUD_PREFIX.to_string()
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
                last_error_message: value
                    .get("last_error_message")
                    .and_then(serde_json::Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(sanitize_error_message),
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
                "webdav_root": prefs.provider == CloudSyncProvider::WebDav && prefs.prefix.is_empty(),
                "auto_sync": prefs.auto_sync,
                "secure_store": prefs.secure_store,
                "last_success_at": prefs.last_success_at,
                "last_attempt_at": prefs.last_attempt_at,
                "last_error": prefs.last_error.map(CloudSyncErrorCategory::as_key),
                "last_error_message": prefs
                    .last_error_message
                    .as_deref()
                    .map(sanitize_error_message),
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

/// 对错误文案脱敏：去掉 URL 查询串/片段/账号信息、本地绝对路径与常见敏感键值。
pub fn sanitize_error_message(raw: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut redact_next = false;
    for token in raw.split_whitespace() {
        if redact_next {
            redact_next = false;
            if !token.starts_with("https://") && !token.starts_with("http://") {
                out.push("<redacted>".to_string());
                continue;
            }
        }
        let lower = token.to_ascii_lowercase();
        if lower == "bearer" || lower == "basic" {
            out.push(token.to_string());
            redact_next = true;
            continue;
        }
        if token.contains("/Users/")
            || token.contains("/home/")
            || token.contains(":\\Users\\")
            || token.contains(":/Users/")
        {
            out.push("<local-path>".to_string());
            continue;
        }
        if token.contains("://") {
            out.push(sanitize_url_token(token));
            continue;
        }
        if let Some((key, _)) = token.split_once('=') {
            let key_lower = key
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .to_ascii_lowercase();
            if ["password", "passwd", "secret", "token", "access_key", "api_key", "apikey", "authorization", "cookie"]
                .iter()
                .any(|part| key_lower.contains(part))
            {
                out.push(format!("{key}=<redacted>"));
                continue;
            }
        }
        out.push(token.to_string());
    }
    let joined = out.join(" ");
    let mut truncated: String = joined.chars().take(400).collect();
    if truncated.is_empty() {
        truncated = "同步失败".to_string();
    }
    truncated
}

fn sanitize_url_token(token: &str) -> String {
    let Some((scheme, rest)) = token.split_once("://") else {
        return token.to_string();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut authority = &rest[..authority_end];
    if let Some((_, host)) = authority.rsplit_once('@') {
        authority = host;
    }
    let tail = &rest[authority_end..];
    let tail = tail.split(['?', '#']).next().unwrap_or("");
    format!("{scheme}://{authority}{tail}")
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

#[cfg(test)]
#[path = "../../tests/unit/cloud_sync_state_tests.rs"]
mod tests;
