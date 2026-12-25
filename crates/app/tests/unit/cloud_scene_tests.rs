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
