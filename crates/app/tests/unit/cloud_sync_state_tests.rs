//! 云同步状态/偏好/错误分类与模式计划的纯状态回归（不触网、不读写真实配置）。

use super::*;
use crate::state::cloud_credentials::CredentialFailure;
use crate::state::cloud_sync::{
    CloudSyncPage, CloudSyncState, apply_form_provider_preset, cloud_sync_unavailable_reason,
    directory_allows_create, directory_allows_join, local_summary_is_empty, plan_sync_mode,
    restore_failure_category, restore_from_secure_store, restore_session_plan,
    sanitize_error_message,
};
use fullfold_core::{
    CloudSyncDirectoryState, CloudSyncLocalSummary, CloudSyncProvider, CloudSyncTarget,
};
use std::collections::BTreeMap;

#[test]
fn cloud_sync_connection_test_only_continues_for_successful_onboarding() {
    use crate::state::cloud_sync::CloudSyncTestUi;

    for (inspect_on_success, result, should_inspect) in [
        (true, Ok(()), true),
        (true, Err("offline".to_string()), false),
        (false, Ok(()), false),
    ] {
        let mut test = CloudSyncTestUi {
            pending: true,
            inspect_on_success,
            ..Default::default()
        };
        assert_eq!(test.finish(result.clone()), should_inspect);
        assert_eq!(test.result, Some(result));
        assert!(!test.pending);
        assert!(!test.finish(Ok(())));
    }

    let mut state = CloudSyncState::default();
    state.test.pending = true;
    state.test.inspect_on_success = true;
    let request_id = state.test.request_id;
    state.invalidate_form_checks();
    assert_ne!(state.test.request_id, request_id);
    assert!(!state.test.finish(Ok(())));
}

fn sample_target() -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: "https://s3.example.test".into(),
        bucket: "bucket-a".into(),
        region: "auto".into(),
        prefix: "Fullfold".into(),
        path_style: None,
        username: "ALICEACCESS".into(),
        secret: "alice-secret-value".into(),
        session_token: Some("alice-session-token".into()),
    }
}

#[test]
fn defaults_use_fullfold_prefix_and_empty_region_with_empty_other_fields() {
    let prefs = CloudSyncPrefs::default();
    assert_eq!(prefs.provider, CloudSyncProvider::WebDav);
    assert!(prefs.region.is_empty(), "新表单 Region 默认留空以显示占位");
    assert_eq!(prefs.prefix, "Fullfold");
    assert!(prefs.endpoint.is_empty());
    assert!(prefs.bucket.is_empty());
    assert!(!prefs.auto_sync && !prefs.secure_store);
    assert_eq!(prefs.last_error_message, None);
    let mut state = CloudSyncState::default();
    assert_eq!(state.prefix, "Fullfold");
    assert!(state.region.is_empty(), "状态默认 Region 必须为空");
    assert_eq!(state.provider, CloudSyncProvider::WebDav);
    assert!(state.endpoint.is_empty() && state.bucket.is_empty());
    assert!(!state.credential_restore_attempted);
    state.region = "us-east-1".into();
    state.reset_for_library();
    assert!(state.region.is_empty(), "切库/清理后 Region 回到空默认");
    let flow_actions = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    assert!(flow_actions.contains("self.cloud_sync.region.clear()"));
    let legacy_auto = serde_json::json!({
        "libraries": {
            "lib|/tmp/old": {
                "provider": "s3",
                "endpoint": "https://s3.example.test",
                "bucket": "bucket-a",
                "region": "auto",
                "prefix": "Fullfold",
                "auto_sync": true,
                "secure_store": true
            }
        }
    })
    .to_string();
    assert_eq!(
        parse_prefs_file(&legacy_auto)
            .get("lib|/tmp/old")
            .map(|prefs| prefs.region.as_str()),
        Some("auto"),
        "旧保存的 auto 区域必须保留"
    );
}

#[test]
fn prefs_roundtrip_persists_times_errors_and_merge_without_credentials() {
    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(&sample_target());
    prefs.auto_sync = true;
    prefs.secure_store = true;
    prefs.record_attempt(1_000);
    prefs.record_failure(
        CloudSyncErrorCategory::RateLimited,
        "HTTP 429 at https://user:alice-secret-value@s3.example.test/path?token=alice-session-token#frag",
        2_000,
        Some(62_000),
    );
    assert_eq!(prefs.last_attempt_at, Some(2_000));
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::RateLimited));
    assert_eq!(prefs.last_error_at, Some(2_000));
    assert_eq!(prefs.retry_after_until_ms, Some(62_000));
    assert_eq!(prefs.limit_wait_ms(60_000), Some(2_000));
    assert_eq!(prefs.limit_wait_ms(62_000), None);
    assert!(!prefs.last_error_message.as_deref().unwrap().contains("alice-secret-value"));
    assert!(!prefs.last_error_message.as_deref().unwrap().contains("alice-session-token"));
    prefs.last_merge = Some(CloudSyncMergeOutcome {
        source_library_name: "灵感收藏".into(),
        imported_items: 33,
        skipped_identical: 3,
        same_id_conflict_rekey: 2,
        purged_rekey: 1,
        source_trash_skipped: 4,
    });
    let mut map = BTreeMap::new();
    map.insert("lib_a|/tmp/example".into(), prefs.clone());
    let body = serialize_prefs_file(&map);
    for forbidden in [
        "ALICEACCESS",
        "alice-secret-value",
        "alice-session-token",
        "password",
        "token=",
    ] {
        assert!(!body.contains(forbidden), "偏好不得包含凭据：{forbidden}");
    }
    let parsed = parse_prefs_file(&body);
    let restored = parsed.get("lib_a|/tmp/example").expect("应解析回偏好");
    assert_eq!(restored, &prefs);
    assert_eq!(restored.last_merge.as_ref().unwrap().imported_items, 33);
}

#[test]
fn legacy_prefs_missing_fields_load_with_safe_defaults_and_redacted_error() {
    let legacy = serde_json::json!({
        "libraries": {
            "lib|/tmp/example": {
                "provider": "webdav",
                "endpoint": "https://dav.example.test",
                "bucket": "",
                "region": "",
                "prefix": "",
                "auto_sync": true,
                "secure_store": true,
                "last_error": "needs_auth",
                "last_error_message": "failed https://dav.example.test/dav?token=abc at /Users/alice/private/book"
            }
        }
    })
    .to_string();
    let parsed = parse_prefs_file(&legacy);
    let prefs = parsed.get("lib|/tmp/example").expect("旧偏好应兼容");
    assert_eq!(prefs.region, "auto");
    assert_eq!(prefs.prefix, "Fullfold");
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::NeedsAuth));
    assert_eq!(prefs.last_success_at, None);
    assert_eq!(prefs.last_attempt_at, None);
    assert_eq!(prefs.last_error_at, None);
    assert_eq!(prefs.retry_after_until_ms, None);
    assert_eq!(prefs.last_merge, None);
    let message = prefs.last_error_message.as_deref().unwrap_or("");
    assert!(!message.contains("token=abc"));
    assert!(!message.contains("/Users/alice"));
    // 未知类别与损坏 JSON 不崩溃。
    assert!(parse_prefs_file("{bad json").is_empty());
    assert_eq!(CloudSyncErrorCategory::from_key("unknown_future"), None);
    assert_eq!(
        CloudSyncErrorCategory::from_key("restart_needs_creds"),
        Some(CloudSyncErrorCategory::RestartNeedsCreds)
    );
}

#[test]
fn record_success_clears_error_and_times_and_keeps_last_merge() {
    let mut prefs = CloudSyncPrefs::default();
    prefs.last_merge = Some(CloudSyncMergeOutcome {
        source_library_name: "A".into(),
        imported_items: 1,
        skipped_identical: 0,
        same_id_conflict_rekey: 0,
        purged_rekey: 0,
        source_trash_skipped: 0,
    });
    prefs.record_failure(
        CloudSyncErrorCategory::Offline,
        "网络失败",
        100,
        Some(200),
    );
    let mut summary = fullfold_core::CloudSyncSummary::default();
    summary.pushed_batches = 2;
    summary.pulled_batches = 1;
    summary.items_created = 3;
    summary.conflicts = 1;
    prefs.record_success(&summary, 300);
    assert_eq!(prefs.last_success_at, Some(300));
    assert_eq!(prefs.last_attempt_at, Some(300));
    assert_eq!(prefs.last_error, None);
    assert_eq!(prefs.last_error_message, None);
    assert_eq!(prefs.last_error_at, None);
    assert_eq!(prefs.retry_after_until_ms, None);
    assert_eq!(prefs.pushed_batches, 2);
    assert_eq!(prefs.items_created, 3);
    assert!(prefs.last_merge.is_some(), "成功同步不清除上次合并摘要");
}

#[test]
fn blocked_success_persists_until_a_run_with_zero_blocked_clears_it() {
    let mut prefs = CloudSyncPrefs::default();
    prefs.record_failure(
        CloudSyncErrorCategory::Offline,
        "网络失败",
        100,
        Some(200),
    );
    let mut blocked = fullfold_core::CloudSyncSummary::default();
    blocked.pushed_batches = 1;
    blocked.blocked_changes = 2;
    blocked.status = fullfold_core::CloudSyncStatus {
        enabled: true,
        pending_changes: 3,
        blocked_changes: 2,
        ..Default::default()
    };
    prefs.record_success(&blocked, 300);
    assert_eq!(prefs.last_success_at, Some(300));
    assert_eq!(prefs.last_attempt_at, Some(300));
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::Blocked));
    let message = prefs.last_error_message.as_deref().unwrap_or("");
    assert!(message.contains('2'), "持续错误文案必须带剩余超限条数：{message}");
    assert_eq!(prefs.last_error_at, Some(300));
    assert_eq!(prefs.retry_after_until_ms, None, "Blocked 不是限流等待");
    assert_eq!(prefs.pushed_batches, 1);

    // 状态刷新：Blocked 持续存在时保留并同步条数；其它具体错误不被覆盖。
    assert!(prefs.reconcile_blocked_status(true, 3, 350));
    let message = prefs.last_error_message.as_deref().unwrap_or("");
    assert!(message.contains('3'), "{message}");
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::Blocked));
    prefs.record_failure(
        CloudSyncErrorCategory::SecureStoreFailed,
        "安全保存失败",
        360,
        None,
    );
    assert!(!prefs.reconcile_blocked_status(true, 3, 370));
    assert_eq!(
        prefs.last_error,
        Some(CloudSyncErrorCategory::SecureStoreFailed),
        "状态刷新不覆盖更具体的错误"
    );

    // 清除安全保存失败后，状态 refresh 可恢复 Blocked；refresh 为 0 清除；运行成功且 blocked==0 也清除。
    assert!(prefs.clear_secure_store_failure());
    assert!(prefs.reconcile_blocked_status(true, 2, 380));
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::Blocked));
    assert!(prefs.reconcile_blocked_status(true, 0, 390));
    assert_eq!(prefs.last_error, None);
    assert_eq!(prefs.last_error_message, None);
    assert_eq!(prefs.last_error_at, None);
    assert_eq!(prefs.retry_after_until_ms, None);

    let mut cleared = fullfold_core::CloudSyncSummary::default();
    cleared.status = fullfold_core::CloudSyncStatus {
        enabled: true,
        ..Default::default()
    };
    prefs.record_success(&blocked, 400);
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::Blocked));
    prefs.record_success(&cleared, 500);
    assert_eq!(prefs.last_success_at, Some(500));
    assert_eq!(prefs.last_error, None);
    assert_eq!(prefs.last_error_message, None);
    assert_eq!(prefs.last_error_at, None);
}

#[test]
fn sync_success_keeps_secure_store_failure_until_save_or_disable_succeeds() {
    let mut prefs = CloudSyncPrefs::default();
    prefs.record_failure(
        CloudSyncErrorCategory::SecureStoreFailed,
        "系统安全存储不可用 token=secret /Users/alice/lib",
        100,
        None,
    );
    let mut summary = fullfold_core::CloudSyncSummary::default();
    summary.pushed_batches = 2;
    summary.items_created = 1;
    prefs.record_success(&summary, 300);
    assert_eq!(prefs.last_success_at, Some(300));
    assert_eq!(prefs.last_attempt_at, Some(300));
    assert_eq!(prefs.pushed_batches, 2);
    assert_eq!(prefs.items_created, 1);
    assert_eq!(
        prefs.last_error,
        Some(CloudSyncErrorCategory::SecureStoreFailed),
        "普通同步成功不得清除安全保存失败"
    );
    assert_eq!(prefs.last_error_at, Some(100));
    let message = prefs.last_error_message.as_deref().unwrap_or("");
    assert!(!message.contains("secret"));
    assert!(!message.contains("/Users/alice"));

    // 重试保存成功：仅清除安全保存分类。
    assert!(prefs.clear_secure_store_failure());
    assert_eq!(prefs.last_error, None);
    assert_eq!(prefs.last_error_message, None);
    assert_eq!(prefs.last_error_at, None);
    assert!(!prefs.clear_secure_store_failure());

    // 关闭安全保存成功删除：同样清除该分类，其它错误不受影响。
    prefs.record_failure(
        CloudSyncErrorCategory::SecureStoreFailed,
        "仍无法保存",
        400,
        None,
    );
    assert!(prefs.clear_secure_store_failure());
    assert_eq!(prefs.last_error, None);
    prefs.record_failure(CloudSyncErrorCategory::Offline, "断网", 500, None);
    assert!(!prefs.clear_secure_store_failure());
    assert_eq!(prefs.last_error, Some(CloudSyncErrorCategory::Offline));

    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    let credentials = include_str!("../../src/app/cloud_sync_credentials.rs");
    let tasks = include_str!("../../src/app/cloud_sync_credentials_tasks.rs");
    assert!(messages.contains("reconcile_blocked_status"));
    assert!(messages.contains("save_prefs_for(&info, self.cloud_sync.profile.as_ref())"));
    assert!(
        !credentials.contains("current.clear_failure()"),
        "发起安全保存请求不能先清除 SecureStoreFailed，必须等写入成功"
    );
    assert!(tasks.matches("clear_secure_store_failure()").count() >= 2);
}

#[test]
fn manual_secure_restore_reconnects_without_auto_sync_or_trigger() {
    let target = sample_target();
    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(&target);
    prefs.auto_sync = false;
    prefs.secure_store = true;
    assert!(restore_from_secure_store(&prefs));
    let plan = restore_session_plan(&prefs).expect("手动安全保存应恢复连接");
    assert!(!plan.trigger_sync, "手动恢复只重连，不触发同步");

    let mut state = CloudSyncState::default();
    state.apply_loaded_profile("lib|/tmp/example".into(), Some(prefs.clone()));
    assert_eq!(state.page, CloudSyncPage::Connected);
    assert!(!state.is_connected(), "恢复前尚未持有本次会话凭据");
    // 模拟 cloud_sync_finish_read 恢复成功后的连接建立（不修改 auto_sync）。
    state.mark_connected(target.clone());
    assert!(state.is_connected());
    assert_eq!(state.page, CloudSyncPage::Connected);
    let profile = state.profile.as_ref().unwrap();
    assert!(!profile.auto_sync, "手动恢复后必须保持非自动同步");
    assert!(profile.secure_store, "恢复不丢失安全保存授权");
    assert_eq!(profile.last_error, None);

    let tasks = include_str!("../../src/app/cloud_sync_credentials_tasks.rs");
    let finish_read = tasks
        .split_once("fn cloud_sync_finish_read")
        .expect("恢复回执函数")
        .1
        .split_once("fn cloud_credential_library_for_tasks")
        .expect("恢复函数边界")
        .0;
    assert!(finish_read.contains("restore_session_plan"));
    assert!(finish_read.contains("self.cloud_sync_push_session(trigger_sync, cx)"));
    assert!(
        !finish_read.contains("cloud_sync_enable_secure_store")
            && !finish_read.contains("CloudCredentialAction::Write"),
        "恢复成功不得写入新的安全存储凭据"
    );
    assert!(
        finish_read.contains("CloudSyncErrorCategory::Blocked")
            && finish_read.contains("CloudSyncErrorCategory::SecureStoreFailed"),
        "恢复成功不得清除持久 Blocked 或 SecureStoreFailed"
    );
}

#[test]
fn ordinary_run_success_with_target_and_blocked_do_not_clear_secure_store_failure() {
    let target = sample_target();
    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(&target);
    prefs.auto_sync = true;
    prefs.secure_store = true;
    prefs.record_failure(
        CloudSyncErrorCategory::SecureStoreFailed,
        "keychain failed token=secret at /Users/alice/lib",
        100,
        None,
    );
    let mut state = CloudSyncState::default();
    state.apply_loaded_profile("lib|/tmp/example".into(), Some(prefs));
    // 模拟 handle_run_success 中 run_target=Some 的普通手动同步：mark_connected 不先清错。
    state.mark_connected(target.clone());
    assert_eq!(
        state.profile.as_ref().unwrap().last_error,
        Some(CloudSyncErrorCategory::SecureStoreFailed),
        "普通同步的 mark_connected 不得清除 SecureStoreFailed"
    );
    let mut summary = fullfold_core::CloudSyncSummary::default();
    summary.pushed_batches = 1;
    summary.items_created = 2;
    state.profile.as_mut().unwrap().record_success(&summary, 200);
    let profile = state.profile.as_ref().unwrap();
    assert_eq!(profile.last_success_at, Some(200));
    assert_eq!(profile.last_attempt_at, Some(200));
    assert_eq!(profile.pushed_batches, 1);
    assert_eq!(profile.items_created, 2);
    assert_eq!(
        profile.last_error,
        Some(CloudSyncErrorCategory::SecureStoreFailed),
        "带 run_target 的普通同步成功仍保留 SecureStoreFailed"
    );
    assert_eq!(profile.last_error_at, Some(100));
    let message = profile.last_error_message.as_deref().unwrap_or("");
    assert!(!message.contains("secret") && !message.contains("/Users/alice"));

    // Blocked 分支与 SecureStoreFailed 同时存在：保留更高优先级 SecureStoreFailed，不吞掉它。
    let mut blocked = fullfold_core::CloudSyncSummary::default();
    blocked.pushed_batches = 3;
    blocked.blocked_changes = 2;
    blocked.status = fullfold_core::CloudSyncStatus {
        enabled: true,
        pending_changes: 2,
        blocked_changes: 2,
        ..Default::default()
    };
    state.profile.as_mut().unwrap().record_success(&blocked, 300);
    let profile = state.profile.as_ref().unwrap();
    assert_eq!(profile.last_error, Some(CloudSyncErrorCategory::SecureStoreFailed));
    assert_eq!(profile.last_error_at, Some(100));
    assert_eq!(profile.pushed_batches, 3);
    assert_eq!(profile.last_success_at, Some(300));
    assert!(!profile.clone().reconcile_blocked_status(true, 2, 310));
    assert_eq!(profile.last_error, Some(CloudSyncErrorCategory::SecureStoreFailed));

    // 安全保存重试成功清除后，状态刷新可重建 Blocked；显式重填凭据重连才可直接清除旧错。
    assert!(state.profile.as_mut().unwrap().clear_secure_store_failure());
    assert!(state.profile.as_mut().unwrap().reconcile_blocked_status(true, 2, 320));
    assert_eq!(
        state.profile.as_ref().unwrap().last_error,
        Some(CloudSyncErrorCategory::Blocked)
    );
    state
        .profile
        .as_mut()
        .unwrap()
        .record_failure(CloudSyncErrorCategory::SecureStoreFailed, "再次失败", 400, None);
    state.mark_connected_after_reauth(target);
    let profile = state.profile.as_ref().unwrap();
    assert_eq!(profile.last_error, None, "显式重新填写凭据重连可清旧错");
    assert!(profile.auto_sync && profile.secure_store);
    assert!(state.is_connected());

    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    let credentials_tasks = include_str!("../../src/app/cloud_sync_credentials_tasks.rs");
    assert!(messages.contains("let explicit_reauth = reconnecting"));
    assert!(messages.contains("self.cloud_sync.mark_connected_after_reauth(target.clone())"));
    assert!(messages.contains("self.cloud_sync.mark_connected(target.clone())"));
    assert!(messages.contains(
        "let blocked = summary.status.blocked_changes.max(summary.blocked_changes)"
    ));
    assert!(messages.contains("有 {} 条超限未上传，已保留在本机"));
    assert!(crate::i18n::has_key("有 {} 条超限未上传，已保留在本机"));
    let finish_write = credentials_tasks
        .split_once("fn cloud_sync_finish_write")
        .expect("写入成功处理")
        .1
        .split_once("fn cloud_sync_finish_reconnect_secure_update")
        .expect("写入处理边界")
        .0;
    assert!(finish_write.contains("profile.clear_secure_store_failure()"));
    let finish_delete = credentials_tasks
        .split_once("fn cloud_sync_finish_delete")
        .expect("关闭安全保存删除处理")
        .1;
    assert!(finish_delete.contains("profile.clear_secure_store_failure()"));

    // 关闭安全保存只清授权标记，保留 auto 意愿和当前连接会话。
    state
        .profile
        .as_mut()
        .unwrap()
        .record_failure(CloudSyncErrorCategory::SecureStoreFailed, "保存失败", 500, None);
    state.clear_secure_store_flag();
    assert!(state.is_connected(), "关闭安全保存后本次会话连接继续");
    let profile = state.profile.as_ref().unwrap();
    assert!(profile.auto_sync && !profile.secure_store);
    assert_eq!(profile.last_error, Some(CloudSyncErrorCategory::SecureStoreFailed));
}

#[test]
fn error_sanitizer_removes_url_queries_paths_and_secret_values() {
    let raw = "读取 https://alice:secret@dav.example.test/private?token=abc#x 失败 \
        password=hunter2 Authorization: Bearer tok123 /Users/alice/Gallery/item \
        /home/bob/lib 网络失败";
    let clean = sanitize_error_message(raw);
    for forbidden in [
        "alice:secret",
        "token=abc",
        "hunter2",
        "tok123",
        "/Users/alice",
        "/home/bob",
        "?token",
        "#x",
    ] {
        assert!(!clean.contains(forbidden), "脱敏后不能含 {forbidden}：{clean}");
    }
    assert!(clean.contains("https://dav.example.test/private"));
    assert!(clean.contains("网络失败"));
    assert!(!sanitize_error_message("   ").is_empty());
}

#[test]
fn restore_gate_and_failure_categories_distinguish_restart_creds_from_secure_store() {
    let mut prefs = CloudSyncPrefs::default();
    assert!(!restore_from_secure_store(&prefs));
    prefs.secure_store = true;
    assert!(
        restore_from_secure_store(&prefs),
        "手动同步 + 安全保存也应重启恢复连接（只重连，不自动同步）"
    );
    let manual_plan = restore_session_plan(&prefs).expect("手动安全保存恢复计划");
    assert!(!manual_plan.trigger_sync, "手动恢复不得自动触发同步");
    prefs.auto_sync = true;
    assert!(restore_from_secure_store(&prefs));
    assert!(restore_session_plan(&prefs).unwrap().trigger_sync);
    prefs.secure_store = false;
    assert!(!restore_from_secure_store(&prefs));
    assert!(restore_session_plan(&prefs).is_none(), "仅本次自动模式不恢复");
    prefs.secure_store = true;
    for paused in [
        CloudSyncErrorCategory::NeedsAuth,
        CloudSyncErrorCategory::RestartNeedsCreds,
        CloudSyncErrorCategory::SecureStoreFailed,
    ] {
        prefs.record_failure(paused, "paused", 1, None);
        assert!(
            !restore_from_secure_store(&prefs),
            "上次暂停后重启不得自动读取或联网：{paused:?}"
        );
        assert!(restore_session_plan(&prefs).is_none());
    }
    prefs.auto_sync = false;
    prefs.record_failure(CloudSyncErrorCategory::RateLimited, "wait", 1, Some(100));
    assert!(restore_from_secure_store(&prefs), "手动安全保存限流等待仍可恢复");
    assert!(!restore_session_plan(&prefs).unwrap().trigger_sync);
    prefs.auto_sync = true;
    prefs.record_failure(CloudSyncErrorCategory::RateLimited, "wait", 1, Some(100));
    assert!(restore_from_secure_store(&prefs), "限流等待仍可恢复后按截止时间等待");
    assert!(restore_session_plan(&prefs).unwrap().trigger_sync);
    prefs.record_failure(CloudSyncErrorCategory::Blocked, "超限", 1, None);
    assert!(restore_from_secure_store(&prefs), "Blocked 不阻止恢复连接");
    assert_eq!(
        restore_failure_category(CredentialFailure::Missing),
        CloudSyncErrorCategory::RestartNeedsCreds
    );
    assert_eq!(
        restore_failure_category(CredentialFailure::Invalid),
        CloudSyncErrorCategory::RestartNeedsCreds
    );
    for failure in [
        CredentialFailure::Denied,
        CredentialFailure::Unavailable,
        CredentialFailure::Storage,
    ] {
        assert_eq!(
            restore_failure_category(failure),
            CloudSyncErrorCategory::SecureStoreFailed
        );
    }
}

#[test]
fn sync_mode_plan_decouples_auto_wish_from_secure_store() {
    use crate::state::cloud_sync::CloudSyncSyncMode;
    let secure = plan_sync_mode(CloudSyncSyncMode::AutoWithSecure, false);
    assert!(secure.auto_sync && secure.secure_store && secure.write_secure);
    assert!(!secure.delete_secure && secure.trigger_sync);
    let session = plan_sync_mode(CloudSyncSyncMode::AutoSession, false);
    assert!(session.auto_sync && !session.secure_store && !session.write_secure);
    assert!(!session.delete_secure && session.trigger_sync);
    let session_from_secure = plan_sync_mode(CloudSyncSyncMode::AutoSession, true);
    assert!(session_from_secure.delete_secure && session_from_secure.auto_sync);
    let manual = plan_sync_mode(CloudSyncSyncMode::Manual, true);
    assert!(!manual.auto_sync && !manual.secure_store && !manual.write_secure);
    assert!(manual.delete_secure && !manual.trigger_sync);
    let manual_fresh = plan_sync_mode(CloudSyncSyncMode::Manual, false);
    assert!(!manual_fresh.delete_secure && !manual_fresh.trigger_sync);
}

#[test]
fn directory_and_local_summary_decisions_track_core_states() {
    assert!(directory_allows_create(CloudSyncDirectoryState::Missing));
    assert!(directory_allows_create(CloudSyncDirectoryState::Empty));
    assert!(!directory_allows_create(CloudSyncDirectoryState::LibraryExists));
    assert!(!directory_allows_create(CloudSyncDirectoryState::Occupied));
    assert!(directory_allows_join(CloudSyncDirectoryState::LibraryExists));
    assert!(!directory_allows_join(CloudSyncDirectoryState::Missing));
    assert!(!directory_allows_join(CloudSyncDirectoryState::Empty));
    assert!(!directory_allows_join(CloudSyncDirectoryState::Occupied));
    assert!(local_summary_is_empty(&CloudSyncLocalSummary::default()));
    assert!(!local_summary_is_empty(&CloudSyncLocalSummary {
        active_items: 1,
        ..Default::default()
    }));
    assert!(!local_summary_is_empty(&CloudSyncLocalSummary {
        trashed_items: 1,
        ..Default::default()
    }));
    assert!(!local_summary_is_empty(&CloudSyncLocalSummary {
        has_config: true,
        ..Default::default()
    }));
}

#[test]
fn endpoint_normalization_never_keeps_userinfo_query_or_fragment() {
    let normalized = crate::state::cloud_credentials::normalize_endpoint(
        "HTTPS://alice:secret@Example.COM:443/dav?token=abc#frag",
    );
    assert_eq!(normalized, "https://example.com/dav");
    assert!(!normalized.contains("alice") && !normalized.contains("secret"));
    assert!(!normalized.contains("token") && !normalized.contains('#'));
}

#[test]
fn provider_preset_only_touches_endpoint_and_region_and_keeps_prefix() {
    let mut endpoint = "https://old.example.test".to_string();
    let mut region = "old-region".to_string();
    let prefix = "Fullfold";
    apply_form_provider_preset(&mut endpoint, &mut region, " https://new.example.test ", Some("us-east-1"));
    assert_eq!(endpoint, "https://new.example.test");
    assert_eq!(region, "us-east-1");
    assert_eq!(prefix, "Fullfold");
    apply_form_provider_preset(&mut endpoint, &mut region, "", None);
    assert_eq!(endpoint, "https://new.example.test");
    assert_eq!(region, "us-east-1");
    // 预设不清空/覆盖目录（状态层没有传入 prefix 参数）。
    let state_src = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    assert!(state_src.contains("apply_form_provider_preset("));
    assert!(!state_src.contains("cloud_sync_start_run(action, cx)"));
    assert!(cloud_sync_unavailable_reason(false, true, false, false).is_none());
}

#[test]
fn state_sync_mode_prefs_update_keeps_merge_result_independent_in_flow() {
    let mut state = CloudSyncState::default();
    let target = sample_target();
    state.apply_loaded_profile("lib|/tmp/example".into(), Some(CloudSyncPrefs::default()));
    state.mark_connected(target.clone());
    let urls = [
        crate::state::cloud_sync::CloudSyncSyncMode::AutoWithSecure,
        crate::state::cloud_sync::CloudSyncSyncMode::AutoSession,
        crate::state::cloud_sync::CloudSyncSyncMode::Manual,
    ];
    let expected = [(true, true), (true, false), (false, false)];
    for (mode, (auto, secure)) in urls.into_iter().zip(expected) {
        let prefs = state.apply_sync_mode_prefs(mode, &target);
        assert_eq!(prefs.auto_sync, auto);
        assert_eq!(prefs.secure_store, secure);
        assert_eq!(state.page, CloudSyncPage::Connected);
        assert_eq!(state.active_target.as_ref(), Some(&target));
    }
}

#[test]
fn secure_store_failure_keeps_connection_and_auto_wish() {
    let target = sample_target();
    let mut state = CloudSyncState::default();
    state.apply_loaded_profile("lib|/tmp/example".into(), Some(CloudSyncPrefs::default()));
    state.mark_connected(target.clone());
    if let Some(profile) = state.profile.as_mut() {
        profile.auto_sync = true;
        profile.secure_store = true;
    }
    state.pause_for_restore_failure(
        CloudSyncErrorCategory::RestartNeedsCreds,
        "需要重新输入凭据",
        10,
    );
    assert!(state.active_target.is_none());
    let profile = state.profile.as_ref().unwrap();
    assert!(profile.auto_sync, "恢复失败必须保留自动同步意愿");
    assert!(profile.secure_store, "恢复失败不清除安全保存授权");
    assert_eq!(profile.last_error, Some(CloudSyncErrorCategory::RestartNeedsCreds));
    assert_eq!(profile.last_attempt_at, Some(10));
    assert_eq!(profile.last_error_at, Some(10));
    assert_eq!(state.page, CloudSyncPage::Connected);

    // 重新输入凭据连接成功：清除失败，保留 auto 意愿，供调用方只触发一次同步。
    state.mark_connected_after_reauth(target.clone());
    assert!(state.is_connected());
    let profile = state.profile.as_ref().unwrap();
    assert!(profile.auto_sync && profile.secure_store);
    assert_eq!(profile.last_error, None);
    assert_eq!(profile.last_error_message, None);

    state.record_secure_store_failure("系统安全存储不可用", 20);
    assert_eq!(state.active_target.as_ref(), Some(&target), "安全保存失败不影响本次连接");
    let profile = state.profile.as_ref().unwrap();
    assert!(profile.auto_sync, "安全保存失败不丢自动同步意愿");
    assert!(!profile.secure_store);
    assert_eq!(profile.last_error, Some(CloudSyncErrorCategory::SecureStoreFailed));
    assert_eq!(profile.last_attempt_at, Some(20));
    assert_eq!(profile.last_error_at, Some(20));

    state.pause_for_auth_failure();
    assert!(state.active_target.is_none());
    assert!(state.profile.as_ref().unwrap().auto_sync);
    assert!(!state.is_connected());
}

#[test]
fn merge_ready_prefs_disable_auto_and_secure_and_keep_result_summary() {
    let target = sample_target();
    let result = fullfold_core::CloudSyncMergeResult {
        preview: fullfold_core::CloudSyncMergePreview {
            source_library_name: "灵感收藏".into(),
            cloud_library_id: "cloud_a".into(),
            cloud_active_items: 248,
            cloud_trashed_items: 4,
            source_active_items: 36,
            source_trashed_items: 4,
            direct_new: 30,
            same_id_conflict_rekey: 2,
            cloud_purged_rekey: 1,
            identical_skipped: 3,
            source_trash_skipped: 4,
            suspected_duplicate_groups: 2,
            folders_reused: 1,
            folders_created: 1,
            tags_added: 2,
            tag_styles_changed: 1,
            upload_items: 33,
            upload_bytes: 18_600_000,
            upload_batches: 2,
            oversized_items: 0,
        },
        merge_library_id: "merge_b".into(),
        merge_library_name: "灵感收藏（合并）".into(),
        imported_items: 33,
        skipped_identical: 3,
        same_id_conflict_rekey: 2,
        purged_rekey: 1,
        source_trash_skipped: 4,
        source_library_name: "灵感收藏".into(),
    };
    let prefs = crate::state::cloud_sync::merge_ready_prefs(&target, &result);
    assert!(!prefs.auto_sync, "合并切换后必须停在 SyncChoice，不得静默开自动同步");
    assert!(!prefs.secure_store, "合并切换后不得提前写安全存储授权");
    let merge = prefs.last_merge.expect("应持久化合并结果摘要");
    assert_eq!(merge.source_library_name, "灵感收藏");
    assert_eq!(merge.imported_items, 33);
    assert_eq!(merge.skipped_identical, 3);
    assert_eq!(merge.same_id_conflict_rekey, 2);
    assert_eq!(merge.purged_rekey, 1);
    assert_eq!(merge.source_trash_skipped, 4);
    assert_eq!(prefs.endpoint, target.endpoint);
    assert_eq!(prefs.prefix, target.prefix);
}

#[test]
fn merge_and_reconnect_wiring_stays_bounded_and_explicit() {
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let flow = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    let merge = include_str!("../../src/app/cloud_sync_flow_merge.rs");
    let connection = include_str!("../../src/app/cloud_sync_flow_connection.rs");
    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    let credentials = include_str!("../../src/app/cloud_sync_credentials.rs");
    let tasks = include_str!("../../src/app/cloud_sync_credentials_tasks.rs");
    let library_msgs = include_str!("../../src/app/messages_library.rs");
    assert!(flow.contains("cloud_sync_confirm_create_run"));
    assert!(flow.contains("cloud_sync_confirm_join_run"));
    assert!(merge.contains("CloudJob::MergeCancel"));
    assert!(merge.contains("CloudJob::MergeDiscard"));
    assert!(merge.contains("CloudJob::Disconnect"), "合并准备/等待三选期间必须关闭自动同步会话");
    let transitions = include_str!("../../src/state/cloud_sync_transitions.rs");
    assert!(transitions.contains("awaiting_sync_choice = true"));
    assert!(actions.contains("cloud_sync_push_session(false, cx)"), "合并库切换后先不触发上传");
    assert!(messages.contains("cloud_sync_enter_sync_choice(cx)"), "普通连接成功必须进入三选");
    assert!(merge.contains("request_library_switch(dest_root.clone(), cx)"));
    assert!(merge.contains("cloud_sync_merge_prepare_failed"));
    assert!(merge.contains("pending_merge_ready.take()"));
    assert!(transitions.contains("awaiting_sync_choice = false"));
    assert!(merge.contains("plan_sync_mode(mode, was_secure)"));
    assert!(merge.contains("cloud_sync_push_session(plan.trigger_sync, cx)"));
    assert!(merge.contains("last_merge = Some(CloudSyncMergeOutcome::from_result(result))"));
    assert!(messages.contains("cloud_sync_merge_prepare_failed"));
    assert!(messages.contains("merge_result"));
    assert!(messages.contains("cloud_sync_push_session(false, cx)"), "重连成功后不重复触发第二次同步");
    assert!(messages.contains("CloudSyncAction::Create | CloudSyncAction::Join"));
    assert!(connection.contains("cloud_sync_change_account_confirm"));
    assert!(connection.contains("cloud_sync_begin_reconnect_submit"));
    assert!(connection.contains("reconnect_confirm_secure"));
    assert!(actions.contains("CloudJob::RetryFloor"));
    assert!(actions.contains("limit_wait_ms"));
    assert!(credentials.contains("restore_from_secure_store"));
    assert!(credentials.contains("credential_restore_attempted"));
    assert!(credentials.contains("cloud_sync_disable_secure_store_now"));
    assert!(tasks.contains("restore_failure_category"));
    assert!(tasks.contains("cloud_sync_finish_reconnect_secure_update"));
    assert!(tasks.contains("cloud_sync_fail_restore"));
    assert!(
        library_msgs.contains("self.cloud_sync.pending_merge_ready.is_some()")
            && library_msgs.contains("self.cloud_sync_merge_prepare_failed(Some(humanized), cx)"),
        "合并库切换失败必须收口并清理 MergePreparing"
    );
    assert!(library_msgs.contains("self.attach_library(info, window, cx)"));
    assert!(transitions.contains("pub fn fail_merge_prepare"));
}

#[test]
fn form_invalidation_clears_test_inspect_and_confirm_and_ignores_inflight_replies() {
    let mut state = CloudSyncState::default();
    state.test.result = Some(Ok(()));
    state.test.pending = true;
    state.test.request_id = 7;
    state.inspect_pending = true;
    state.inspect_request_id = 11;
    state.inspection = Some(fullfold_core::CloudSyncTargetInspection {
        directory: CloudSyncDirectoryState::LibraryExists,
        library_id: Some("lib_remote".into()),
        active_items: Some(2),
        trashed_items: Some(0),
    });
    state.local_summary = Some(CloudSyncLocalSummary {
        active_items: 3,
        ..Default::default()
    });
    state.inspect_error = Some("旧错误".into());
    state.inspected_target = Some(sample_target());
    state.confirm_action = Some(fullfold_core::CloudSyncAction::Create);
    state.confirm_disconnect = true;
    state.confirm_create = true;
    state.confirm_join = true;
    state.confirm_change_account = true;
    state.confirm_disable_secure = true;
    state.reconnect_confirm_secure = true;
    state.run_target = Some(sample_target());
    state.invalidate_form_checks();
    assert_eq!(state.test.result, None);
    assert!(!state.test.pending);
    assert_eq!(state.test.request_id, 8, "在途测试回执必须因请求号变化被丢弃");
    assert!(!state.inspect_pending);
    assert_eq!(state.inspect_request_id, 12, "在途目录检查回执必须失效");
    assert!(state.inspection.is_none());
    assert_eq!(
        state.local_summary.as_ref().map(|summary| summary.active_items),
        Some(3),
        "表单变化只作废远端检查，不清空本机图库摘要"
    );
    assert!(state.inspect_error.is_none());
    assert!(state.inspected_target.is_none());
    assert!(state.confirm_action.is_none());
    assert!(!state.confirm_disconnect);
    assert!(!state.confirm_create);
    assert!(!state.confirm_join);
    assert!(!state.confirm_change_account);
    assert!(!state.confirm_disable_secure);
    assert!(!state.reconnect_confirm_secure);
    assert!(state.run_target.is_none());
}

#[test]
fn library_reset_invalidates_inflight_local_summary() {
    let mut state = CloudSyncState::default();
    state.local_summary_request_id = 4;
    state.local_summary = Some(CloudSyncLocalSummary {
        active_items: 3,
        ..Default::default()
    });
    state.reset_for_library();
    assert_eq!(state.local_summary_request_id, 5);
    assert!(state.local_summary.is_none());
}

#[test]
fn reset_and_disconnect_keep_library_state_and_never_connect_silently() {
    let target = sample_target();
    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(&target);
    prefs.auto_sync = true;
    prefs.secure_store = true;
    prefs.last_merge = Some(CloudSyncMergeOutcome {
        source_library_name: "灵感收藏".into(),
        imported_items: 9,
        skipped_identical: 1,
        same_id_conflict_rekey: 0,
        purged_rekey: 0,
        source_trash_skipped: 2,
    });
    let mut state = CloudSyncState::default();
    state.apply_loaded_profile("lib_a|/tmp/example".into(), Some(prefs.clone()));
    assert_eq!(state.page, CloudSyncPage::Connected);
    assert!(state.profile.is_some());
    assert!(state.active_target.is_none(), "加载偏好绝不自动重连或提前持有凭据");
    assert!(!state.is_connected());
    assert_eq!(state.profile.as_ref().unwrap().last_merge, prefs.last_merge);

    state.mark_connected(target.clone());
    state.username = "typed".into();
    state.secret = "typed-secret".into();
    state.mark_disconnected();
    assert_eq!(state.page, CloudSyncPage::Disconnected);
    assert!(state.profile.is_some(), "断开保留非敏感 profile 与自动同步意愿");
    assert_eq!(state.profile.as_ref().unwrap().auto_sync, true);
    assert!(state.active_target.is_none());
    assert!(!state.is_connected());
    assert!(state.username.is_empty() && state.secret.is_empty());

    let mut state = CloudSyncState { pending_merge_ready: None, ..Default::default() };
    state.apply_loaded_profile("lib_b|/tmp/b".into(), Some(prefs));
    state.awaiting_sync_choice = true;
    state.sync_choice_is_merge = true;
    state.merge_result = Some(fullfold_core::CloudSyncMergeResult {
        preview: sample_merge_preview(),
        merge_library_id: "merge_b".into(),
        merge_library_name: "合并".into(),
        imported_items: 1,
        skipped_identical: 0,
        same_id_conflict_rekey: 0,
        purged_rekey: 0,
        source_trash_skipped: 0,
        source_library_name: "原库".into(),
    });
    state.mark_disconnected();
    assert!(!state.awaiting_sync_choice);
    assert!(state.merge_result.is_none());
    state.clear_connection();
    assert_eq!(state.page, CloudSyncPage::Home);
    assert!(state.profile.is_none());
    assert!(state.profile_key.is_none());
    assert!(state.active_target.is_none());
    assert_eq!(state.prefix, "Fullfold");
}

fn sample_merge_preview() -> fullfold_core::CloudSyncMergePreview {
    fullfold_core::CloudSyncMergePreview {
        source_library_name: "原库".into(),
        cloud_library_id: "cloud_a".into(),
        cloud_active_items: 1,
        cloud_trashed_items: 0,
        source_active_items: 1,
        source_trashed_items: 0,
        direct_new: 1,
        same_id_conflict_rekey: 0,
        cloud_purged_rekey: 0,
        identical_skipped: 0,
        source_trash_skipped: 0,
        suspected_duplicate_groups: 0,
        folders_reused: 0,
        folders_created: 0,
        tags_added: 0,
        tag_styles_changed: 0,
        upload_items: 1,
        upload_bytes: 10,
        upload_batches: 1,
        oversized_items: 0,
    }
}

#[test]
fn merge_ready_state_enters_sync_choice_and_mode_consumes_pending_keeps_summary() {
    use crate::state::cloud_sync::CloudSyncSyncMode;
    let target = sample_target();
    let result = fullfold_core::CloudSyncMergeResult {
        preview: sample_merge_preview(),
        merge_library_id: "merge_b".into(),
        merge_library_name: "原库（合并）".into(),
        imported_items: 33,
        skipped_identical: 3,
        same_id_conflict_rekey: 2,
        purged_rekey: 1,
        source_trash_skipped: 4,
        source_library_name: "原库".into(),
    };
    let mut state = CloudSyncState::default();
    let profile_key = "merge_b|/tmp/合并".to_string();
    let prefs = crate::state::cloud_sync::merge_ready_prefs(&target, &result);
    state.enter_merge_sync_choice(profile_key.clone(), prefs.clone(), target.clone(), result.clone());
    assert_eq!(state.page, CloudSyncPage::SyncChoice);
    assert_eq!(state.profile_key.as_deref(), Some(profile_key.as_str()));
    assert!(state.awaiting_sync_choice);
    assert!(state.sync_choice_is_merge);
    assert_eq!(state.active_target.as_ref(), Some(&target));
    assert_eq!(state.profile.as_ref().unwrap().last_merge.as_ref().unwrap().imported_items, 33);
    assert_eq!(state.merge_result.as_ref().unwrap().merge_library_id, "merge_b");
    assert!(!state.profile.as_ref().unwrap().auto_sync && !state.profile.as_ref().unwrap().secure_store);

    // 三选 Manual：保留结果展示、清 awaiting/pending_merge_ready、不自动上传。
    let plan = plan_sync_mode(CloudSyncSyncMode::Manual, false);
    let mut mode_prefs = state.profile.clone().unwrap();
    mode_prefs.auto_sync = plan.auto_sync;
    mode_prefs.secure_store = plan.secure_store;
    mode_prefs.last_merge = Some(CloudSyncMergeOutcome::from_result(&result));
    state.enter_connected_after_mode(mode_prefs, Some(result.clone()));
    assert_eq!(state.page, CloudSyncPage::Connected);
    assert!(!state.awaiting_sync_choice);
    assert!(!state.sync_choice_is_merge);
    assert!(state.pending_merge_ready.is_none());
    assert_eq!(state.merge_result.as_ref().unwrap().imported_items, 33);
    assert_eq!(state.profile.as_ref().unwrap().last_merge.as_ref().unwrap().skipped_identical, 3);

    // 三选 AutoSession：自动意愿 true 但授权安全保存 false（仅本次）。
    let auto_plan = plan_sync_mode(CloudSyncSyncMode::AutoSession, false);
    let mut auto_prefs = state.profile.clone().unwrap();
    auto_prefs.auto_sync = auto_plan.auto_sync;
    auto_prefs.secure_store = auto_plan.secure_store;
    state.enter_connected_after_mode(auto_prefs, None);
    assert!(state.profile.as_ref().unwrap().auto_sync);
    assert!(!state.profile.as_ref().unwrap().secure_store);
    assert!(auto_plan.trigger_sync);
    assert!(!plan.trigger_sync, "手动模式选完不自动上传");
}

#[test]
fn merge_switch_failure_clears_pending_merge_keeps_original_connection_and_returns_discard_roots() {
    use crate::state::cloud_sync::PendingCloudMergeReady;
    let target = sample_target();
    let result = fullfold_core::CloudSyncMergeResult {
        preview: sample_merge_preview(),
        merge_library_id: "merge_b".into(),
        merge_library_name: "原库（合并）".into(),
        imported_items: 33,
        skipped_identical: 3,
        same_id_conflict_rekey: 2,
        purged_rekey: 1,
        source_trash_skipped: 4,
        source_library_name: "原库".into(),
    };
    let dest = std::path::PathBuf::from("/tmp/example/原库（合并）");
    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(&target);
    prefs.auto_sync = true;
    let mut state = CloudSyncState::default();
    state.apply_loaded_profile("orig|/tmp/example".into(), Some(prefs.clone()));
    state.mark_connected(target.clone());
    state.page = CloudSyncPage::MergePreparing;
    state.pending_merge_ready = Some(PendingCloudMergeReady {
        target: target.clone(),
        dest_root: dest.clone(),
        dest_name: "原库（合并）".into(),
        source_root: std::path::PathBuf::from("/tmp/example"),
        source_name: "原库".into(),
        result: result.clone(),
    });
    state.merge_dest_root = Some(dest.clone());
    state.merge_apply_pending = true;
    state.merge_progress = Some(fullfold_core::CloudSyncMergeProgress::Prepared);
    state.merge_target = Some(target.clone());

    let discard_roots = state.fail_merge_prepare(Some("无法打开合并图库".into()));
    assert_eq!(discard_roots, vec![dest.clone()], "待丢弃暂存目录需去重");
    assert_eq!(state.page, CloudSyncPage::LocalChoice, "失败不得停留在 MergePreparing");
    assert!(state.pending_merge_ready.is_none());
    assert!(state.merge_dest_root.is_none());
    assert!(!state.merge_apply_pending && !state.merge_preview_pending);
    assert!(state.merge_progress.is_none());
    assert!(state.merge_target.is_none());
    assert_eq!(state.merge_error.as_deref(), Some("无法打开合并图库"));
    // 原库仍打开且连接/偏好不变，云端与原库内容未被改动。
    assert_eq!(state.profile_key.as_deref(), Some("orig|/tmp/example"));
    assert_eq!(state.profile.as_ref().unwrap(), &prefs);
    assert_eq!(state.active_target.as_ref(), Some(&target));
    assert!(state.is_connected());
    // 清理后的重试上下文：预览/结果均清空，可重新开始合并。
    assert!(state.merge_preview.is_none());
    assert!(state.merge_result.is_none());
    assert!(state.pending_merge_ready.is_none());
}

#[test]
fn webdav_root_profile_roundtrip_preserves_empty_prefix_but_legacy_empty_defaults_fullfold() {
    let mut root = CloudSyncPrefs::default();
    root.provider = CloudSyncProvider::WebDav;
    root.prefix.clear();
    root.endpoint = "https://example.test/dav".into();
    root.region = "auto".into();
    let mut map = BTreeMap::new();
    map.insert("lib_root|/tmp/root".to_string(), root.clone());
    let encoded = serialize_prefs_file(&map);
    let parsed = parse_prefs_file(&encoded);
    let restored = parsed.get("lib_root|/tmp/root").expect("应解析根库偏好");
    assert_eq!(restored.prefix, "", "WebDAV 根库空前缀必须原样保留");
    assert_eq!(restored, &root);

    let legacy = serde_json::json!({
        "libraries": {
            "lib_old|/tmp/old": {
                "provider": "webdav",
                "endpoint": "https://example.test/dav",
                "bucket": "",
                "region": "",
                "prefix": "",
                "auto_sync": false,
                "secure_store": false
            }
        }
    })
    .to_string();
    let legacy_map = parse_prefs_file(&legacy);
    assert_eq!(
        legacy_map.get("lib_old|/tmp/old").unwrap().prefix,
        "Fullfold",
        "旧偏好空前缀仍按历史默认 Fullfold"
    );
}

#[test]
fn picker_state_reset_clears_list_and_selection_but_preserves_manual_flag_on_form_edit() {
    let mut state = CloudSyncState::default();
    state.manual_location = true;
    state.manual_exact_root = true;
    state.advanced_open = true;
    state.libraries = Some(fullfold_core::CloudSyncLibraryList::default());
    state.library_list_pending = true;
    state.selected_library = Some(fullfold_core::CloudSyncLibraryEntry {
        name: "Beta".into(),
        location: "Beta".into(),
        library_id: "lib_b".into(),
    });
    state.inspect_purpose = crate::state::cloud_sync::CloudInspectPurpose::PickExisting;
    state.create_base_location = "Base".into();
    state.create_attempt = 2;
    state.generated_create_location = Some("Base-3".into());
    let request_id = state.library_list_request_id;
    state.invalidate_form_checks();
    assert!(state.libraries.is_none());
    assert!(!state.library_list_pending);
    assert_ne!(state.library_list_request_id, request_id);
    assert!(state.selected_library.is_none());
    assert_eq!(
        state.inspect_purpose,
        crate::state::cloud_sync::CloudInspectPurpose::Manual
    );
    assert!(state.create_base_location.is_empty());
    assert_eq!(state.create_attempt, 0);
    assert!(state.generated_create_location.is_none());
    assert!(state.manual_location && state.manual_exact_root, "表单编辑保留手动位置开关");

    state.reset_library_discovery();
    assert!(!state.manual_location && !state.manual_exact_root);
}

#[test]
fn webdav_explicit_root_target_builds_empty_prefix_only_when_marked_exact_root() {
    let mut state = CloudSyncState::default();
    state.provider = CloudSyncProvider::WebDav;
    state.endpoint = "https://example.test/dav/".into();
    state.username = "alice".into();
    state.secret = "example-secret".into();
    state.prefix.clear();
    state.manual_exact_root = true;
    assert_eq!(state.build_target().unwrap().prefix, "");
    state.manual_exact_root = false;
    assert_eq!(state.build_target().unwrap().prefix, "Fullfold");

    state.provider = CloudSyncProvider::S3;
    state.bucket = "bucket".into();
    state.username = "alice".into();
    state.secret = "example-secret".into();
    state.prefix.clear();
    state.manual_exact_root = true;
    assert_eq!(state.build_target().unwrap().prefix, "Fullfold", "S3 空前缀保持旧默认");
}
