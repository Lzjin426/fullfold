//! devtools 云同步场景探针单测：场景映射、状态序列化与无密钥泄漏。

use super::*;

#[test]
fn parses_all_cloud_scene_names() {
    for (raw, kind) in [
        ("start", SceneKind::Start),
        ("s3_form", SceneKind::S3Form),
        ("webdav_form", SceneKind::WebDavForm),
        ("deploy_wizard", SceneKind::DeployWizard),
        ("selfhost_key_form", SceneKind::SelfHostedKeyForm),
        ("selfhost_pair_form", SceneKind::SelfHostedPairForm),
        ("running", SceneKind::Running),
        ("devices", SceneKind::Devices),
        ("deploy_progress", SceneKind::DeployProgress),
        ("deploy_paused", SceneKind::DeployPaused),
        ("deploy_failed", SceneKind::DeployFailed),
        ("conflict", SceneKind::Conflict),
        ("receipt", SceneKind::Receipt),
        ("history", SceneKind::History),
        ("scope_choose", SceneKind::ScopeChoose),
        ("scope_warn", SceneKind::ScopeWarn),
        ("scope_unknown", SceneKind::ScopeUnknown),
        ("scope_deferred", SceneKind::ScopeDeferred),
        ("first_sync", SceneKind::FirstSync),
        ("first_sync_paused", SceneKind::FirstSyncPaused),
        ("first_sync_blocked", SceneKind::FirstSyncBlocked),
    ] {
        assert_eq!(parse_scene(raw), Some(kind), "{raw}");
    }
    assert_eq!(parse_scene("unknown"), None);
    assert_eq!(form_samples(CloudSyncScene::S3Form)[1], "alice-clips");
    assert_eq!(form_samples(CloudSyncScene::WebDavForm)[0], "https://dav.example.com/dav");
    assert_eq!(form_samples(CloudSyncScene::SelfHostedPairForm)[1], "qp_example");
}

#[test]
fn status_seed_maps_to_real_derived_status() {
    let now = 1_000_000;
    for (key, expected) in [
        ("synced", "Synced"),
        ("syncing", "Syncing"),
        ("offline", "OfflineStaged"),
        ("quota", "QuotaFull"),
        ("conflict", "Conflict"),
        ("auth_expired", "AuthExpired"),
        ("error", "Error"),
        ("paused", "Paused"),
        ("disabled", "Disabled"),
    ] {
        let seed = status_seed(key, now);
        let mut cs = CloudSyncState::new();
        cs.connection = Some(backend_config("s3"));
        cs.sync_start = fullfold_core::sync::SyncStartState::Started;
        cs.enabled = seed.enabled;
        cs.paused = seed.paused;
        cs.syncing = seed.syncing;
        cs.last_failure = seed.failure;
        cs.open_conflicts = seed.open_conflicts;
        cs.recompute_status();
        assert_eq!(status_name(&cs.status), expected, "{key}");
    }
    let busy = status_seed("offline", now);
    assert_eq!(busy.backoff_until, Some(now + 30_000));
    assert_eq!(busy.attempts, 1);
}

#[test]
fn state_json_maps_scenes_and_never_leaks_secrets() {
    let now = 1_000_000;
    let mut cs = CloudSyncState::new();
    cs.connection = Some(CloudConnectionConfig::new_s3(
        "S3",
        "https://alice:pass@sync.example.com:8443/secret-path?token=abc",
        "alice-clips",
        "auto",
        "fullfold",
    ));
    cs.key_hint = Some("qk_••••1a2b".to_string());
    cs.pairing_code = Some(PairingCodeView {
        code: "qp_plaintext_marker".to_string(),
        expires_at_ms: now + 598_000,
    });
    cs.revealed_connection_key = Some(RevealedConnectionKey::new(
        "qk_revealed_marker".to_string(),
    ));
    cs.status = CloudSyncStatus::QuotaFull;
    cs.enabled = true;
    cs.sync_videos = true;
    cs.last_conflict_resolution = Some(ConflictResolution {
        conflict_id: "cf_1".to_string(),
        choice: ConflictChoice::KeepLocal,
        undo_token: "undo_secret_token".to_string(),
        undo_expires_ms: now + 500,
        duplicate_path: None,
    });
    cs.conflict_undo_item = Some("item-a".to_string());
    let mut ui = CloudSyncUiState::new();
    let value = cloud_state_json(&cs, &ui, false, Some("item-a"), now);
    let text = value.to_string();
    for forbidden in [
        "qp_plaintext_marker",
        "qk_revealed_marker",
        "undo_secret_token",
        "secret-path",
        "token=abc",
        "pass@",
    ] {
        assert!(!text.contains(forbidden), "状态文件泄漏敏感信息：{forbidden}");
    }
    assert_eq!(value["scene"], "receipt");
    assert_eq!(value["backend_kind"], "s3");
    assert_eq!(value["backend_host"], "sync.example.com");
    assert_eq!(value["status"], "QuotaFull");
    assert_eq!(value["undo_visible"], true);
    assert_eq!(value["undo_remaining_ms"], 500);
    assert_eq!(value["pairing_code_present"], true);
    assert_eq!(value["key_hint"], "qk_••••1a2b");

    ui.scene = CloudSyncScene::DevicesPairing;
    assert_eq!(cloud_state_json(&cs, &ui, true, None, now)["scene"], "devices");
    ui.scene = CloudSyncScene::S3Form;
    cs.history_open = true;
    assert_eq!(cloud_state_json(&cs, &ui, true, None, now)["scene"], "history");
}

#[test]
fn conflict_demo_record_binds_item_and_expands_diff() {
    let now = 1_000_000;
    let (record, ours, theirs) = demo_conflict("item-a", "2026/2026-12/item-a", now);
    assert_eq!(record.item_id, "item-a");
    assert_eq!(record.path, "2026/2026-12/item-a/files/content.md");
    assert_eq!(record.blocks.len(), 2);
    assert!(record.ours_updated_at_ms > record.theirs_updated_at_ms);
    assert!(!word_diff(&ours, &theirs).is_empty());
    let mut deploy = DeployProgress::default();
    assert_eq!(deploy_status_name(&deploy), "idle");
    deploy.elapsed_secs = 9.0;
    deploy.status = DeployStatus::Running;
    deploy.pause();
    assert_eq!(deploy_status_name(&deploy), "paused");
    deploy.fail("失败");
    assert_eq!(deploy_status_name(&deploy), "failed");
}

#[test]
fn running_scenes_seed_started_scope_and_never_derive_disabled() {
    use fullfold_core::sync::SyncStartState;
    for videos in [false, true] {
        let (scope, start, quota) = crate::devtools::cloud_scene_scope::running_scope_seed(videos);
        assert_eq!(start, SyncStartState::Started);
        assert_eq!(scope.videos, videos);
        assert!(scope.images && scope.clips);
        let mut cs = CloudSyncState::new();
        cs.connection = Some(backend_config("s3"));
        cs.library_id = Some("lib_demo".to_string());
        cs.enabled = true;
        cs.sync_videos = scope.videos;
        cs.sync_scope = scope;
        cs.sync_start = start;
        cs.capacity = Some(crate::devtools::cloud_scene_scope::sample_capacity(scope, quota));
        cs.last_sync_ms = Some(1_000);
        cs.recompute_status();
        assert_eq!(status_name(&cs.status), "Synced", "running 旧场景不得推导为 Disabled");
        let view = cs.scope_view();
        assert!(view.started() && view.first_sync_completed);
        assert_eq!(view.entry_scene(), CloudSyncScene::Running);
        assert_eq!(view.selection, scope);
        assert!(cs.can_manual_sync());
    }
}

#[test]
fn scope_scenes_seed_notstarted_deferred_started_correctly() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    for (kind, expect_start, expect_videos, expect_phase, expect_scene) in [
        (
            SceneKind::ScopeChoose,
            SyncStartState::NotStarted,
            false,
            ScopeFlowPhase::Choosing,
            CloudSyncScene::ScopeChoose,
        ),
        (
            SceneKind::ScopeWarn,
            SyncStartState::NotStarted,
            true,
            ScopeFlowPhase::Choosing,
            CloudSyncScene::ScopeChoose,
        ),
        (
            SceneKind::ScopeUnknown,
            SyncStartState::NotStarted,
            false,
            ScopeFlowPhase::Choosing,
            CloudSyncScene::ScopeChoose,
        ),
        (
            SceneKind::ScopeDeferred,
            SyncStartState::Deferred,
            false,
            ScopeFlowPhase::Deferred,
            CloudSyncScene::ScopeDeferred,
        ),
        (
            SceneKind::FirstSync,
            SyncStartState::Started,
            false,
            ScopeFlowPhase::Started,
            CloudSyncScene::Running,
        ),
        (
            SceneKind::FirstSyncPaused,
            SyncStartState::Started,
            false,
            ScopeFlowPhase::Started,
            CloudSyncScene::Running,
        ),
        (
            SceneKind::FirstSyncBlocked,
            SyncStartState::Started,
            false,
            ScopeFlowPhase::Started,
            CloudSyncScene::Running,
        ),
    ] {
        let input_videos = kind == SceneKind::ScopeWarn;
        let (scope, start, quota) =
            crate::devtools::cloud_scene_scope::scope_seed_for_kind(kind, input_videos);
        assert_eq!(start, expect_start, "{kind:?}");
        assert_eq!(scope.videos, expect_videos, "{kind:?}");
        if kind == SceneKind::ScopeDeferred {
            assert_eq!(scope, SyncScope::default(), "稍后设置默认勾选且重启不自动传");
        }
        let mut cs = CloudSyncState::new();
        cs.connection = Some(backend_config("webdav"));
        cs.enabled = true;
        cs.sync_scope = scope;
        cs.sync_start = start;
        cs.capacity = Some(crate::devtools::cloud_scene_scope::sample_capacity(scope, quota));
        cs.recompute_status();
        let view = cs.scope_view();
        assert_eq!(view.phase, expect_phase, "{kind:?}");
        assert_eq!(view.entry_scene(), expect_scene, "{kind:?}");
        if !start.is_started() {
            assert!(!cs.can_manual_sync(), "{kind:?} 未开始不得放行");
            assert_eq!(status_name(&cs.status), "Disabled", "{kind:?}");
        }
    }
}

#[test]
fn legacy_started_state_is_not_shown_scope_choice_and_not_blocked_without_capacity() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    let mut cs = CloudSyncState::new();
    cs.connection = Some(backend_config("webdav"));
    cs.enabled = true;
    // 旧库/旧状态：迁移为 Started，沿用旧 sync_videos=true；容量尚未查询（None）也不阻断。
    cs.sync_scope = SyncScope {
        images: true,
        clips: true,
        videos: true,
    };
    cs.sync_videos = true;
    cs.sync_start = SyncStartState::Started;
    cs.capacity = None;
    cs.last_sync_ms = None;
    cs.recompute_status();
    let view = cs.scope_view();
    assert!(view.started() && !view.deferred());
    assert_eq!(view.entry_scene(), CloudSyncScene::Running);
    assert_eq!(view.selection.videos, true);
    assert!(cs.can_manual_sync());
    assert!(cs.can_auto_request(0));
    assert_ne!(status_name(&cs.status), "Disabled");
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry_with_scope(true, &view);
    assert_eq!(ui.scene, CloudSyncScene::Running);
    // 容量未知只影响容量条提示，不改变 Started 门。
    assert_eq!(view.evaluation().unknown, true);
    assert!(view.evaluation().can_start);
}

#[test]
fn notstarted_or_missing_capacity_never_releases_upload_from_ui() {
    use fullfold_core::sync::SyncStartState;
    let mut cs = CloudSyncState::new();
    assert_eq!(cs.sync_start, SyncStartState::NotStarted);
    assert!(!cs.scope_started());
    cs.reset_for_library(Some("lib_test".to_string()));
    cs.connection = Some(backend_config("webdav"));
    cs.enabled = true;
    cs.recompute_status();
    let view = cs.scope_view();
    assert_eq!(view.phase, ScopeFlowPhase::Choosing);
    assert_eq!(view.entry_scene(), CloudSyncScene::ScopeChoose);
    assert!(!cs.can_manual_sync());
    assert!(!cs.can_auto_request(0));
    // 容量/状态查询失败（含状态文件缺失/损坏由底层报错）不得从界面侧放行上传。
    cs.library_gen = 1;
    assert!(cs.apply_capacity(1, Err("状态文件损坏".to_string())));
    assert_eq!(cs.sync_start, SyncStartState::NotStarted);
    assert!(cs.capacity.is_none());
    assert!(!cs.can_manual_sync());
    assert_eq!(cs.scope_view().entry_scene(), CloudSyncScene::ScopeChoose);
}
