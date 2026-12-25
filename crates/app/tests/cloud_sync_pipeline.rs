//! M3a 云同步后台管线集成回归：凭据存储、连接配置、状态推导、退避、暂停零请求、
//! 冲突解决→撤销→同步收敛与代次隔离。全部使用临时图库/配置目录与内存假远端。

#![cfg(not(target_family = "wasm"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use fullfold_app::bg::cloud_sync::{
    backoff_seed, build_remote, cloud_secret_account, conflict_detail, connection_path,
    delete_connection, derive_status, disconnect, download_video, history, load_connection,
    next_backoff_until, read_persisted_failure, refresh, resolve_conflict,
    capacity, defer_scope, resolve_conflict_and_sync, set_scope, restore_version, save_connection, save_connection_and_sync,
    save_connection_only, set_options, sidebar_indicator, start_sync, sync_now, test_connection,
    tick, undo_resolution_and_refresh,
    CloudBackendKind, CloudConnectionConfig, CloudContextFactory, CloudFailure, CloudFailureKind,
    CloudForegroundAction, CloudLibraryTarget, CloudMsgSink, CloudScheduler, CloudSecret,
    CloudStatusInput, CloudSyncContext, CloudSyncOutcomeKind, CloudSyncSnapshot, CloudSyncState,
    CloudSyncStatus, CloudSyncTrigger, CloudSyncUpdate, RemoteFactory, CANCELLED_MESSAGE,
};
use fullfold_app::bg::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use fullfold_app::bg::Msg;
use fullfold_app::platform::secrets::{CloudSecretStore, InMemorySecretStore, SecretStore};
use fullfold_core::config::edition::Edition;
use fullfold_core::sync::{
    BackoffPolicy, ConflictChoice, ConflictRecordDraft, LibrarySyncState, MemoryRemote,
    RemoteError, RemoteErrorKind, SyncBackend, SyncEngine, SyncOutcomeStatus, SyncPaths,
    SyncRemote,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold,
};

const NOW: i64 = 1_800_000_000_000;
const BASE_TEXT: &str = "P1\n\nP2\n\nP3\n\nP4\n";
const OURS_TEXT: &str = "B1\n\nB2\n\nB3\n\nB4\n";
const THEIRS_TEXT: &str = "A1\n\nA2\n\nA3\n\nA4\n";
const A_UPDATED: &str = "2027-01-15T07:50:00.000Z";
const B_UPDATED: &str = "2027-01-15T07:57:00.000Z";

// ---------------------------------------------------------------- 假远端与辅助

struct SharedRemote(Arc<MemoryRemote>);

impl SyncRemote for SharedRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        self.0.test_connection()
    }
    fn get_head(&self) -> Result<Option<fullfold_core::sync::HeadRef>, RemoteError> {
        self.0.get_head()
    }
    fn put_head(
        &self,
        expected: Option<&fullfold_core::sync::HeadRef>,
        new: &fullfold_core::sync::Head,
    ) -> Result<fullfold_core::sync::HeadRef, RemoteError> {
        self.0.put_head(expected, new)
    }
    fn object_exists(&self, key: &fullfold_core::sync::ObjectKey) -> Result<bool, RemoteError> {
        self.0.object_exists(key)
    }
    fn get_object(
        &self,
        key: &fullfold_core::sync::ObjectKey,
    ) -> Result<Option<Vec<u8>>, RemoteError> {
        self.0.get_object(key)
    }
    fn put_object(
        &self,
        key: &fullfold_core::sync::ObjectKey,
        bytes: &[u8],
    ) -> Result<(), RemoteError> {
        self.0.put_object(key, bytes)
    }
    fn delete_object(&self, key: &fullfold_core::sync::ObjectKey) -> Result<(), RemoteError> {
        self.0.delete_object(key)
    }
}

fn factory_for(remote: Arc<MemoryRemote>, calls: Arc<AtomicUsize>) -> RemoteFactory {
    Arc::new(move |_config, _secret| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(SharedRemote(remote.clone())))
    })
}

fn s3_config(label: &str) -> CloudConnectionConfig {
    CloudConnectionConfig::new_s3(label, "https://s3.example.com", "bucket", "auto", "fullfold")
}

fn lib_id_of(root: &Path) -> String {
    Fullfold::open(root).unwrap().info().id
}

fn capture_article(backend: &Fullfold, title: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: Some("摘要".to_string()),
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<html><body><h1>{title}</h1><p>正文</p></body></html>"),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获文章");
    assert!(report.failed.is_empty());
    assert_eq!(report.accepted, 1);
    report.items[0].clone()
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).expect("读取 JSON")).expect("解析 JSON")
}

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn find_item_dirs(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".fullfold" || name == ".tuxia" || name == "cache" || name == "staging" {
            continue;
        }
        if path.join("item.json").is_file() {
            out.push(path.clone());
        }
        find_item_dirs(&path, out);
    }
}

fn item_dir(root: &Path, id: &str) -> PathBuf {
    let mut dirs = Vec::new();
    find_item_dirs(root, &mut dirs);
    for dir in dirs {
        let item_path = dir.join("item.json");
        let Ok(bytes) = fs::read(&item_path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if value.get("id").and_then(|v| v.as_str()) == Some(id) {
            return dir;
        }
    }
    panic!("找不到条目目录 {id}");
}

fn edit_article(root: &Path, id: &str, text: &str, updated_at: &str, rev: u64) {
    let dir = item_dir(root, id);
    fs::write(dir.join("files/content.md"), text.as_bytes()).unwrap();
    let path = dir.join("item.json");
    let mut value = read_json(&path);
    let object = value.as_object_mut().unwrap();
    object.insert("updated_at".into(), serde_json::json!(updated_at));
    object.insert("rev".into(), serde_json::json!(rev));
    object.insert(
        "sha256".into(),
        serde_json::json!(fullfold_core::sync::sha256_hex(text.as_bytes())),
    );
    object.insert("bytes".into(), serde_json::json!(text.len() as u64));
    write_json(&path, &value);
}

fn clone_library_shell(from: &Path, to: &Path) {
    fs::create_dir_all(to.join(".fullfold")).unwrap();
    fs::copy(
        from.join(".fullfold").join("library.json"),
        to.join(".fullfold").join("library.json"),
    )
    .unwrap();
}

/// 测试辅助：保存连接后显式开始默认范围（模拟用户点「开始同步」）。
/// 默认范围 = 图像开、剪藏开、视频关，与旧默认上传口径一致。
fn save_and_start(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
    now_ms: i64,
) -> CloudSyncUpdate {
    save_connection_and_sync(ctx, config, secret, false, now_ms).expect("保存连接");
    start_sync(ctx, fullfold_core::sync::SyncScope::default(), now_ms)
}

/// 测试辅助：只持久化范围与 Started 门，不触发同步（用于手动控制首次同步时机）。
fn mark_scope_started(ctx: &CloudSyncContext, scope: fullfold_core::sync::SyncScope) {
    let paths = SyncPaths::for_library(&ctx.config_dir, &ctx.library_id);
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    state.sync_scope = scope;
    state.sync_start = fullfold_core::sync::SyncStartState::Started;
    state.sync_enabled = true;
    state.paused = false;
    paths.save_state(&state).unwrap();
}

fn snapshot_base(generation: u64, connection: Option<CloudConnectionConfig>) -> CloudSyncSnapshot {
    CloudSyncSnapshot {
        library_gen: generation,
        library_id: "lib_test".to_string(),
        connection,
        key_hint: None,
        enabled: true,
        paused: false,
        sync_videos: false,
        sync_scope: fullfold_core::sync::SyncScope::default(),
        sync_start: fullfold_core::sync::SyncStartState::Started,
        last_sync_ms: None,
        last_sync_summary: None,
        last_error: None,
        recent_log: Vec::new(),
        open_conflicts: Vec::new(),
        syncing: false,
        last_failure: None,
        backoff_until_ms: None,
        backoff_attempts: 0,
        skipped_oversize: Vec::new(),
    }
}

fn update_with(
    generation: u64,
    connection: Option<CloudConnectionConfig>,
    trigger: CloudSyncTrigger,
) -> CloudSyncUpdate {
    CloudSyncUpdate {
        snapshot: snapshot_base(generation, connection),
        outcome: None,
        trigger,
    }
}

fn blank_conflict() -> ConflictRecordDraft {
    ConflictRecordDraft {
        id: "cf_test".to_string(),
        item_id: "item_test".to_string(),
        path: "2026/item_test/files/content.md".to_string(),
        created_ms: NOW,
        base_text: "base".to_string(),
        ours_text: "ours".to_string(),
        theirs_text: "theirs".to_string(),
        blocks: Vec::new(),
        ours_updated_at_ms: NOW,
        theirs_updated_at_ms: NOW,
    }
}

// ---------------------------------------------------------------- 1. 凭据存储

#[test]
fn memory_secret_store_roundtrip_delete_and_redaction() {
    let store = InMemorySecretStore::new();
    let account = cloud_secret_account(Edition::Dev, "lib_abc", "conn_1");
    assert_eq!(account, "fullfold.cloud-sync.dev.lib_abc.conn_1");
    assert!(store.load(&account).unwrap().is_none());
    store
        .save(&account, "{\"secret\":\"super-secret-value\"}")
        .unwrap();
    assert_eq!(
        store.load(&account).unwrap().as_deref(),
        Some("{\"secret\":\"super-secret-value\"}")
    );
    assert_eq!(store.accounts(), vec![account.clone()]);
    let debug = format!("{store:?}");
    assert!(!debug.contains("super-secret-value"), "{debug}");
    assert!(debug.contains("entries: 1"), "{debug}");
    store.delete(&account).unwrap();
    assert!(store.load(&account).unwrap().is_none());
    store.delete(&account).unwrap();
}

#[cfg(target_os = "windows")]
#[test]
fn windows_credential_manager_roundtrip_with_unique_account_and_cleanup() {
    struct Cleanup {
        store: CloudSecretStore,
        account: String,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = self.store.delete(&self.account);
        }
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let account = format!("fullfold.cloud-sync.test.{}.{}", std::process::id(), nonce);
    let store = CloudSecretStore::new();
    let _guard = Cleanup {
        store: CloudSecretStore::new(),
        account: account.clone(),
    };
    let value =
        "{\"kind\":\"s3\",\"access_key_id\":\"alice-key\",\"secret_key\":\"test-secret-token\"}";
    store.save(&account, value).unwrap();
    assert_eq!(store.load(&account).unwrap().as_deref(), Some(value));
    let updated = "{\"kind\":\"web_dav\",\"username\":\"alice\",\"password\":\"app-pass\"}";
    store.save(&account, updated).unwrap();
    assert_eq!(store.load(&account).unwrap().as_deref(), Some(updated));
    assert!(!format!("{store:?}").contains("test-secret-token"));
    store.delete(&account).unwrap();
    assert!(store.load(&account).unwrap().is_none());
    store.delete(&account).unwrap();
}

// ---------------------------------------------------------------- 2. 连接配置与密钥

#[test]
fn connection_config_atomic_roundtrip_and_no_secrets_in_json() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path();
    let library_id = "lib_cfg";
    assert!(load_connection(config_dir, library_id).is_none());
    let config = CloudConnectionConfig::S3 {
        id: "conn_test_1".to_string(),
        label: "我的 S3".to_string(),
        endpoint: "https://r2.example.com".to_string(),
        bucket: "fullfold-bucket".to_string(),
        region: "auto".to_string(),
        prefix: "fullfold".to_string(),
        path_style: None,
    };
    save_connection(config_dir, library_id, &config).unwrap();
    assert_eq!(load_connection(config_dir, library_id), Some(config.clone()));
    let path = connection_path(config_dir, library_id);
    assert!(path
        .to_string_lossy()
        .replace('\\', "/")
        .ends_with("sync/libraries/lib_cfg/connection.json"));
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("conn_test_1"));
    assert!(raw.contains("fullfold-bucket"));
    assert!(!raw.contains("access_key_id"));
    assert!(!raw.contains("secret_key"));
    assert!(config.address_summary().contains("r2.example.com"));
    let debug = format!("{:?}", CloudSecret::s3("AKIATESTALICEKEY123", "very-secret-value"));
    assert!(!debug.contains("AKIATESTALICEKEY123"));
    assert!(!debug.contains("very-secret-value"));

    // 损坏 JSON 回退 None，不崩溃也不抛密钥。
    fs::write(&path, b"{ broken json").unwrap();
    assert!(load_connection(config_dir, library_id).is_none());
    delete_connection(config_dir, library_id).unwrap();
    assert!(!path.exists());
    assert!(load_connection(config_dir, library_id).is_none());

    // 校验：缺 scheme / 内嵌 userinfo / 类型不匹配都返回人话且不含密钥。
    let bad = CloudConnectionConfig::new_s3("x", "ftp://example.com", "b", "auto", "");
    assert!(bad.validate().is_err());
    let userinfo = CloudConnectionConfig::new_webdav("x", "https://alice:pw@dav.example.com", "/f");
    let err = userinfo.validate().unwrap_err();
    assert!(err.contains("用户名或密码"));
    assert!(!err.contains("pw"));
    assert!(!userinfo.address_summary().contains("alice:pw"));
    assert!(userinfo.address_summary().contains("<redacted>@"));
    let mismatch = CloudSecret::webdav("alice", "app-pass");
    assert!(mismatch.validate_for(CloudBackendKind::S3).is_err());
    let empty = CloudSecret::s3("", "secret-value");
    let err = empty.validate_for(CloudBackendKind::S3).unwrap_err();
    assert!(err.contains("Access Key ID") && !err.contains("secret-value"));
}

#[test]
fn secret_payload_roundtrip_and_debug_redacted() {
    for secret in [
        CloudSecret::s3("alice-key", "secret-one"),
        CloudSecret::webdav("alice", "app-password"),
        CloudSecret::self_hosted("conn-key"),
    ] {
        let raw = secret.to_store_string().unwrap();
        assert_eq!(CloudSecret::from_store_str(&raw).unwrap(), secret);
        let debug = format!("{secret:?}");
        assert!(!debug.contains("secret-one"));
        assert!(!debug.contains("app-password"));
        assert!(!debug.contains("conn-key"));
        secret.validate_for(secret.kind()).unwrap();
    }
    assert!(CloudSecret::from_store_str("not-json").is_err());
    assert!(CloudSecret::from_store_str("{\"kind\":\"unknown\"}").is_err());
}

// ---------------------------------------------------------------- 3. 状态机

#[test]
fn status_derivation_covers_all_states_and_precedence() {
    let connection = Some(s3_config("测试"));
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_status".to_string()));
    let generation = state.library_gen;

    // 未连接 → Disabled
    state.apply_update(update_with(generation, None, CloudSyncTrigger::Refresh), NOW);
    assert_eq!(state.status, CloudSyncStatus::Disabled);

    // 已连接、无错误 → Synced
    state.apply_update(
        update_with(generation, connection.clone(), CloudSyncTrigger::Refresh),
        NOW,
    );
    assert_eq!(state.status, CloudSyncStatus::Synced);

    // 派发同步请求即进入 Syncing；回包收尾回到常态
    assert!(state.mark_sync_started(generation, false));
    assert_eq!(state.status, CloudSyncStatus::Syncing);
    state.apply_update(
        update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync),
        NOW,
    );
    assert_eq!(state.status, CloudSyncStatus::Synced);

    // 本地待同步改动 → OfflineStaged；自动同步成功后清除。
    assert!(state.note_local_change());
    assert_eq!(state.status, CloudSyncStatus::OfflineStaged);
    state.mark_sync_started(generation, false);
    let mut success = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
    success.outcome = Some(fullfold_app::bg::cloud_sync::CloudSyncOutcomeSummary {
        kind: CloudSyncOutcomeKind::Uploaded,
        summary: "已上传 1 项".to_string(),
        seq: Some(2),
        conflicts: 0,
    });
    assert!(state.apply_update(success, NOW));
    assert!(!state.pending_local_change);
    assert_eq!(state.status, CloudSyncStatus::Synced);

    // 冲突 → Conflict（优先于瞬时错误）
    let mut conflict = update_with(generation, connection.clone(), CloudSyncTrigger::Refresh);
    conflict.snapshot.open_conflicts = vec![blank_conflict()];
    state.apply_update(conflict, NOW);
    assert_eq!(state.status, CloudSyncStatus::Conflict);
    assert!(state.sidebar_indicator().needs_attention);

    // 瞬时失败 → OfflineStaged，且可退避
    let mut transient = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
    transient.snapshot.last_failure = Some(CloudFailure {
        kind: CloudFailureKind::Transient,
        message: "网络不通".to_string(),
        retryable: true,
    });
    transient.snapshot.backoff_until_ms = Some(NOW + 10_000);
    state.apply_update(transient, NOW);
    assert_eq!(state.status, CloudSyncStatus::OfflineStaged);
    assert!(state.backoff_active(NOW + 5_000));
    assert!(!state.backoff_active(NOW + 10_000));

    // Auth → AuthExpired；Quota → QuotaFull；其它 → Error(人话)
    for (kind, expected) in [
        (CloudFailureKind::Auth, CloudSyncStatus::AuthExpired),
        (CloudFailureKind::Quota, CloudSyncStatus::QuotaFull),
        (
            CloudFailureKind::Other,
            CloudSyncStatus::Error("配置有误".to_string()),
        ),
    ] {
        let mut update = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
        update.snapshot.last_failure = Some(CloudFailure {
            kind,
            message: "配置有误".to_string(),
            retryable: false,
        });
        state.apply_update(update, NOW);
        assert_eq!(state.status, expected);
        assert!(state.sidebar_indicator().needs_attention);
    }

    // 暂停 → Paused（即使仍有旧错误）；禁用 → Disabled
    let mut paused = update_with(generation, connection.clone(), CloudSyncTrigger::SetOptions);
    paused.snapshot.paused = true;
    paused.snapshot.last_failure = Some(CloudFailure::auth("密钥失效"));
    state.apply_update(paused, NOW);
    assert_eq!(state.status, CloudSyncStatus::Paused);

    let mut disabled = update_with(generation, connection, CloudSyncTrigger::SetOptions);
    disabled.snapshot.enabled = false;
    state.apply_update(disabled, NOW);
    assert_eq!(state.status, CloudSyncStatus::Disabled);

    // 纯函数直测
    let synced = derive_status(&CloudStatusInput {
        connected: true,
        enabled: true,
        paused: false,
        syncing: false,
        open_conflicts: 0,
        pending_local_change: false,
        skipped_oversize: 0,
        last_failure: None,
    });
    assert_eq!(synced, CloudSyncStatus::Synced);
    assert!(sidebar_indicator(&CloudSyncStatus::Error("x".into())).needs_attention);
}

#[test]
fn generation_isolation_discards_stale_updates() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_a".to_string()));
    let old_gen = state.library_gen;
    state.apply_update(
        update_with(old_gen, Some(s3_config("旧库")), CloudSyncTrigger::Refresh),
        NOW,
    );
    assert_eq!(state.status, CloudSyncStatus::Synced);

    let old_timer_generation = state.timer_generation_bump();
    let old_local_generation = {
        assert!(state.note_local_change());
        state.local_change_generation
    };
    state.reset_for_library(Some("lib_b".to_string()));
    let new_gen = state.library_gen;
    assert_ne!(old_gen, new_gen);
    assert_eq!(state.status, CloudSyncStatus::Disabled);
    assert_ne!(state.timer_generation, old_timer_generation, "旧定时回调必须失效");
    assert_ne!(
        state.local_change_generation, old_local_generation,
        "旧防抖回调必须失效"
    );

    // 旧代次回包被丢弃，不污染新库状态。
    let mut stale = update_with(old_gen, Some(s3_config("旧库")), CloudSyncTrigger::Refresh);
    stale.snapshot.library_id = "lib_a".to_string();
    stale.snapshot.last_failure = Some(CloudFailure::auth("旧库错误"));
    assert!(!state.apply_update(stale, NOW));
    assert!(state.connection.is_none());
    assert_eq!(state.status, CloudSyncStatus::Disabled);
    assert_eq!(state.library_id.as_deref(), Some("lib_b"));

    let mut fresh = update_with(new_gen, Some(s3_config("新库")), CloudSyncTrigger::Refresh);
    fresh.snapshot.library_id = "lib_b".to_string();
    assert!(state.apply_update(fresh, NOW));
    assert_eq!(state.status, CloudSyncStatus::Synced);

    // 测试/历史/解决结果同样按代次过滤。
    assert!(!state.apply_test_result(old_gen, Ok("旧".into())));
    assert!(state.test_feedback.is_none());
    assert!(state.apply_test_result(new_gen, Ok("连接成功".into())));
    assert_eq!(state.test_feedback.as_ref().map(|f| f.ok), Some(true));
    assert!(!state.apply_history(old_gen, Ok(Vec::new())));
    assert!(state.apply_history(new_gen, Err("网络错误".into())));
    assert_eq!(state.history_error.as_deref(), Some("网络错误"));
}

#[test]
fn tick_schedule_is_deterministic_and_foreground_recovers_network_failure() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_timer".to_string()));
    let generation = state.library_gen;
    state.apply_update(
        update_with(generation, Some(s3_config("t")), CloudSyncTrigger::Refresh),
        NOW,
    );
    state.set_foreground(true);
    state.next_tick_at_ms = None;
    let foreground = state.next_tick_delay_ms(NOW).unwrap();
    assert!((60_000..=120_000).contains(&foreground));
    let due = state.next_tick_at_ms.unwrap();
    assert!(!state.tick_due(due - 1));
    assert!(state.tick_due(due));
    assert!(state.next_tick_at_ms.is_none());

    // 后台间隔更慢
    state.set_foreground(false);
    state.next_tick_at_ms = None;
    let background = state.next_tick_delay_ms(NOW).unwrap();
    assert!((300_000..=420_000).contains(&background));
    assert!(background > foreground);

    // 相同输入确定复现间隔
    state.next_tick_at_ms = None;
    let background_again = state.next_tick_delay_ms(NOW).unwrap();
    assert_eq!(background, background_again);

    // 退避未到期：tick_due 不触发并清计划
    state.set_foreground(true);
    state.next_tick_at_ms = None;
    let due = NOW + state.next_tick_delay_ms(NOW).unwrap() as i64;
    let mut failed = update_with(generation, Some(s3_config("t")), CloudSyncTrigger::AutoSync);
    failed.snapshot.last_failure = Some(CloudFailure {
        kind: CloudFailureKind::Transient,
        message: "网络不通".to_string(),
        retryable: true,
    });
    failed.snapshot.backoff_until_ms = Some(due + 10_000);
    state.apply_update(failed, NOW);
    state.next_tick_at_ms = Some(due);
    assert!(!state.tick_due(due));
    assert!(state.next_tick_at_ms.is_none());

    // 回前台遇到网络错误：清退避并建议立即重试
    state.backoff_until = Some(due + 60_000);
    let action = state.take_foreground_action(due + 1_000);
    assert_eq!(action, Some(CloudForegroundAction::RetryNow));
    assert!(state.backoff_until.is_none());

    // 暂停时定时器停止
    state.paused = true;
    state.recompute_status();
    assert!(state.next_tick_delay_ms(NOW).is_none());
}

// ---------------------------------------------------------------- 4. 退避与零网络

#[test]
fn backoff_respects_retry_after() {
    let error = fullfold_core::sync::SyncError::Remote(RemoteError::new(
        RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(45)),
        },
    ));
    let seed = backoff_seed("lib_backoff", 0);
    let (until, attempts) = next_backoff_until(NOW, 0, Some(&error), seed);
    assert_eq!(attempts, 1);
    let expected = BackoffPolicy::default().next_delay(0, Some(&error), seed);
    assert_eq!(until - NOW, expected.as_millis() as i64);
    assert!(expected >= Duration::from_secs(45));

    // 网络断线与 5xx 按指数退避（第 2 次尝试）并随尝试次数增长。
    for kind in [RemoteErrorKind::Network, RemoteErrorKind::Server { status: 503 }] {
        let error = fullfold_core::sync::SyncError::Remote(RemoteError::new(kind));
        let seed = backoff_seed("lib_backoff", 2);
        let (until, attempts) = next_backoff_until(NOW, 2, Some(&error), seed);
        assert_eq!(attempts, 3);
        let expected = BackoffPolicy::default().next_delay(2, Some(&error), seed);
        assert_eq!(until - NOW, expected.as_millis() as i64);
        assert!(expected > Duration::from_secs(2));
    }

    // 鉴权失败不重试（retryable=false）。
    let auth = fullfold_core::sync::SyncError::Remote(RemoteError::new(RemoteErrorKind::Auth));
    let failure = fullfold_app::bg::cloud_sync::classify_sync_error(SyncBackend::S3, &auth);
    assert_eq!(failure.kind, CloudFailureKind::Auth);
    assert!(!failure.retryable);
}

#[test]
fn runner_backoff_pause_zero_network_and_manual_reset() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "退避测试", BASE_TEXT);
    let library_id = backend.info().id;

    let remote = Arc::new(MemoryRemote::new());
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemorySecretStore::new());
    let ctx = CloudSyncContext::new(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        Edition::Dev,
        "测试设备",
        store.clone(),
        factory_for(remote.clone(), factory_calls.clone()),
    );
    let config = s3_config("测试 S3");
    let secret = CloudSecret::s3("alice-key", "secret-value");

    // 未连接时刷新不联网。
    let refreshed = refresh(&ctx, NOW);
    assert!(refreshed.snapshot.connection.is_none());
    assert_eq!(factory_calls.load(Ordering::SeqCst), 0);

    // 保存连接并首次同步（上传）。
    let saved = save_connection_and_sync(&ctx, &config, &secret, false, NOW).unwrap();
    assert_eq!(saved.trigger, CloudSyncTrigger::SaveConnection);
    assert!(saved.outcome.is_none(), "新连接保存后先待选范围，不自动上传");
    assert_eq!(saved.snapshot.sync_start, fullfold_core::sync::SyncStartState::NotStarted);
    let saved = start_sync(&ctx, fullfold_core::sync::SyncScope::default(), NOW);
    assert_eq!(
        saved.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1);

    // 关闭同步：零网络请求、状态 Disabled。
    let disabled = set_options(&ctx, false, false, false, NOW + 10);
    assert!(!disabled.snapshot.enabled);
    let calls_before = factory_calls.load(Ordering::SeqCst);
    let head_calls_before = remote.get_head_calls();
    let off_sync = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW + 20);
    assert_eq!(
        off_sync.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Disabled)
    );
    assert_eq!(factory_calls.load(Ordering::SeqCst), calls_before);
    assert_eq!(remote.get_head_calls(), head_calls_before);

    // 暂停：零网络请求、状态 Paused。
    let paused = set_options(&ctx, true, true, false, NOW + 30);
    assert!(paused.snapshot.paused);
    let head_calls_before = remote.get_head_calls();
    let paused_sync = sync_now(&ctx, false, CloudSyncTrigger::AutoSync, NOW + 40);
    assert_eq!(
        paused_sync.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Paused)
    );
    assert_eq!(remote.get_head_calls(), head_calls_before);
    assert_eq!(factory_calls.load(Ordering::SeqCst), calls_before);

    // 恢复：触发一次同步并清除暂停。
    let resumed = set_options(&ctx, true, false, false, NOW + 50);
    assert!(!resumed.snapshot.paused);
    assert!(resumed.outcome.is_some());
    assert!(factory_calls.load(Ordering::SeqCst) > calls_before);

    // 429 + Retry-After：记录退避，退避未到不请求。
    remote.set_rate_limit(1, Some(Duration::from_secs(45)));
    let limited = sync_now(&ctx, false, CloudSyncTrigger::AutoSync, NOW + 100);
    let failure = limited.snapshot.last_failure.clone().expect("应记录失败");
    assert_eq!(failure.kind, CloudFailureKind::Transient);
    let backoff_until = limited.snapshot.backoff_until_ms.expect("应记录退避");
    assert!(backoff_until >= NOW + 100 + 45_000, "退避需尊重 Retry-After");
    assert_eq!(limited.snapshot.backoff_attempts, 1);

    let head_calls_in_backoff = remote.get_head_calls();
    let factory_in_backoff = factory_calls.load(Ordering::SeqCst);
    let skipped = sync_now(&ctx, false, CloudSyncTrigger::AutoSync, NOW + 200);
    assert!(skipped.outcome.is_none());
    assert_eq!(remote.get_head_calls(), head_calls_in_backoff);
    assert_eq!(factory_calls.load(Ordering::SeqCst), factory_in_backoff);

    // 手动 SyncNow 重置退避立即尝试并成功清除全部失败/退避记录。
    let manual = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW + 300);
    assert!(manual.snapshot.last_failure.is_none());
    assert!(manual.snapshot.backoff_until_ms.is_none());
    assert_eq!(manual.snapshot.backoff_attempts, 0);
    assert!(manual.outcome.is_some());

    // 配额与鉴权失败分别映射且不自动退避。
    remote.fail_next(RemoteError::new(RemoteErrorKind::QuotaExceeded));
    let quota = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW + 400);
    assert_eq!(
        quota.snapshot.last_failure.as_ref().map(|f| f.kind),
        Some(CloudFailureKind::Quota)
    );
    assert!(quota.snapshot.backoff_until_ms.is_none());
    remote.fail_next(RemoteError::new(RemoteErrorKind::Auth));
    let auth = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW + 500);
    assert_eq!(
        auth.snapshot.last_failure.as_ref().map(|f| f.kind),
        Some(CloudFailureKind::Auth)
    );
    assert!(auth.snapshot.backoff_until_ms.is_none());

    // 断开连接：删除配置与凭据，保留图库数据。
    let account = cloud_secret_account(Edition::Dev, &library_id, config.id());
    let off = disconnect(&ctx, NOW + 600);
    assert!(off.snapshot.connection.is_none());
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.load(&account).unwrap().is_none());
    assert!(root.join(".fullfold").join("library.json").is_file());
}

#[test]
fn connection_test_and_self_hosted_message() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let ctx = CloudSyncContext::new(
        root,
        tmp.path().join("config"),
        library_id,
        1,
        Edition::Dev,
        "测试设备",
        Arc::new(InMemorySecretStore::new()),
        factory_for(remote.clone(), calls.clone()),
    );
    let config = s3_config("测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    assert_eq!(
        test_connection(&ctx, &config, &secret).unwrap(),
        "连接成功，可以开始同步了。"
    );
    assert_eq!(remote.test_connection_calls(), 1);
    remote.fail_next(RemoteError::new(RemoteErrorKind::Auth));
    let err = test_connection(&ctx, &config, &secret).unwrap_err();
    assert!(err.contains("密钥"), "{err}");
    assert!(!err.contains("secret-value"));

    // 自部署分支：已接入真实远端工厂（工厂构造成功且不泄露连接密钥）；
    // 凭据类型不匹配明确失败。
    let self_hosted = CloudConnectionConfig::new_self_hosted("自部署", "https://sync.example.com");
    let conn_key = CloudSecret::self_hosted("qk_example_key_1234");
    let built = build_remote(&self_hosted, &conn_key).expect("自部署远端应可构造");
    drop(built);
    assert!(!format!("{conn_key:?}").contains("qk_example_key_1234"));
    assert!(build_remote(&self_hosted, &secret).is_err());
}

// ---------------------------------------------------------------- 5. 冲突解决→撤销→收敛

#[test]
fn conflict_resolve_undo_and_sync_converge_via_runner() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        capture_article(&backend, "冲突文章", BASE_TEXT)
    };
    let library_id = lib_id_of(&root_a);
    let engine_a = SyncEngine::open(&root_a, &config_a, "A 设备").unwrap();
    engine_a.start_sync_scope(fullfold_core::sync::SyncScope::default()).unwrap();
    assert_eq!(
        engine_a.sync_once(remote.as_ref(), NOW).unwrap().status,
        SyncOutcomeStatus::Uploaded { seq: 1 }
    );
    clone_library_shell(&root_a, &root_b);

    // B 通过应用层执行器保存连接并首次同步（下载 seq1）。
    let store = Arc::new(InMemorySecretStore::new());
    let ctx_b = CloudSyncContext::new(
        root_b.clone(),
        config_b.clone(),
        library_id.clone(),
        7,
        Edition::Dev,
        "测试设备",
        store.clone(),
        factory_for(remote.clone(), calls.clone()),
    );
    let config = s3_config("测试 S3");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    let saved = save_and_start(&ctx_b, &config, &secret, NOW + 100);
    assert!(saved.outcome.is_some());
    assert_eq!(saved.snapshot.open_conflicts.len(), 0);
    let seq_initial = remote.head().expect("首次同步后应有远端头部").head.seq;

    // 双方离线修改：A 先上传，B 合并产生冲突。
    edit_article(&root_a, &id, THEIRS_TEXT, A_UPDATED, 3);
    edit_article(&root_b, &id, OURS_TEXT, B_UPDATED, 3);
    let out_a2 = engine_a.sync_once(remote.as_ref(), NOW + 200).unwrap();
    let seq_a2 = match out_a2.status {
        SyncOutcomeStatus::Uploaded { seq } | SyncOutcomeStatus::Merged { seq } => seq,
        other => panic!("A 第二次同步应上传/合并新提交，实际 {other:?}"),
    };
    assert_eq!(seq_a2, seq_initial + 1);
    let engine_b = SyncEngine::open(&root_b, &config_b, "测试设备").unwrap();
    engine_b.start_sync_scope(fullfold_core::sync::SyncScope::default()).unwrap();
    let out_b2 = engine_b.sync_once(remote.as_ref(), NOW + 300).unwrap();
    assert_eq!(out_b2.conflicts.len(), 1);
    let draft = out_b2.conflicts[0].clone();
    let seq_after_conflict = remote.head().unwrap().head.seq;
    assert_eq!(seq_after_conflict, seq_initial + 2);

    // 应用层刷新立即看到冲突列表。
    let listed = refresh(&ctx_b, NOW + 400);
    assert_eq!(listed.snapshot.open_conflicts.len(), 1);
    assert_eq!(listed.snapshot.open_conflicts[0].id, draft.id);
    let detail = conflict_detail(&ctx_b, &draft.id).unwrap().expect("应读取冲突详情");
    assert!(detail.open);
    assert_eq!(detail.record.id, draft.id);
    assert!(conflict_detail(&ctx_b, "cf_missing").unwrap().is_none());

    // 解决后本地列表清空；10 秒内撤销恢复开放冲突；再解决并同步收敛。
    let t0 = NOW + 1_000;
    let resolution = resolve_conflict(&ctx_b, &draft.id, ConflictChoice::UseTheirs, t0).unwrap();
    assert_eq!(resolution.choice, ConflictChoice::UseTheirs);
    assert!(refresh(&ctx_b, t0 + 10).snapshot.open_conflicts.is_empty());

    let (undone, undo_update) =
        undo_resolution_and_refresh(&ctx_b, &resolution.undo_token, t0 + 3_000);
    assert!(undone.unwrap());
    let undo_update = undo_update.unwrap();
    assert_eq!(undo_update.snapshot.open_conflicts.len(), 1);
    assert_eq!(undo_update.snapshot.open_conflicts[0].id, draft.id);

    let (resolved, converged) =
        resolve_conflict_and_sync(&ctx_b, &draft.id, ConflictChoice::KeepLocal, t0 + 4_000);
    let resolved = resolved.unwrap();
    assert_eq!(resolved.choice, ConflictChoice::KeepLocal);
    let converged = converged.expect("解决后应触发同步");
    assert!(converged.snapshot.open_conflicts.is_empty());
    assert!(converged.snapshot.last_failure.is_none());
    assert!(converged.outcome.is_some());
    assert_eq!(converged.trigger, CloudSyncTrigger::ResolveConflict);
    let seq_after_resolve = seq_after_conflict + 1;
    assert_eq!(remote.head().unwrap().head.seq, seq_after_resolve);

    // A 下一次同步拉回 B 选择的本机版本。
    let out_a3 = engine_a.sync_once(remote.as_ref(), t0 + 5_000).unwrap();
    assert_eq!(
        out_a3.status,
        SyncOutcomeStatus::Downloaded {
            seq: seq_after_resolve
        }
    );
    let content_a = fs::read_to_string(item_dir(&root_a, &id).join("files/content.md")).unwrap();
    assert_eq!(content_a, OURS_TEXT);

    // 版本历史：远端沿提交链回溯 + 本地索引都可用。
    let remote_history = history(&ctx_b, true, t0 + 6_000).unwrap();
    assert!(!remote_history.is_empty());
    assert!(remote_history.iter().any(|entry| entry.current));
    let local_history = history(&ctx_b, false, t0 + 6_000).unwrap();
    assert!(local_history.len() >= 2, "本地历史应至少包含 2 个提交");

    // 恢复历史版本走执行器（恢复成功会写新提交并更新状态）。
    let oldest = remote_history
        .iter()
        .filter(|entry| !entry.current)
        .last()
        .expect("应有历史提交")
        .commit
        .clone();
    let (restore_update, restore_result) = fullfold_app::bg::cloud_sync::restore_version(
        &ctx_b,
        &oldest,
        t0 + 7_000,
    );
    assert!(restore_result.is_ok(), "{restore_result:?}");
    assert!(restore_update.outcome.is_some());
}

// ---------------------------------------------------------------- 6. 盲审阻断回归

fn state_of(ctx: &CloudSyncContext) -> fullfold_core::sync::LibrarySyncState {
    SyncPaths::for_library(&ctx.config_dir, &ctx.library_id)
        .load_state()
        .unwrap()
}

fn connected_ctx(
    root: PathBuf,
    config_dir: PathBuf,
    library_id: String,
    generation: u64,
    store: Arc<dyn SecretStore>,
    remote: Arc<MemoryRemote>,
    calls: Arc<AtomicUsize>,
) -> CloudSyncContext {
    CloudSyncContext::new(
        root,
        config_dir,
        library_id,
        generation,
        Edition::Dev,
        "测试设备",
        store,
        factory_for(remote, calls),
    )
}

#[test]
fn idle_tick_checks_only_remote_head_and_head_change_triggers_full_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let root_b = tmp.path().join("library_b");
    let config_dir = tmp.path().join("config");
    let config_dir_b = tmp.path().join("config_b");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "本地条目", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemorySecretStore::new());
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls.clone(),
    );
    let config = s3_config("空闲 tick");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_and_start(&ctx, &config, &secret, NOW);
    let state_a = state_of(&ctx);
    let head_before = state_a.last_head.clone().expect("初始同步应保存 last_head");
    let log_len = state_a.log.len();

    // 空闲 tick：仅 1 次轻量 get_head，不下载/上传对象、不触发全量同步。
    let remote_gets = remote.get_object_calls();
    let remote_puts = remote.put_object_calls();
    let head_calls = remote.get_head_calls();
    let head_puts = remote.put_head_calls();
    let idle = tick(&ctx, false, false, NOW + 100);
    assert_eq!(idle.snapshot.library_gen, 1);
    assert_eq!(idle.snapshot.last_sync_ms, Some(NOW + 100));
    assert_eq!(
        idle.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::UpToDate)
    );
    assert_eq!(remote.get_head_calls(), head_calls + 1, "空闲 tick 只发一次 head 请求");
    assert_eq!(remote.get_object_calls(), remote_gets, "空闲 tick 不得全量扫描/下载");
    assert_eq!(remote.put_object_calls(), remote_puts);
    assert_eq!(remote.put_head_calls(), head_puts);
    let state_idle = state_of(&ctx);
    assert_eq!(state_idle.log.len(), log_len, "空闲检查不追加同步日志");
    assert_eq!(state_idle.last_head, Some(head_before.clone()));
    assert_eq!(state_idle.last_sync_ms, Some(NOW + 100));
    // 轻量 tick 回包不标记 syncing/busy。
    let mut ui_state = CloudSyncState::new();
    ui_state.reset_for_library(Some(library_id.clone()));
    ui_state.library_gen = 1;
    assert!(ui_state.apply_update(idle, NOW + 100));
    assert!(!ui_state.busy);
    assert_eq!(ui_state.status, CloudSyncStatus::Synced);

    // 另一台设备推送新提交 → 远端 head 变化。
    clone_library_shell(&root, &root_b);
    let backend_b = Fullfold::open(&root_b).unwrap();
    let new_item = capture_article(&backend_b, "远端新条目", BASE_TEXT);
    let remote_b = remote.clone();
    let store_b = Arc::new(InMemorySecretStore::new());
    let calls_b = Arc::new(AtomicUsize::new(0));
    let ctx_b = connected_ctx(
        root_b.clone(),
        config_dir_b.clone(),
        library_id.clone(),
        9,
        store_b.clone(),
        remote_b.clone(),
        calls_b.clone(),
    );
    save_connection(&config_dir_b, &library_id, &config).unwrap();
    let account_b = cloud_secret_account(Edition::Dev, &library_id, config.id());
    store_b
        .save(&account_b, &secret.to_store_string().unwrap())
        .unwrap();
    let paths_b = SyncPaths::for_library(&config_dir_b, &library_id);
    let mut state_b = LibrarySyncState::new(library_id.clone());
    state_b.sync_start = fullfold_core::sync::SyncStartState::Started;
    paths_b.save_state(&state_b).unwrap();
    let pushed = sync_now(&ctx_b, true, CloudSyncTrigger::ManualSync, NOW + 150);
    assert!(pushed.outcome.is_some());
    let head_after_b = state_of(&ctx_b).last_head.unwrap();
    assert_ne!(head_after_b, head_before);

    // A 的轻量 tick 发现 head 不同 → 走全量同步拉取新条目。
    let gets_before_change = remote.get_object_calls();
    let changed = tick(&ctx, false, false, NOW + 200);
    assert!(remote.get_object_calls() > gets_before_change, "head 变化应触发全量同步");
    assert!(changed.outcome.is_some());
    let state_changed = state_of(&ctx);
    assert_eq!(state_changed.last_head, Some(head_after_b));
    item_dir(&root, &new_item);
    assert!(calls.load(Ordering::SeqCst) >= 3);
}

#[test]
fn local_changes_during_inflight_sync_schedule_followup_and_failure_keeps_pending() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_dirty".to_string()));
    let generation = state.library_gen;
    let connection = Some(s3_config("脏改动"));
    state.apply_update(
        update_with(generation, connection.clone(), CloudSyncTrigger::Refresh),
        NOW,
    );

    // 同步在飞期间连续两次本地改动：不被丢弃，完成后再安排短防抖补同步。
    assert!(state.mark_sync_started(generation, false));
    assert!(state.note_local_change());
    assert!(state.note_local_change());
    let dirty_generation = state.local_change_generation;
    let mut completed = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
    completed.outcome = Some(fullfold_app::bg::cloud_sync::CloudSyncOutcomeSummary {
        kind: CloudSyncOutcomeKind::Uploaded,
        summary: "已上传旧代次".to_string(),
        seq: Some(1),
        conflicts: 0,
    });
    assert!(state.apply_update(completed, NOW));
    assert!(!state.syncing);
    assert!(state.pending_local_change, "未覆盖最新改动的成功回包不得清 pending");
    assert_eq!(
        state.followup_delay_ms(NOW),
        Some(fullfold_app::bg::cloud_sync::LOCAL_CHANGE_DEBOUNCE_MS)
    );
    assert!(!state.should_flush_local_change(dirty_generation - 1, NOW));
    // 后续合并同步覆盖最新改动后才清 pending。
    assert!(state.mark_sync_started(generation, false));
    assert_eq!(state.last_dispatched_change_gen, dirty_generation);
    let mut followup = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
    followup.outcome = Some(fullfold_app::bg::cloud_sync::CloudSyncOutcomeSummary {
        kind: CloudSyncOutcomeKind::Uploaded,
        summary: "已补传最新改动".to_string(),
        seq: Some(2),
        conflicts: 0,
    });
    assert!(state.apply_update(followup, NOW + 2_000));
    assert!(!state.pending_local_change);
    assert_eq!(state.followup_delay_ms(NOW + 2_000), None);

    // 同步期间失败：pending 保留，按退避到期安排重试（不早于短防抖）。
    assert!(state.mark_sync_started(generation, false));
    assert!(state.note_local_change());
    let failed_generation = state.local_change_generation;
    let mut failed = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
    failed.snapshot.last_failure = Some(CloudFailure {
        kind: CloudFailureKind::Transient,
        message: "网络不通".to_string(),
        retryable: true,
    });
    failed.snapshot.backoff_until_ms = Some(NOW + 10_000);
    assert!(state.apply_update(failed, NOW));
    assert!(state.pending_local_change);
    assert_eq!(state.followup_delay_ms(NOW), Some(10_000));
    assert_eq!(state.followup_delay_ms(NOW + 8_000), Some(2_000));
    assert_eq!(
        state.followup_delay_ms(NOW + 9_500),
        Some(fullfold_app::bg::cloud_sync::LOCAL_CHANGE_DEBOUNCE_MS)
    );
    assert!(!state.should_flush_local_change(failed_generation, NOW + 9_000));
    assert!(state.should_flush_local_change(failed_generation, NOW + 10_000));
    assert!(state.mark_sync_started(generation, false));
    let mut recovered = update_with(generation, connection.clone(), CloudSyncTrigger::AutoSync);
    recovered.outcome = Some(fullfold_app::bg::cloud_sync::CloudSyncOutcomeSummary {
        kind: CloudSyncOutcomeKind::Uploaded,
        summary: "重试成功".to_string(),
        seq: Some(3),
        conflicts: 0,
    });
    assert!(state.apply_update(recovered, NOW + 10_500));
    assert!(!state.pending_local_change);

    // 不可重试失败：pending 保留但不自动打网络。
    state.mark_sync_started(generation, false);
    assert!(state.note_local_change());
    let mut auth_failed = update_with(generation, connection, CloudSyncTrigger::AutoSync);
    auth_failed.snapshot.last_failure = Some(CloudFailure::auth("密钥失效"));
    assert!(state.apply_update(auth_failed, NOW + 11_000));
    assert!(state.pending_local_change);
    assert_eq!(state.followup_delay_ms(NOW + 11_000), None);
}

// 模拟慢远端：进入 get_head 后阻塞，直到测试放行。
#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    cv: Condvar,
}

impl Gate {
    fn wait_entered(&self, timeout: Duration) -> bool {
        let mut state = self.state.lock().unwrap();
        let deadline = Instant::now() + timeout;
        while !state.0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (guard, _) = self.cv.wait_timeout(state, remaining).unwrap();
            state = guard;
        }
        true
    }

    fn enter_and_block(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = true;
        self.cv.notify_all();
        while !state.1 {
            state = self.cv.wait(state).unwrap();
        }
    }

    fn release(&self) {
        let mut state = self.state.lock().unwrap();
        state.1 = true;
        self.cv.notify_all();
    }
}

struct SlowRemote {
    inner: Arc<MemoryRemote>,
    gate: Arc<Gate>,
}

impl SlowRemote {
    fn gated<T>(&self, op: impl FnOnce(&MemoryRemote) -> Result<T, RemoteError>) -> Result<T, RemoteError> {
        self.gate.enter_and_block();
        op(self.inner.as_ref())
    }
}

impl SyncRemote for SlowRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        self.gated(|inner| inner.test_connection())
    }
    fn get_head(&self) -> Result<Option<fullfold_core::sync::HeadRef>, RemoteError> {
        self.gated(|inner| inner.get_head())
    }
    fn put_head(
        &self,
        expected: Option<&fullfold_core::sync::HeadRef>,
        new: &fullfold_core::sync::Head,
    ) -> Result<fullfold_core::sync::HeadRef, RemoteError> {
        self.gated(|inner| inner.put_head(expected, new))
    }
    fn object_exists(&self, key: &fullfold_core::sync::ObjectKey) -> Result<bool, RemoteError> {
        self.gated(|inner| inner.object_exists(key))
    }
    fn get_object(
        &self,
        key: &fullfold_core::sync::ObjectKey,
    ) -> Result<Option<Vec<u8>>, RemoteError> {
        self.gated(|inner| inner.get_object(key))
    }
    fn put_object(
        &self,
        key: &fullfold_core::sync::ObjectKey,
        bytes: &[u8],
    ) -> Result<(), RemoteError> {
        self.gated(|inner| inner.put_object(key, bytes))
    }
    fn delete_object(&self, key: &fullfold_core::sync::ObjectKey) -> Result<(), RemoteError> {
        self.gated(|inner| inner.delete_object(key))
    }
}

#[derive(Default)]
struct SinkBuf {
    msgs: Mutex<Vec<Msg>>,
    cv: Condvar,
}

impl SinkBuf {
    fn push(&self, msg: Msg) {
        self.msgs.lock().unwrap().push(msg);
        self.cv.notify_all();
    }

    fn wait_snapshot_gen(&self, generation: u64, timeout: Duration) -> bool {
        let mut msgs = self.msgs.lock().unwrap();
        let deadline = Instant::now() + timeout;
        loop {
            let found = msgs.iter().any(|msg| match msg {
                Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)) => {
                    update.snapshot.library_gen == generation
                }
                _ => false,
            });
            if found {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (guard, _) = self.cv.wait_timeout(msgs, remaining).unwrap();
            msgs = guard;
        }
    }

    fn snapshot_count(&self, generation: u64) -> usize {
        self.msgs
            .lock()
            .unwrap()
            .iter()
            .filter(|msg| match msg {
                Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)) => {
                    update.snapshot.library_gen == generation
                }
                _ => false,
            })
            .count()
    }
}

struct SharedTargets {
    root_a: PathBuf,
    root_b: PathBuf,
    config_a: PathBuf,
    config_b: PathBuf,
    lib_a: String,
    lib_b: String,
    store_a: Arc<InMemorySecretStore>,
    store_b: Arc<InMemorySecretStore>,
    config: CloudConnectionConfig,
    secret: CloudSecret,
}

fn prepare_two_libraries(tmp: &Path) -> SharedTargets {
    let root_a = tmp.join("lib_a");
    let root_b = tmp.join("lib_b");
    let config_a = tmp.join("cfg_a");
    let config_b = tmp.join("cfg_b");
    let backend_a = Fullfold::open(&root_a).unwrap();
    capture_article(&backend_a, "A", BASE_TEXT);
    let lib_a = backend_a.info().id;
    let backend_b = Fullfold::open(&root_b).unwrap();
    capture_article(&backend_b, "B", BASE_TEXT);
    let lib_b = backend_b.info().id;
    let store_a = Arc::new(InMemorySecretStore::new());
    let store_b = Arc::new(InMemorySecretStore::new());
    let config = s3_config("调度测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    let remote_a = Arc::new(MemoryRemote::new());
    let remote_b = Arc::new(MemoryRemote::new());
    let ctx_a = connected_ctx(
        root_a.clone(),
        config_a.clone(),
        lib_a.clone(),
        1,
        store_a.clone(),
        remote_a,
        Arc::new(AtomicUsize::new(0)),
    );
    save_and_start(&ctx_a, &config, &secret, NOW);
    let ctx_b = connected_ctx(
        root_b.clone(),
        config_b.clone(),
        lib_b.clone(),
        2,
        store_b.clone(),
        remote_b,
        Arc::new(AtomicUsize::new(0)),
    );
    save_and_start(&ctx_b, &config, &secret, NOW);
    SharedTargets {
        root_a,
        root_b,
        config_a,
        config_b,
        lib_a,
        lib_b,
        store_a,
        store_b,
        config,
        secret,
    }
}

fn scheduler_factory(
    targets: &SharedTargets,
    gate_a: Arc<Gate>,
) -> (CloudContextFactory, Arc<SinkBuf>) {
    let root_a = targets.root_a.clone();
    let root_b = targets.root_b.clone();
    let config_a = targets.config_a.clone();
    let config_b = targets.config_b.clone();
    let lib_a = targets.lib_a.clone();
    let lib_b = targets.lib_b.clone();
    let store_a = targets.store_a.clone();
    let store_b = targets.store_b.clone();
    let factory: CloudContextFactory = Arc::new(move |target| {
        if target.library_id == lib_a {
            let calls = Arc::new(AtomicUsize::new(0));
            let inner = Arc::new(MemoryRemote::new());
            let gate = gate_a.clone();
            let slow_factory: RemoteFactory = Arc::new(move |_, _| {
                Ok(Box::new(SlowRemote {
                    inner: inner.clone(),
                    gate: gate.clone(),
                }))
            });
            Ok(CloudSyncContext::new(
                root_a.clone(),
                config_a.clone(),
                lib_a.clone(),
                target.library_gen,
                Edition::Dev,
                "设备A",
                store_a.clone(),
                slow_factory,
            ))
        } else {
            Ok(CloudSyncContext::new(
                root_b.clone(),
                config_b.clone(),
                lib_b.clone(),
                target.library_gen,
                Edition::Dev,
                "设备B",
                store_b.clone(),
                factory_for(Arc::new(MemoryRemote::new()), Arc::new(AtomicUsize::new(0))),
            ))
        }
    });
    let buf = Arc::new(SinkBuf::default());
    (factory, buf)
}

#[test]
fn scheduler_switch_cancels_blocked_old_task_and_runs_new_library_immediately() {
    let tmp = tempfile::tempdir().unwrap();
    let targets = prepare_two_libraries(tmp.path());
    let gate = Arc::new(Gate::default());
    let (factory, buf) = scheduler_factory(&targets, gate.clone());
    let sink_buf = buf.clone();
    let sink: CloudMsgSink = Arc::new(move |msg| sink_buf.push(msg));
    let mut scheduler = CloudScheduler::new(factory, sink).with_shutdown_wait(Duration::from_millis(200));
    let target_a = CloudLibraryTarget {
        library_gen: 1,
        root: targets.root_a.clone(),
        library_id: targets.lib_a.clone(),
    };
    let target_b = CloudLibraryTarget {
        library_gen: 2,
        root: targets.root_b.clone(),
        library_id: targets.lib_b.clone(),
    };
    scheduler.submit(CloudSyncJob::CloudSyncSyncNow { target: target_a });
    assert!(gate.wait_entered(Duration::from_secs(2)), "旧库任务应阻塞在远端请求");
    // 切库：新库任务立即执行，不被旧库阻塞请求挡住。
    scheduler.submit(CloudSyncJob::CloudSyncSyncNow {
        target: target_b.clone(),
    });
    assert!(
        buf.wait_snapshot_gen(2, Duration::from_secs(2)),
        "新库同步应立即完成，不被旧线程阻塞"
    );
    assert_eq!(scheduler.active_generation(), Some(2));
    // 放行旧请求：取消标记生效，旧代次结果不回传。
    gate.release();
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(
        buf.snapshot_count(1),
        0,
        "被取消的旧代次任务不得回传快照消息"
    );
    scheduler.shutdown(Duration::from_millis(300));
}

#[test]
fn scheduler_shutdown_is_bounded_when_remote_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let targets = prepare_two_libraries(tmp.path());
    let gate = Arc::new(Gate::default());
    let (factory, _buf) = scheduler_factory(&targets, gate.clone());
    let sink: CloudMsgSink = Arc::new(|_msg| {});
    let mut scheduler = CloudScheduler::new(factory, sink);
    scheduler.submit(CloudSyncJob::CloudSyncSyncNow {
        target: CloudLibraryTarget {
            library_gen: 1,
            root: targets.root_a.clone(),
            library_id: targets.lib_a.clone(),
        },
    });
    assert!(gate.wait_entered(Duration::from_secs(2)));
    let started = Instant::now();
    scheduler.shutdown(Duration::from_millis(120));
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(1), "退出等待必须有界：{elapsed:?}");
    gate.release();
    std::thread::sleep(Duration::from_millis(60));
}

struct FaultyStore {
    inner: InMemorySecretStore,
    fail_save: Mutex<Option<String>>,
    fail_delete: Mutex<Option<String>>,
}

impl FaultyStore {
    fn new() -> Self {
        Self {
            inner: InMemorySecretStore::new(),
            fail_save: Mutex::new(None),
            fail_delete: Mutex::new(None),
        }
    }
    fn set_fail_save(&self, account: Option<String>) {
        *self.fail_save.lock().unwrap() = account;
    }
    fn set_fail_delete(&self, account: Option<String>) {
        *self.fail_delete.lock().unwrap() = account;
    }
}

impl SecretStore for FaultyStore {
    fn save(&self, account: &str, value: &str) -> Result<(), String> {
        if self.fail_save.lock().unwrap().as_deref() == Some(account) {
            return Err("模拟系统凭据写入失败".to_string());
        }
        self.inner.save(account, value)
    }
    fn load(&self, account: &str) -> Result<Option<String>, String> {
        self.inner.load(account)
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        if self.fail_delete.lock().unwrap().as_deref() == Some(account) {
            return Err("模拟系统凭据删除失败".to_string());
        }
        self.inner.delete(account)
    }
}

#[test]
fn save_connection_secret_failure_keeps_old_connection_and_reconnect_deletes_old_secret() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "保存一致性", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(FaultyStore::new());
    let ctx = connected_ctx(
        root,
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote,
        calls,
    );
    let old_config = CloudConnectionConfig::new_s3("旧连接", "https://s3.example.com", "bucket-old", "auto", "old");
    let old_secret = CloudSecret::s3("old-key", "old-secret");
    let old_account = cloud_secret_account(Edition::Dev, &library_id, old_config.id());
    save_connection(&config_dir, &library_id, &old_config).unwrap();
    store
        .inner
        .save(&old_account, &old_secret.to_store_string().unwrap())
        .unwrap();

    // 写入新密钥失败：旧配置与旧密钥保持完好。
    let new_config = CloudConnectionConfig::new_s3("新连接", "https://s3.example.com", "bucket-new", "auto", "new");
    let new_secret = CloudSecret::s3("new-key", "new-secret");
    let new_account = cloud_secret_account(Edition::Dev, &library_id, new_config.id());
    store.set_fail_save(Some(new_account.clone()));
    let err = save_connection_and_sync(&ctx, &new_config, &new_secret, false, NOW).unwrap_err();
    assert!(err.contains("保存云同步凭据失败"), "{err}");
    assert!(!err.contains("new-secret"), "{err}");
    assert_eq!(load_connection(&config_dir, &library_id), Some(old_config.clone()));
    assert_eq!(
        store.load(&old_account).unwrap(),
        Some(old_secret.to_store_string().unwrap())
    );
    assert!(store.load(&new_account).unwrap().is_none());
    store.set_fail_save(None);

    // 删除旧密钥失败：回滚新密钥、保留旧连接与旧密钥，可重试。
    store.set_fail_delete(Some(old_account.clone()));
    let err = save_connection_and_sync(&ctx, &new_config, &new_secret, false, NOW + 10)
        .unwrap_err();
    assert!(err.contains("删除旧连接凭据失败"), "{err}");
    assert_eq!(load_connection(&config_dir, &library_id), Some(old_config.clone()));
    assert!(store.load(&old_account).unwrap().is_some());
    assert!(
        store.load(&new_account).unwrap().is_none(),
        "删除旧凭据失败时应清理刚写入的新凭据"
    );
    store.set_fail_delete(None);

    // 重连成功：新配置/新密钥生效，旧密钥被删除。
    let saved = save_and_start(&ctx, &new_config, &new_secret, NOW + 20);
    assert_eq!(saved.snapshot.connection.as_ref().map(|c| c.id()), Some(new_config.id()));
    assert_eq!(
        load_connection(&config_dir, &library_id).as_ref().map(|c| c.id()),
        Some(new_config.id())
    );
    assert!(store.load(&old_account).unwrap().is_none(), "重连后旧密钥必须删除");
    assert_eq!(
        store.load(&new_account).unwrap(),
        Some(new_secret.to_store_string().unwrap())
    );
}

#[test]
fn disconnect_secret_delete_failure_reports_error_and_remains_retryable() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "断开重试", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(FaultyStore::new());
    let ctx = connected_ctx(
        root,
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote,
        calls,
    );
    let config = s3_config("断开测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection(&config_dir, &library_id, &config).unwrap();
    let account = cloud_secret_account(Edition::Dev, &library_id, config.id());
    store
        .inner
        .save(&account, &secret.to_store_string().unwrap())
        .unwrap();

    // 删除凭据失败：不得删除配置，如实返回人话错误，连接仍保留可重试。
    store.set_fail_delete(Some(account.clone()));
    let failed = disconnect(&ctx, NOW + 10);
    assert!(
        failed.snapshot.connection.is_some(),
        "凭据删除失败时不应删除连接配置"
    );
    assert_eq!(load_connection(&config_dir, &library_id), Some(config.clone()));
    assert!(store.load(&account).unwrap().is_some());
    let failure = failed.snapshot.last_failure.clone().expect("应如实报告失败状态");
    assert_eq!(failure.kind, CloudFailureKind::Other);
    assert!(failure.message.contains("删除系统凭据失败"), "{}", failure.message);
    assert!(failure.message.contains("重试"), "{}", failure.message);
    let mut ui_state = CloudSyncState::new();
    ui_state.reset_for_library(Some(library_id.clone()));
    ui_state.library_gen = 1;
    assert!(ui_state.apply_update(failed, NOW + 10));
    assert!(ui_state.connected(), "失败后界面仍显示已连接以便重试");
    assert!(matches!(ui_state.status, CloudSyncStatus::Error(_)));

    // 清掉故障后再次断开：清理配置与凭据并关闭同步。
    store.set_fail_delete(None);
    let done = disconnect(&ctx, NOW + 20);
    assert!(done.snapshot.connection.is_none());
    assert!(done.snapshot.last_failure.is_none());
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.load(&account).unwrap().is_none());
    let state = state_of(&ctx);
    assert!(!state.sync_enabled);
}

// ---------------------------------------------------------------- 7. 定向复核回归（本地改动钩子 & 取消不污染）

fn app_source(rel: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("读取 {rel} 失败：{e}"))
}

fn assert_hook_in_window(file: &str, start: &str, end: &str, hook: &str) {
    let src = app_source(file);
    let begin = src
        .find(start)
        .unwrap_or_else(|| panic!("{file} 找不到起点 {start:?}"));
    let rest = &src[begin + start.len()..];
    let stop = if end.is_empty() {
        src.len()
    } else {
        rest.find(end)
            .map(|ix| begin + start.len() + ix)
            .unwrap_or(src.len())
    };
    let window = &src[begin..stop];
    assert!(
        window.contains(hook),
        "{file}: {start:?}..{end:?} 未调用 {hook}"
    );
}

#[test]
fn truth_mutation_paths_trigger_cloud_local_change_hook() {
    let hook = "cloud_note_local_change!";
    // 剪藏 / 导入 / patch / 回收站 / 文件夹 / 标签 / 评分 / 标注 / 视频 / 静默后台落盘
    for (file, start, end) in [
        ("app/messages_activity.rs", "Msg::QuietDone(result)", "Msg::QuietLibraries(res)"),
        ("app/messages_activity.rs", "Msg::QuietCliDone(res)", "msg @ (Msg::QuietSyncItem"),
        ("app/messages_activity.rs", "Msg::CaptureSaved {", "Msg::RecapturePrompt {"),
        ("app/messages_activity.rs", "Msg::ImportDone(result)", "Msg::Thumb {"),
        ("app/messages_activity.rs", "Msg::PaletteBackfillDone", "_ => unreachable!(\"message dispatched to wrong handler\")"),
        // 主窗 patch 回包处理已迁到 messages_patched.rs::handle_patched_message（成功分支含
        // cloud_note_local_change!）；独立阅读窗经 reader_popout_ops 回调主窗
        // apply_external_reader_patch_hooks 同一口径，见下方独立断言。
        ("app/messages_patched.rs", "pub(crate) fn handle_patched_message", ""),
        ("app/reader_popout_ops.rs", "pub(crate) fn apply_external_reader_patch_hooks", "/// 后台消息唤醒监听"),
        ("app/messages_activity.rs", "Msg::OpDone { what, result }", "Msg::ImportProgress(p)"),
        ("app/messages_quiet.rs", "Msg::QuietSyncItem", "Msg::QuietScanDone"),
        ("app/messages_quiet.rs", "Msg::QuietNotesPushed", "Msg::QuietUnlinked"),
        ("app/messages_quiet.rs", "Msg::QuietUnlinked", "Msg::QuietVersions"),
        ("app/messages_quiet.rs", "Msg::QuietVersionRestored", "Msg::QuietRemoteApplied"),
        ("app/messages_quiet.rs", "Msg::QuietRemoteApplied", "_ => unreachable!(\"message dispatched to wrong handler\")"),
        ("app/messages_obsidian.rs", "Msg::ObsidianExportDone(result)", "Msg::ObsidianFolders"),
        ("app/messages_migration.rs", "Msg::MigrationDone", "Err(error) => self.migration.apply_run_failed"),
        ("ui/quiet_modal/relink.rs", "pub fn handle_quiet_doc_linked", "#[cfg(test)]"),
        ("app/rating.rs", "pub(crate) fn apply_rating_saved", "/// 当前选中条目里是否有评分未确认项"),
        ("ui/overlay/recapture_dialog.rs", "pub(crate) fn handle_recapture_applied", "pub(crate) fn dismiss_recapture_prompt"),
        ("app/messages_video.rs", "pub(crate) fn handle_video_download_done", "pub(crate) fn handle_video_file_deleted"),
        ("app/messages_video.rs", "pub(crate) fn handle_video_intake_done", "pub(crate) fn auto_download_captured_videos"),
        ("app/video_manager.rs", "pub(crate) fn handle_video_release_done", "/// 确认层展示文案"),
        ("app/clip_images.rs", "pub(crate) fn apply_clip_images_adopted", "pub(crate) fn refresh_clip_images_if_active"),
        ("app/messages_library.rs", "Msg::ArticleImageAdopted", "Msg::ArticleImageRestored"),
        ("app/messages_library.rs", "Msg::ArticleImageRestored", "_ => unreachable!(\"message dispatched to wrong handler\")"),
        ("app/messages_library.rs", "Msg::DevSamples(result)", "Msg::RatingSaved"),
        ("app/item_actions_trash.rs", "pub(crate) fn handle_trash_restore_done", ""),
        ("app/clipboard_prompt.rs", "pub(crate) fn finish_clipboard_prompt_import", "pub(crate) fn reset_clipboard_prompt_for_library"),
        ("app/media_notes_persist.rs", "pub(crate) fn handle_media_notes_patched", "/// 从提醒卡定位已保存"),
        ("lib.rs", "Msg::FolderCreated", "Msg::FolderUndoDone"),
        ("lib.rs", "Msg::FolderUndoDone", "Msg::TagBatchDone"),
        ("lib.rs", "Msg::TagBatchDone", "Msg::GalleryDestinations"),
        ("lib.rs", "Msg::TrashOpDone", "msg @ (Msg::OpDone"),
        ("ui/inspector/quiet_tags.rs", "ExternalFolderTagsEdited", "ExternalFolderTagsFiltered"),
        ("ui/inspector/tag_cleanup_actions.rs", "TagDeletePartial", "ExternalFolderTagCleanupDone"),
    ] {
        assert_hook_in_window(file, start, end, hook);
    }
    // 独立阅读窗写回主窗的跨窗交付必须调用 apply_external_reader_patch_hooks（其内含 hook），
    // 防止独立窗批注写回漏掉云同步本地改动标记。
    let popout_src = app_source("app/reader_popout_ops.rs");
    let sync_start = popout_src
        .find("pub(crate) fn sync_popout_patch_to_main")
        .expect("独立窗写回主窗处理函数");
    let sync_rest = &popout_src[sync_start..];
    let sync_end = sync_rest
        .find("let _ = (item, prev_highlights, skip);")
        .expect("独立窗写回主窗主窗分支结束");
    assert!(
        sync_rest[..sync_end].contains("apply_external_reader_patch_hooks"),
        "独立阅读窗 patch 写回主窗未调用 apply_external_reader_patch_hooks"
    );
    // 钩子确实进入 pending 并安排防抖同步。
    let sync_src = app_source("app/cloud_sync.rs");
    let note_start = sync_src.find("pub(crate) fn cloud_sync_note_local_change").unwrap();
    let note_end = sync_src[note_start..]
        .find("fn cloud_sync_schedule_debounce")
        .map(|ix| note_start + ix)
        .unwrap_or(sync_src.len());
    assert!(sync_src[note_start..note_end].contains("cloud_sync_schedule_debounce"));
    let debounce_start = sync_src.find("fn cloud_sync_schedule_debounce").unwrap();
    let debounce_end = sync_src[debounce_start..]
        .find("fn cloud_sync_dispatch_sync")
        .map(|ix| debounce_start + ix)
        .unwrap_or(sync_src.len());
    let debounce = &sync_src[debounce_start..debounce_end];
    assert!(debounce.contains("next_debounce_token"));
    assert!(debounce.contains("should_flush_local_change"));
    assert!(debounce.contains("cloud_now_ms"));
}

#[test]
fn note_local_change_marks_pending_and_debounced_flush_dispatches() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_hook".to_string()));
    let generation = state.library_gen;
    state.apply_update(
        update_with(generation, Some(s3_config("钩子")), CloudSyncTrigger::Refresh),
        NOW,
    );
    assert!(state.note_local_change());
    assert!(state.pending_local_change);
    assert_eq!(state.status, CloudSyncStatus::OfflineStaged);
    let change_generation = state.local_change_generation;
    assert!(state.should_flush_local_change(
        change_generation,
        NOW + fullfold_app::bg::cloud_sync::LOCAL_CHANGE_DEBOUNCE_MS as i64
    ));
    assert!(state.mark_sync_started(generation, false));
    let mut synced = update_with(generation, Some(s3_config("钩子")), CloudSyncTrigger::AutoSync);
    synced.outcome = Some(fullfold_app::bg::cloud_sync::CloudSyncOutcomeSummary {
        kind: CloudSyncOutcomeKind::Uploaded,
        summary: "已上传".to_string(),
        seq: Some(1),
        conflicts: 0,
    });
    assert!(state.apply_update(synced, NOW + 1_600));
    assert!(!state.pending_local_change);
    assert_eq!(state.status, CloudSyncStatus::Synced);
}

struct AlwaysCancelledRemote;

impl SyncRemote for AlwaysCancelledRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn get_head(&self) -> Result<Option<fullfold_core::sync::HeadRef>, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn put_head(
        &self,
        _: Option<&fullfold_core::sync::HeadRef>,
        _: &fullfold_core::sync::Head,
    ) -> Result<fullfold_core::sync::HeadRef, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn object_exists(&self, _: &fullfold_core::sync::ObjectKey) -> Result<bool, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn get_object(
        &self,
        _: &fullfold_core::sync::ObjectKey,
    ) -> Result<Option<Vec<u8>>, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn put_object(&self, _: &fullfold_core::sync::ObjectKey, _: &[u8]) -> Result<(), RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn delete_object(&self, _: &fullfold_core::sync::ObjectKey) -> Result<(), RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
}

fn cancelled_ctx_fixture(tmp: &Path) -> (CloudSyncContext, CloudConnectionConfig, CloudSecret, String) {
    let root = tmp.join("library");
    let config_dir = tmp.join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "取消测试", BASE_TEXT);
    let library_id = backend.info().id;
    let store = Arc::new(InMemorySecretStore::new());
    let config = s3_config("取消测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection(&config_dir, &library_id, &config).unwrap();
    let account = cloud_secret_account(Edition::Dev, &library_id, &config.id());
    store
        .save(&account, &secret.to_store_string().unwrap())
        .unwrap();
    let cancelled_factory: RemoteFactory = Arc::new(|_, _| Ok(Box::new(AlwaysCancelledRemote)));
    let ctx = CloudSyncContext::new(
        root,
        config_dir.clone(),
        library_id.clone(),
        1,
        Edition::Dev,
        "取消设备",
        store,
        cancelled_factory,
    );
    let paths = SyncPaths::for_library(&config_dir, &library_id);
    let mut state = LibrarySyncState::new(library_id.clone());
    state.sync_enabled = true;
    state.backup_done = true;
    state.sync_start = fullfold_core::sync::SyncStartState::Started;
    paths.save_state(&state).unwrap();
    (ctx, config, secret, library_id)
}

#[test]
fn cancelled_results_do_not_write_failure_backoff_or_touch_state() {
    let tmp = tempfile::tempdir().unwrap();
    let (ctx, config, secret, library_id) = cancelled_ctx_fixture(tmp.path());
    let state_path = SyncPaths::for_library(&ctx.config_dir, &library_id).state_path();
    let before = fs::read(&state_path).unwrap();

    // sync / history / restore / download / test 全部把取消视为取消，不写失败/退避/状态。
    let synced = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW);
    assert!(synced.snapshot.last_failure.is_none());
    assert!(synced.snapshot.backoff_until_ms.is_none());
    assert_eq!(synced.snapshot.backoff_attempts, 0);
    assert_eq!(fs::read(&state_path).unwrap(), before);

    assert_eq!(
        history(&ctx, true, NOW).unwrap_err(),
        CANCELLED_MESSAGE
    );
    assert_eq!(fs::read(&state_path).unwrap(), before);

    let commit = "a".repeat(64);
    let (restore_update, restore_result) = restore_version(&ctx, &commit, NOW);
    assert_eq!(restore_result.unwrap_err(), CANCELLED_MESSAGE);
    assert!(restore_update.snapshot.last_failure.is_none());
    assert!(restore_update.snapshot.backoff_until_ms.is_none());
    assert_eq!(fs::read(&state_path).unwrap(), before);

    assert_eq!(
        test_connection(&ctx, &config, &secret).unwrap_err(),
        CANCELLED_MESSAGE
    );

    // 显式取消阈值：download / resolve / undo / conflict detail 同样直接取消、不落盘。
    let cancelled = ctx.clone().with_cancel(Arc::new(AtomicBool::new(true)));
    assert_eq!(
        download_video(&cancelled, "item_any", NOW).unwrap_err(),
        CANCELLED_MESSAGE
    );
    assert_eq!(
        conflict_detail(&cancelled, "cf_any").unwrap_err(),
        CANCELLED_MESSAGE
    );
    let (undo_result, undo_update) =
        undo_resolution_and_refresh(&cancelled, "token", NOW);
    assert_eq!(undo_result.unwrap_err(), CANCELLED_MESSAGE);
    assert!(undo_update.is_none());
    let (resolve_result, resolve_update) = resolve_conflict_and_sync(
        &cancelled,
        "cf_any",
        ConflictChoice::KeepBoth,
        NOW,
    );
    assert_eq!(resolve_result.unwrap_err(), CANCELLED_MESSAGE);
    assert!(resolve_update.is_none());
    assert_eq!(fs::read(&state_path).unwrap(), before);
}

#[test]
fn scheduler_cancel_restore_and_sync_leaves_no_failure_state_and_drops_stale_messages() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_a = tmp.path().join("cfg_a");
    let config_b = tmp.path().join("cfg_b");
    {
        let backend_a = Fullfold::open(&root_a).unwrap();
        capture_article(&backend_a, "A", BASE_TEXT);
    }
    let backend_b = Fullfold::open(&root_b).unwrap();
    capture_article(&backend_b, "B", BASE_TEXT);
    let lib_a = Fullfold::open(&root_a).unwrap().info().id;
    let lib_b = backend_b.info().id;
    let store_a = Arc::new(InMemorySecretStore::new());
    let store_b = Arc::new(InMemorySecretStore::new());
    let config = s3_config("取消调度");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    let remote_a = Arc::new(MemoryRemote::new());
    let remote_b = Arc::new(MemoryRemote::new());
    let ctx_a = connected_ctx(
        root_a.clone(),
        config_a.clone(),
        lib_a.clone(),
        1,
        store_a.clone(),
        remote_a.clone(),
        Arc::new(AtomicUsize::new(0)),
    );
    save_and_start(&ctx_a, &config, &secret, NOW);
    let ctx_b = connected_ctx(
        root_b.clone(),
        config_b.clone(),
        lib_b.clone(),
        2,
        store_b.clone(),
        remote_b.clone(),
        Arc::new(AtomicUsize::new(0)),
    );
    save_and_start(&ctx_b, &config, &secret, NOW);
    let commit = state_of(&ctx_a).last_head.unwrap().commit;
    let state_a_path = SyncPaths::for_library(&config_a, &lib_a).state_path();
    let state_a_before = fs::read(&state_a_path).unwrap();

    let make_factory = |gate: Arc<Gate>| -> CloudContextFactory {
        let root_a = root_a.clone();
        let config_a = config_a.clone();
        let lib_a = lib_a.clone();
        let root_b = root_b.clone();
        let config_b = config_b.clone();
        let lib_b = lib_b.clone();
        let store_a = store_a.clone();
        let store_b = store_b.clone();
        let remote_a = remote_a.clone();
        let remote_b = remote_b.clone();
        Arc::new(move |target: CloudLibraryTarget| {
            if target.library_id == lib_a {
                let inner = remote_a.clone();
                let gate = gate.clone();
                let slow: RemoteFactory = Arc::new(move |_, _| {
                    Ok(Box::new(SlowRemote {
                        inner: inner.clone(),
                        gate: gate.clone(),
                    }))
                });
                Ok(CloudSyncContext::new(
                    root_a.clone(),
                    config_a.clone(),
                    lib_a.clone(),
                    target.library_gen,
                    Edition::Dev,
                    "设备A",
                    store_a.clone(),
                    slow,
                ))
            } else {
                Ok(CloudSyncContext::new(
                    root_b.clone(),
                    config_b.clone(),
                    lib_b.clone(),
                    target.library_gen,
                    Edition::Dev,
                    "设备B",
                    store_b.clone(),
                    factory_for(remote_b.clone(), Arc::new(AtomicUsize::new(0))),
                ))
            }
        })
    };

    // 切库取消在途 restore_version：旧库状态不被写坏，新库同步立即完成，旧回包丢弃。
    let gate = Arc::new(Gate::default());
    let buf = Arc::new(SinkBuf::default());
    let out = buf.clone();
    let sink: CloudMsgSink = Arc::new(move |msg| out.push(msg));
    let mut scheduler = CloudScheduler::new(make_factory(gate.clone()), sink)
        .with_shutdown_wait(Duration::from_millis(200));
    let target_a = CloudLibraryTarget {
        library_gen: 1,
        root: root_a.clone(),
        library_id: lib_a.clone(),
    };
    let target_b = CloudLibraryTarget {
        library_gen: 2,
        root: root_b.clone(),
        library_id: lib_b.clone(),
    };
    scheduler.submit(CloudSyncJob::CloudSyncRestoreVersion {
        target: target_a.clone(),
        commit: commit.clone(),
    });
    assert!(gate.wait_entered(Duration::from_secs(2)), "restore 应阻塞在远端读取");
    scheduler.submit(CloudSyncJob::CloudSyncSyncNow {
        target: target_b.clone(),
    });
    assert!(buf.wait_snapshot_gen(2, Duration::from_secs(2)), "新库同步应立即完成");
    gate.release();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(buf.snapshot_count(1), 0, "取消的旧库 restore 结果必须丢弃");
    assert_eq!(fs::read(&state_a_path).unwrap(), state_a_before, "取消不得写旧库状态");
    let state_a = state_of(&ctx_a);
    assert!(state_a.last_error.is_none());
    assert_eq!(state_a.last_head.as_ref().map(|h| h.commit.as_str()), Some(commit.as_str()));
    let (failure, backoff, attempts) = read_persisted_failure(&state_a);
    assert!(failure.is_none() && backoff.is_none() && attempts == 0);
    let state_b = state_of(&ctx_b);
    assert!(state_b.last_error.is_none());
    assert!(state_b.last_sync_ms.is_some());
    assert_ne!(state_b.last_sync_ms, Some(NOW), "新库应完成自己的同步");
    scheduler.shutdown(Duration::from_millis(200));

    // 退出取消在途 sync：同样不产生失败/退避，也不回传旧结果。
    let gate2 = Arc::new(Gate::default());
    let buf2 = Arc::new(SinkBuf::default());
    let out2 = buf2.clone();
    let sink2: CloudMsgSink = Arc::new(move |msg| out2.push(msg));
    let mut scheduler2 = CloudScheduler::new(make_factory(gate2.clone()), sink2)
        .with_shutdown_wait(Duration::from_millis(120));
    scheduler2.submit(CloudSyncJob::CloudSyncSyncNow {
        target: target_a.clone(),
    });
    assert!(gate2.wait_entered(Duration::from_secs(2)), "sync 应阻塞在远端请求");
    scheduler2.shutdown(Duration::from_millis(120));
    gate2.release();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(buf2.snapshot_count(1), 0, "退出取消的 sync 结果必须丢弃");
    assert_eq!(fs::read(&state_a_path).unwrap(), state_a_before, "退出取消不得写失败或状态");
    let state_a = state_of(&ctx_a);
    assert!(state_a.last_error.is_none());
    let (failure, backoff, attempts) = read_persisted_failure(&state_a);
    assert!(failure.is_none() && backoff.is_none() && attempts == 0);
}

#[test]
fn cancelled_failure_kind_does_not_show_error_or_block_auto_schedule() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_cancel".to_string()));
    let generation = state.library_gen;
    state.apply_update(
        update_with(generation, Some(s3_config("取消状态")), CloudSyncTrigger::Refresh),
        NOW,
    );
    let mut update = update_with(generation, Some(s3_config("取消状态")), CloudSyncTrigger::AutoSync);
    update.snapshot.last_failure = Some(CloudFailure {
        kind: CloudFailureKind::Cancelled,
        message: CANCELLED_MESSAGE.to_string(),
        retryable: false,
    });
    update.snapshot.backoff_until_ms = Some(NOW + 30_000);
    update.snapshot.backoff_attempts = 2;
    assert!(state.apply_update(update, NOW));
    assert!(state.last_failure.is_none(), "取消失败不得进入界面失败态");
    assert_eq!(state.backoff_until, None);
    assert_eq!(state.backoff_attempts, 0);
    assert_eq!(state.status, CloudSyncStatus::Synced);
    assert!(state.can_auto_request(NOW));
    let cancelled = resolve_conflict_and_sync(
        &CloudSyncContext::new(
            PathBuf::from("x"),
            PathBuf::from("y"),
            "lib_cancel".to_string(),
            1,
            Edition::Dev,
            "设备",
            Arc::new(InMemorySecretStore::new()),
            Arc::new(|_, _| Ok(Box::new(AlwaysCancelledRemote))),
        )
        .with_cancel(Arc::new(AtomicBool::new(true))),
        "cf",
        ConflictChoice::KeepBoth,
        NOW,
    );
    assert_eq!(cancelled.0.unwrap_err(), CANCELLED_MESSAGE);
    assert!(cancelled.1.is_none());
}

#[test]
fn pause_stops_initial_sync_at_boundary_and_resume_skips_completed_objects() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let id = capture_article(&backend, "暂停续传", BASE_TEXT);
    let dir = item_dir(&root, &id);
    fs::create_dir_all(dir.join("files")).unwrap();
    for i in 0..12 {
        let mut bytes = vec![0u8; 2048];
        bytes[0] = i as u8;
        bytes[1] = 0x3C;
        fs::write(dir.join(format!("files/p-{i:02}.bin")), bytes).unwrap();
    }
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let store = Arc::new(InMemorySecretStore::new());
    let pause = Arc::new(AtomicBool::new(false));
    let events: Arc<Mutex<Vec<fullfold_core::sync::SyncProgress>>> =
        Arc::new(Mutex::new(Vec::new()));
    let events_progress = events.clone();
    let pause_trigger = pause.clone();
    let triggered = Arc::new(AtomicBool::new(false));
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        Arc::new(AtomicUsize::new(0)),
    )
    .with_pause(pause.clone())
    .with_progress(Arc::new(move |progress| {
        if progress.phase == fullfold_core::sync::SyncPhase::Uploading
            && progress.objects_done >= 2
            && !triggered.swap(true, Ordering::SeqCst)
        {
            pause_trigger.store(true, Ordering::SeqCst);
        }
        events_progress.lock().unwrap().push(progress);
    }));
    let config = s3_config("暂停测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection_only(&ctx, &config, &secret, false).unwrap();
    mark_scope_started(&ctx, fullfold_core::sync::SyncScope::default());
    // 清掉连接保存时可能产生的进度，确保从干净状态开始。
    let paths = SyncPaths::for_library(&config_dir, &library_id);
    paths.clear_progress().unwrap();

    let paused = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW);
    assert_eq!(
        paused.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Paused)
    );
    assert!(remote.head().is_none(), "暂停发生在 head 写入前");
    assert!(paused.snapshot.last_failure.is_none(), "暂停不得记为失败");
    let state = state_of(&ctx);
    assert!(state.last_error.is_none());
    let progress = paths.load_progress().unwrap().expect("暂停保留断点进度");
    assert!(!progress.completed_objects.is_empty());
    assert!(progress.objects_total.unwrap_or(0) > progress.completed_objects.len());
    let stored = remote.stored_objects();
    for key in &progress.completed_objects {
        assert!(stored.contains_key(key));
    }
    // 暂停后不应再发起新的远端请求：放行恢复前调用次数保持不变。
    let calls_before = remote.put_object_calls();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(remote.put_object_calls(), calls_before);

    // 恢复：清暂停令牌后同步只上传剩余对象。
    pause.store(false, Ordering::SeqCst);
    let put_before = remote.put_object_log().len();
    let resumed = sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW + 1_000);
    assert_eq!(
        resumed.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    assert!(remote.head().is_some());
    let reuploaded: Vec<String> = remote.put_object_log()[put_before..]
        .iter()
        .map(|(key, _)| key.relative_path())
        .filter(|key| progress.completed_objects.contains(key))
        .collect();
    assert!(reuploaded.is_empty(), "恢复后不得重传：{reuploaded:?}");
    assert!(paths.load_progress().unwrap().is_none(), "完成后清理进度文件");
    let events = events.lock().unwrap();
    assert!(events.iter().any(|p| p.phase == fullfold_core::sync::SyncPhase::Scanning));
    assert!(events.iter().any(|p| p.phase == fullfold_core::sync::SyncPhase::Uploading));
}

#[derive(Default)]
struct UpdateLog {
    items: Mutex<Vec<CloudSyncUpdate>>,
    cv: Condvar,
}

impl UpdateLog {
    fn push(&self, update: CloudSyncUpdate) {
        self.items.lock().unwrap().push(update);
        self.cv.notify_all();
    }

    fn len(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    fn wait_new(
        &self,
        start: usize,
        timeout: Duration,
        pred: impl Fn(&CloudSyncUpdate) -> bool,
    ) -> Option<CloudSyncUpdate> {
        let mut items = self.items.lock().unwrap();
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(found) = items.iter().skip(start).find(|update| pred(update)) {
                return Some(found.clone());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (guard, _) = self.cv.wait_timeout(items, remaining).unwrap();
            items = guard;
        }
    }
}

#[test]
fn save_connection_and_deploy_autotick_require_explicit_start_and_clear_paused_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let article_id = capture_article(&backend, "暂停前", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let store: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let log = Arc::new(UpdateLog::default());
    let log_sink = log.clone();
    let sink: CloudMsgSink = Arc::new(move |msg| {
        if let Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)) = msg {
            log_sink.push(update);
        }
    });
    let factory_remote = remote.clone();
    let factory_store = store.clone();
    let factory_config = config_dir.clone();
    let factory: CloudContextFactory = Arc::new(move |target| {
        Ok(CloudSyncContext::new(
            target.root.clone(),
            factory_config.clone(),
            target.library_id.clone(),
            target.library_gen,
            Edition::Dev,
            "暂停恢复设备",
            factory_store.clone(),
            factory_for(factory_remote.clone(), Arc::new(AtomicUsize::new(0))),
        ))
    });
    let mut scheduler = CloudScheduler::new(factory, sink).with_shutdown_wait(Duration::from_millis(200));
    let target = CloudLibraryTarget {
        library_gen: 1,
        root: root.clone(),
        library_id: library_id.clone(),
    };
    let config = s3_config("暂停恢复测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    let paths = SyncPaths::for_library(&config_dir, &library_id);

    // 1) 首次保存连接：只保存连接进入待选范围，零上传。
    let mark = log.len();
    scheduler.submit(CloudSyncJob::CloudSyncSaveConnection {
        target: target.clone(),
        config: config.clone(),
        secret: secret.clone(),
        sync_videos: false,
    });
    let saved = log
        .wait_new(mark, Duration::from_secs(5), |u| {
            u.trigger == CloudSyncTrigger::SaveConnection && u.snapshot.connection.is_some()
        })
        .expect("保存连接应回传快照");
    assert_eq!(saved.snapshot.sync_start, fullfold_core::sync::SyncStartState::NotStarted);
    assert_eq!(saved.snapshot.sync_scope, fullfold_core::sync::SyncScope::default());
    assert!(remote.head().is_none(), "新连接保存后零上传");
    assert_eq!(remote.put_object_calls(), 0);

    // 2) 部署后 force_full AutoTick 在未明确开始前同样不可绕过：零上传。
    let mark = log.len();
    scheduler.submit(CloudSyncJob::CloudSyncAutoTick {
        target: target.clone(),
        foreground: true,
        pending_local_change: false,
        force_full: true,
    });
    let blocked = log
        .wait_new(mark, Duration::from_secs(5), |u| {
            u.trigger == CloudSyncTrigger::AutoSync && u.outcome.is_some()
        })
        .expect("应回传未开始拦截结果");
    assert_eq!(
        blocked.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert!(remote.head().is_none(), "未开始前 force_full 不得上传");
    assert_eq!(remote.put_object_calls(), 0);

    // 3) 用户明确开始：按所选范围上传。
    let mark = log.len();
    scheduler.submit(CloudSyncJob::CloudSyncStartScope {
        target: target.clone(),
        scope: fullfold_core::sync::SyncScope::default(),
    });
    let started = log
        .wait_new(mark, Duration::from_secs(5), |u| {
            u.trigger == CloudSyncTrigger::SetOptions && u.outcome.is_some()
        })
        .expect("开始同步应回传同步结果");
    assert_eq!(
        started.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    assert!(remote.head().is_some());
    let head_before = remote.head().unwrap().head.commit;

    // 4) 暂停后本地改动 + 新连接保存：仍处于待选范围，不自动上传。
    let mark = log.len();
    scheduler.submit(CloudSyncJob::CloudSyncSetOptions {
        target: target.clone(),
        enabled: true,
        paused: true,
        sync_videos: false,
    });
    log.wait_new(mark, Duration::from_secs(5), |u| {
        u.trigger == CloudSyncTrigger::SetOptions && u.snapshot.paused
    })
    .expect("应进入暂停态");
    edit_article(
        &root,
        &article_id,
        "暂停期间的新增内容\n\n第二段\n",
        "2027-01-15T08:10:00.000Z",
        2,
    );
    let mark = log.len();
    scheduler.submit(CloudSyncJob::CloudSyncSaveConnection {
        target: target.clone(),
        config: config.clone(),
        secret: secret.clone(),
        sync_videos: false,
    });
    let resaved = log
        .wait_new(mark, Duration::from_secs(5), |u| {
            u.trigger == CloudSyncTrigger::SaveConnection && u.snapshot.connection.is_some()
        })
        .expect("重新保存连接应回传快照");
    assert_eq!(resaved.snapshot.sync_start, fullfold_core::sync::SyncStartState::NotStarted);
    assert_eq!(remote.head().unwrap().head.commit, head_before, "待选范围不得上传");
    assert_eq!(paths.load_state().unwrap().paused, false);

    // 5) 明确开始（即使旧 lane 暂停位曾为 true）必须清暂停位并真实上传新改动。
    let puts_before = remote.put_object_calls();
    let mark = log.len();
    scheduler.submit(CloudSyncJob::CloudSyncStartScope {
        target: target.clone(),
        scope: fullfold_core::sync::SyncScope::default(),
    });
    let uploaded = log
        .wait_new(mark, Duration::from_secs(5), |u| {
            u.trigger == CloudSyncTrigger::SetOptions && u.outcome.is_some()
        })
        .expect("明确开始应真实同步并回传结果");
    assert_eq!(
        uploaded.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Uploaded),
        "不得返回 Paused 零网络假同步"
    );
    assert_ne!(remote.head().unwrap().head.commit, head_before);
    assert!(remote.put_object_calls() > puts_before, "必须真实上传对象");
    let state = paths.load_state().unwrap();
    assert!(!state.paused);
    assert!(state.last_error.is_none());
    assert!(state.last_sync_ms.is_some());
    scheduler.shutdown(Duration::from_millis(200));
}

// ---------------------------------------------------------------- 7. 同步范围与显式开始门

fn remote_tree_paths(remote: &MemoryRemote) -> Vec<String> {
    let Some(head) = remote.head() else {
        return Vec::new();
    };
    let commit = fullfold_core::sync::Commit::parse(
        &remote
            .stored_key(&fullfold_core::sync::ObjectKey::Commit(head.head.commit))
            .unwrap(),
    )
    .unwrap();
    let tree = fullfold_core::sync::Tree::parse(
        &remote
            .stored_key(&fullfold_core::sync::ObjectKey::Tree(commit.tree))
            .unwrap(),
    )
    .unwrap();
    tree.entries.into_iter().map(|entry| entry.path).collect()
}

fn write_extra_image_item(root: &Path, id: &str) {
    let dir = root.join("2026/2026-12").join(id);
    fs::create_dir_all(dir.join("files")).unwrap();
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "id": id,
            "kind": "image",
            "title": "图像样本",
            "updated_at": "2026-12-20T00:00:00Z",
            "rev": 1,
            "files": [{"path": "files/original.png"}]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(dir.join("files/original.png"), b"image-sample-bytes").unwrap();
}

#[test]
fn scope_gate_blocks_all_auto_paths_until_explicit_start_and_defer_survives_restart() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "范围剪藏", BASE_TEXT);
    let library_id = backend.info().id;
    write_extra_image_item(&root, "cap_img_scope_000000000000000000001");

    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemorySecretStore::new());
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls.clone(),
    );
    let config = s3_config("范围门测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection_only(&ctx, &config, &secret, false).unwrap();
    assert_eq!(state_of(&ctx).sync_start, SyncStartState::NotStarted);
    assert_eq!(state_of(&ctx).sync_scope, SyncScope::default());

    // 后台自动任务全部不可绕过：空闲 tick / 有本地改动 / force_full / 手动 sync_now / 切选项。
    for (i, update) in [
        tick(&ctx, false, false, NOW),
        tick(&ctx, true, true, NOW + 1),
        tick(&ctx, false, true, NOW + 2),
        sync_now(&ctx, true, CloudSyncTrigger::ManualSync, NOW + 3),
        set_options(&ctx, true, false, true, NOW + 4),
        set_options(&ctx, true, false, false, NOW + 6),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            update.outcome.as_ref().map(|o| o.kind),
            Some(CloudSyncOutcomeKind::ScopeNotStarted),
            "第 {i} 个自动路径必须被门拦截：{:?}",
            update.outcome
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0, "未开始前不得构造远端");
    assert_eq!(remote.put_object_calls(), 0);
    assert_eq!(remote.get_head_calls(), 0);
    assert!(remote.head().is_none());

    // 稍后设置：记住勾选（仅剪藏），不开始；重启后仍不自动上传。
    let clips_only = SyncScope {
        images: false,
        clips: true,
        videos: false,
    };
    let deferred = defer_scope(&ctx, clips_only, NOW + 10);
    assert_eq!(deferred.snapshot.sync_start, SyncStartState::Deferred);
    assert_eq!(deferred.snapshot.sync_scope, clips_only);
    assert_eq!(remote.put_object_calls(), 0);

    let calls_restart = Arc::new(AtomicUsize::new(0));
    let ctx_restart = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls_restart.clone(),
    );
    let blocked = tick(&ctx_restart, true, true, NOW + 20);
    assert_eq!(
        blocked.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert_eq!(calls_restart.load(Ordering::SeqCst), 0);
    assert_eq!(remote.put_object_calls(), 0);
    assert_eq!(state_of(&ctx_restart).sync_scope, clips_only);
    assert_eq!(state_of(&ctx_restart).sync_start, SyncStartState::Deferred);

    // 明确开始（仅剪藏）：只上传所选范围，未选图像零上传。
    let started = start_sync(&ctx_restart, clips_only, NOW + 30);
    assert_eq!(
        started.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    assert!(remote.head().is_some());
    let stored = remote_tree_paths(&remote);
    assert!(
        stored.iter().any(|path| path.ends_with("/files/content.md")),
        "剪藏应上传：{stored:?}"
    );
    assert!(
        stored
            .iter()
            .all(|path| !path.contains("cap_img_scope_000000000000000000001")),
        "未选图像零上传：{stored:?}"
    );
    assert!(
        !stored.contains(&fullfold_core::sync::sha256_hex(b"image-sample-bytes")),
        "未选图像内容对象不得写入"
    );
    assert_eq!(state_of(&ctx_restart).sync_start, SyncStartState::Started);
}

#[test]
fn scope_capacity_unknown_and_legacy_state_continue_syncing() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "容量样本", BASE_TEXT);
    let library_id = backend.info().id;
    write_extra_image_item(&root, "cap_img_cap_0000000000000000000001");

    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls.clone(),
    );
    let config = s3_config("容量测试");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection_only(&ctx, &config, &secret, false).unwrap();

    // 本地分类统计 + 空远端已用 0 + 预计上传 > 0。
    let cap = capacity(&ctx, SyncScope::default(), NOW).unwrap();
    assert_eq!(cap.usage.clips.count, 1);
    assert_eq!(cap.usage.images.count, 1);
    assert_eq!(cap.usage.videos.count, 0);
    assert!(cap.estimated_upload_bytes > 0);
    assert_eq!(cap.cloud_used_bytes, Some(0));
    assert_eq!(cap.cloud_limit_bytes, None);

    // 远端故障：云端已用未知 None（不阻断、不报错），本地统计仍可用。
    remote.fail_next(RemoteError::new(RemoteErrorKind::Network));
    let cap = capacity(&ctx, SyncScope::default(), NOW + 1).unwrap();
    assert_eq!(cap.cloud_used_bytes, None);
    assert_eq!(cap.usage.clips.count, 1);
    assert!(cap.estimated_upload_bytes > 0);

    // 显式开始后云端已用已知，预计上传归零。
    let started = start_sync(&ctx, SyncScope::default(), NOW + 2);
    assert_eq!(
        started.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    let cap = capacity(&ctx, SyncScope::default(), NOW + 3).unwrap();
    assert!(cap.cloud_used_bytes.unwrap() > 0);
    assert_eq!(cap.estimated_upload_bytes, 0);

    // 旧库升级（旧 state 只有 sync_videos=true，已同步老用户）：不因升级被停传。
    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = tmp2.path().join("library");
    let config2 = tmp2.path().join("config");
    let backend2 = Fullfold::open(&root2).unwrap();
    capture_article(&backend2, "旧库条目", BASE_TEXT);
    let library_id2 = backend2.info().id;
    let store2: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let remote2 = Arc::new(MemoryRemote::new());
    let ctx2 = connected_ctx(
        root2.clone(),
        config2.clone(),
        library_id2.clone(),
        1,
        store2.clone(),
        remote2.clone(),
        Arc::new(AtomicUsize::new(0)),
    );
    let config2_v = s3_config("旧库连接");
    let secret2 = CloudSecret::s3("alice-key", "secret-value");
    save_connection(&config2, &library_id2, &config2_v).unwrap();
    let account2 = cloud_secret_account(Edition::Dev, &library_id2, config2_v.id());
    store2
        .save(&account2, &secret2.to_store_string().unwrap())
        .unwrap();
    let paths2 = SyncPaths::for_library(&config2, &library_id2);
    paths2.ensure_dirs().unwrap();
    fs::write(
        paths2.state_path(),
        serde_json::to_vec(&serde_json::json!({
            "v": 1,
            "library_id": library_id2,
            "sync_enabled": true,
            "paused": false,
            "sync_videos": true,
            "last_sync_ms": 1_800_000_000_000_i64
        }))
        .unwrap(),
    )
    .unwrap();
    let legacy = tick(&ctx2, false, true, NOW + 10_000);
    assert!(legacy.outcome.is_some(), "旧库升级后自动同步应继续工作");
    assert!(remote2.head().is_some());
    let state = state_of(&ctx2);
    assert_eq!(state.sync_scope.videos, true);
    assert_eq!(state.sync_start, SyncStartState::Started);
    assert!(state.sync_scope.images && state.sync_scope.clips);
}

#[test]
fn scope_corrupt_or_missing_state_fails_closed_and_persist_state_failure_rolls_back() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "状态门样本", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemorySecretStore::new());
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls.clone(),
    );
    let cfg = s3_config("状态门");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection_only(&ctx, &cfg, &secret, false).unwrap();
    let paths = SyncPaths::for_library(&config_dir, &library_id);

    // state 损坏：已有连接但读取失败 → fail-closed（未开始/零上传）。
    fs::write(paths.state_path(), b"{not valid json").unwrap();
    let corrupt = tick(&ctx, true, true, NOW);
    assert_eq!(
        corrupt.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(remote.put_object_calls(), 0);
    assert_eq!(remote.get_head_calls(), 0);

    // state 缺失：已有连接但无状态文件 → 同样 fail-closed（不再默认放行 Started）。
    fs::remove_file(paths.state_path()).unwrap();
    let missing = tick(&ctx, true, true, NOW + 1);
    assert_eq!(
        missing.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(remote.put_object_calls(), 0);

    // 已开始库被调整为全不选：落回 NotStarted，自动路径零上传。
    fs::remove_file(paths.state_path()).ok();
    SyncPaths::for_library(&config_dir, &library_id).save_state(&fullfold_core::sync::LibrarySyncState {
        library_id: library_id.clone(),
        sync_scope: SyncScope::default(),
        sync_start: SyncStartState::Started,
        ..Default::default()
    })
    .unwrap();
    let emptied = set_scope(
        &ctx,
        SyncScope {
            images: false,
            clips: false,
            videos: false,
        },
        NOW + 2,
    );
    assert_eq!(emptied.snapshot.sync_start, SyncStartState::NotStarted);
    assert_eq!(remote.put_object_calls(), 0);
    let blocked = tick(&ctx, true, true, NOW + 3);
    assert_eq!(
        blocked.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // 新连接保存时 state 落盘失败：回滚凭据且不留下连接，返回明确错误。
    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = tmp2.path().join("library2");
    let config2 = tmp2.path().join("config2");
    let backend2 = Fullfold::open(&root2).unwrap();
    capture_article(&backend2, "保存失败样本", BASE_TEXT);
    let library_id2 = backend2.info().id;
    let remote2 = Arc::new(MemoryRemote::new());
    let calls2 = Arc::new(AtomicUsize::new(0));
    let store2 = Arc::new(InMemorySecretStore::new());
    let ctx2 = connected_ctx(
        root2,
        config2.clone(),
        library_id2.clone(),
        1,
        store2.clone(),
        remote2.clone(),
        calls2,
    );
    let paths2 = SyncPaths::for_library(&config2, &library_id2);
    fs::create_dir_all(paths2.state_path()).unwrap(); // state.json 被目录占位，原子写必失败
    let err = save_connection_only(&ctx2, &cfg, &secret, false).unwrap_err();
    assert!(err.contains("保存同步状态失败"), "{err}");
    assert_eq!(load_connection(&config2, &library_id2), None);
    assert!(store2.accounts().is_empty(), "state 失败必须回滚新凭据");
    assert_eq!(remote2.put_object_calls(), 0);
}

#[test]
fn empty_scope_from_set_options_and_model_blocks_all_auto_paths() {
    use fullfold_core::sync::{LibrarySyncState, SyncScope, SyncStartState};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "空选择样本", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemorySecretStore::new());
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls.clone(),
    );
    let config = s3_config("空选择");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection_only(&ctx, &config, &secret, false).unwrap();
    // 模拟已 Started 且仅选了视频原文件；关闭视频后变成全不选。
    let paths = SyncPaths::for_library(&config_dir, &library_id);
    paths
        .save_state(&LibrarySyncState {
            library_id: library_id.clone(),
            sync_enabled: true,
            sync_start: SyncStartState::Started,
            sync_scope: SyncScope {
                images: false,
                clips: false,
                videos: true,
            },
            ..Default::default()
        })
        .unwrap();
    let emptied = set_options(&ctx, true, false, false, NOW);
    assert_eq!(emptied.snapshot.sync_start, SyncStartState::NotStarted);
    assert!(!emptied.snapshot.sync_scope.any_selected());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(remote.put_object_calls(), 0);
    let blocked = tick(&ctx, true, true, NOW + 1);
    assert_eq!(
        blocked.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // 模型层同口径：即使 state 被外部写成 Started+全不选，也不得自动派发或显示 Synced。
    let mut model = CloudSyncState::new();
    model.reset_for_library(Some(library_id.clone()));
    model.connection = Some(config.clone());
    model.sync_start = SyncStartState::Started;
    model.sync_scope = SyncScope {
        images: false,
        clips: false,
        videos: false,
    };
    assert!(!model.scope_started());
    assert!(!model.can_auto_request(NOW));
    assert!(!model.can_manual_sync());
    assert!(!model.timer_eligible());
    model.recompute_status();
    assert_ne!(model.status, CloudSyncStatus::Synced);
}

#[test]
fn reconnect_and_disconnect_clear_last_sync_and_first_sync_block_tracks_success() {
    use fullfold_core::sync::{SyncLogEntry, SyncScope, SyncStartState};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "重连首次同步", BASE_TEXT);
    let library_id = backend.info().id;
    let remote = Arc::new(MemoryRemote::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemorySecretStore::new());
    let ctx = connected_ctx(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        store.clone(),
        remote.clone(),
        calls.clone(),
    );
    let config = s3_config("重连清理上次同步");
    let secret = CloudSecret::s3("alice-key", "secret-value");
    save_connection_only(&ctx, &config, &secret, false).unwrap();

    // 模拟旧存储已成功同步过（last_sync_ms/summary + 一条同步日志）。
    let paths = SyncPaths::for_library(&config_dir, &library_id);
    let mut state = paths.load_state().unwrap();
    state.last_sync_ms = Some(NOW - 5_000);
    state.last_sync_summary = Some("旧存储同步".to_string());
    state.log.push(SyncLogEntry {
        at_ms: NOW - 5_000,
        summary: "旧存储同步".to_string(),
        ..SyncLogEntry::default()
    });
    paths.save_state(&state).unwrap();

    // 断开/重连（新保存连接）清旧存储最近同步时间与摘要，保留日志。
    save_connection_only(&ctx, &config, &secret, false).unwrap();
    let after_save = state_of(&ctx);
    assert_eq!(after_save.last_sync_ms, None);
    assert_eq!(after_save.last_sync_summary, None);
    assert_eq!(after_save.sync_start, SyncStartState::NotStarted);
    assert!(
        after_save.log.iter().any(|entry| entry.summary == "旧存储同步"),
        "同步日志保留"
    );

    // UI：重连后首传未完成；稍后设置仍不算完成；明确开始并首次成功同步回包后才完成。
    let mut ui = CloudSyncState::new();
    ui.reset_for_library(Some(library_id.clone()));
    assert!(ui.apply_update(refresh(&ctx, NOW), NOW));
    assert_eq!(ui.last_sync_ms, None);
    assert_eq!(ui.last_sync_summary, None);
    let view = ui.scope_view();
    assert_eq!(view.phase, fullfold_app::bg::cloud_sync::ScopeFlowPhase::Choosing);
    assert!(!view.first_sync_completed, "旧 last_sync 不得隐藏首次同步区块");

    let deferred = defer_scope(&ctx, SyncScope::default(), NOW + 1);
    assert!(ui.apply_update(deferred, NOW + 1));
    assert!(!ui.scope_view().first_sync_completed);

    let started = start_sync(&ctx, SyncScope::default(), NOW + 2);
    assert_eq!(
        started.outcome.as_ref().map(|outcome| outcome.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    assert!(state_of(&ctx).last_sync_ms.is_some());
    assert!(ui.apply_update(started, NOW + 2));
    assert!(ui.scope_view().first_sync_completed, "首次成功同步回包后才算完成");

    // 断开：清最近同步时间/摘要并回到 NotStarted，日志保留。
    let disconnected = disconnect(&ctx, NOW + 3);
    let after_disconnect = state_of(&ctx);
    assert_eq!(after_disconnect.last_sync_ms, None);
    assert_eq!(after_disconnect.last_sync_summary, None);
    assert_eq!(after_disconnect.sync_start, SyncStartState::NotStarted);
    assert!(after_disconnect.log.iter().any(|entry| entry.summary == "旧存储同步"));
    let _ = disconnected;
}
