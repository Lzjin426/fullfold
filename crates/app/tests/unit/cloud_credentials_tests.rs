//! 云同步安全存储：作用域键、载荷校验、隔离替身与回执代次回归。

use super::*;
use fullfold_core::CloudSyncProvider;
use std::path::Path;

fn webdav_target(url: &str, user: &str, secret: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: url.to_string(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: String::new(),
        path_style: None,
        username: user.into(),
        secret: secret.into(),
        session_token: None,
    }
}

fn s3_target() -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: "https://s3.example.test".into(),
        bucket: "bucket-a".into(),
        region: "auto".into(),
        prefix: "team/library".into(),
        path_style: None,
        username: "ALICEACCESS".into(),
        secret: "alice-secret-value".into(),
        session_token: Some("alice-session-token".into()),
    }
}

fn link_for(
    edition: &str,
    lib_id: &str,
    root: &str,
    instance: &str,
    service: CredentialService,
) -> CredentialLink {
    CredentialLink::new(edition, lib_id, root, instance, service)
}

#[test]
fn endpoint_and_service_normalization_are_canonical_and_isolated() {
    assert_eq!(
        normalize_endpoint(" HTTPS://Example.COM:443/dav/ "),
        "https://example.com/dav"
    );
    assert_eq!(normalize_endpoint("http://Host:80/"), "http://host");
    assert_eq!(normalize_endpoint("https://host/dav"), "https://host/dav");
    assert_ne!(
        normalize_endpoint("https://host/DAV"),
        normalize_endpoint("https://host/dav"),
        "路径区分大小写"
    );
    let webdav_a = CredentialService::new(
        CloudSyncProvider::WebDav,
        "https://dav.example.test/",
        "ignored-bucket",
        "ignored-region",
        "ignored-prefix",
        Some(true),
    );
    let webdav_b = CredentialService::new(
        CloudSyncProvider::WebDav,
        "HTTPS://DAV.EXAMPLE.TEST:443",
        "",
        "",
        "ignored-prefix",
        None,
    );
    assert_eq!(webdav_a, webdav_b);
    assert!(webdav_a.bucket.is_empty());
    assert_eq!(webdav_a.prefix, "ignored-prefix");
    let s3_a = CredentialService::new(
        CloudSyncProvider::S3,
        "https://s3.example.test/",
        "bucket",
        "",
        "/team/library/",
        None,
    );
    assert_eq!(s3_a.region, "auto");
    assert_eq!(s3_a.prefix, "team/library");
    let s3_b = CredentialService::new(
        CloudSyncProvider::S3,
        "https://s3.example.test",
        "bucket",
        "auto",
        "team/library",
        None,
    );
    assert_eq!(s3_a, s3_b);
    let s3_path = CredentialService::new(
        CloudSyncProvider::S3,
        "https://s3.example.test",
        "bucket",
        "auto",
        "team/library",
        Some(true),
    );
    assert_ne!(s3_a, s3_path, "寻址方式也是目标身份的一部分");
}

#[test]
fn credential_key_isolates_edition_library_root_instance_and_target() {
    let service = CredentialService::from_target(&s3_target());
    let base = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-a",
        "inst_a",
        service.clone(),
    );
    assert!(base.key.starts_with("fullfold-cloud-sync:v1:fullfold-dev:"));
    assert!(!base.key.contains("ALICE") && !base.key.contains("alice-secret"));
    assert_eq!(base.binding.len(), 64);
    for other in [
        link_for("fullfold", "lib_1", "/tmp/lib-a", "inst_a", service.clone()),
        link_for(
            "fullfold-dev",
            "lib_2",
            "/tmp/lib-a",
            "inst_a",
            service.clone(),
        ),
        link_for(
            "fullfold-dev",
            "lib_1",
            "/tmp/lib-other",
            "inst_a",
            service.clone(),
        ),
        link_for(
            "fullfold-dev",
            "lib_1",
            "/tmp/lib-a",
            "inst_b",
            service.clone(),
        ),
        link_for(
            "fullfold-dev",
            "lib_1",
            "/tmp/lib-a",
            "inst_a",
            CredentialService::new(
                CloudSyncProvider::S3,
                "https://other.example.test",
                "bucket-a",
                "auto",
                "team/library",
                None,
            ),
        ),
        link_for(
            "fullfold-dev",
            "lib_1",
            "/tmp/lib-a",
            "inst_a",
            CredentialService::new(
                CloudSyncProvider::S3,
                "https://s3.example.test",
                "bucket-b",
                "auto",
                "team/library",
                None,
            ),
        ),
        link_for(
            "fullfold-dev",
            "lib_1",
            "/tmp/lib-a",
            "inst_a",
            CredentialService::new(
                CloudSyncProvider::S3,
                "https://s3.example.test",
                "bucket-a",
                "auto",
                "other/prefix",
                None,
            ),
        ),
    ] {
        assert_ne!(base.key, other.key);
        assert_ne!(base.binding, other.binding);
    }
    let same = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-a/",
        "inst_a",
        CredentialService::new(
            CloudSyncProvider::S3,
            "HTTPS://S3.EXAMPLE.TEST:443/",
            "bucket-a",
            "auto",
            "/team/library/",
            None,
        ),
    );
    assert_eq!(base.key, same.key);
    assert_eq!(base.binding, same.binding);
}

#[test]
fn payload_roundtrip_rejects_mismatch_and_never_leaks_via_debug() {
    let target = s3_target();
    let link = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-a",
        "inst_a",
        CredentialService::from_target(&target),
    );
    let bytes = encode_credential(&link, &target).unwrap();
    let restored = decode_credential(&link, CREDENTIAL_ACCOUNT, &bytes).unwrap();
    assert_eq!(restored.username, "ALICEACCESS");
    assert_eq!(restored.secret, "alice-secret-value");
    assert_eq!(
        restored.session_token.as_deref(),
        Some("alice-session-token")
    );
    let debug = format!("{restored:?}");
    assert!(!debug.contains("ALICEACCESS"));
    assert!(!debug.contains("alice-secret-value"));
    assert!(!debug.contains("alice-session-token"));
    assert_eq!(restored.into_target(&link.service), target);

    let wrong_account = decode_credential(&link, "other-account", &bytes);
    assert_eq!(wrong_account, Err(CredentialFailure::Invalid));
    let other_link = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-a",
        "inst_a",
        CredentialService::new(
            CloudSyncProvider::WebDav,
            "https://dav.example.test/",
            "",
            "",
            "",
            None,
        ),
    );
    assert_eq!(
        decode_credential(&other_link, CREDENTIAL_ACCOUNT, &bytes),
        Err(CredentialFailure::Invalid)
    );
    // 修改设置目标后，旧链接不能把旧凭据编码成新站点的目标。
    let new_target = webdav_target("https://evil.example.test/", "alice", "secret");
    assert_eq!(
        encode_credential(&link, &new_target),
        Err(CredentialFailure::Invalid)
    );
    // 篡改 provider 字段。
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    value["provider"] = serde_json::Value::String("webdav".into());
    let tampered = serde_json::to_vec(&value).unwrap();
    assert_eq!(
        decode_credential(&link, CREDENTIAL_ACCOUNT, &tampered),
        Err(CredentialFailure::Invalid)
    );
    // 空 S3 Secret 不接受。
    let mut no_secret = s3_target();
    no_secret.secret.clear();
    let bytes = encode_credential(&link, &no_secret).unwrap();
    assert_eq!(
        decode_credential(&link, CREDENTIAL_ACCOUNT, &bytes),
        Err(CredentialFailure::Invalid)
    );
}

#[test]
fn instance_id_is_stable_per_directory_and_separate_across_directories() {
    let root = tempfile::tempdir().unwrap();
    let dir_a = root.path().join("a");
    let dir_b = root.path().join("b");
    let first = load_or_create_instance_id_in(&dir_a).unwrap();
    let again = load_or_create_instance_id_in(&dir_a).unwrap();
    let other = load_or_create_instance_id_in(&dir_b).unwrap();
    assert_eq!(first, again);
    assert_ne!(first, other);
    assert!(valid_instance_id(&first));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir_a.join(CREDENTIAL_INSTANCE_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn substitute_vault_saves_restores_after_restart_deletes_and_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("substitute-vault.json");
    let vault = CredentialVault::substitute_file(path.clone(), SubstituteFailure::None);
    let target = s3_target();
    let link = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-a",
        "inst_a",
        CredentialService::from_target(&target),
    );
    let payload = encode_credential(&link, &target).unwrap();
    let substitute = |vault: &CredentialVault| match &vault.mode {
        VaultMode::Substitute(state) => state.clone(),
        VaultMode::System => panic!("应使用隔离替身"),
    };
    assert!(!vault.is_system());
    substitute(&vault)
        .write(&link.key, CREDENTIAL_ACCOUNT, &payload)
        .unwrap();
    let file_text = std::fs::read_to_string(&path).unwrap();
    assert!(!file_text.contains("alice-secret-value"));
    assert!(!file_text.contains("ALICEACCESS"));
    let (account, data) = substitute(&vault).read(&link.key).unwrap().unwrap();
    assert_eq!(account, CREDENTIAL_ACCOUNT);
    assert_eq!(
        decode_credential(&link, &account, &data).unwrap().secret,
        "alice-secret-value"
    );

    // 模拟重启：新进程/新替身实例从同一隔离文件恢复。
    let restarted = CredentialVault::substitute_file(path.clone(), SubstituteFailure::None);
    let (account, data) = substitute(&restarted).read(&link.key).unwrap().unwrap();
    assert_eq!(
        decode_credential(&link, &account, &data).unwrap().secret,
        "alice-secret-value"
    );
    // 同名不同库不会读到旧条目。
    let other_link = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-same-name-different-root",
        "inst_a",
        CredentialService::from_target(&target),
    );
    assert!(
        substitute(&restarted)
            .read(&other_link.key)
            .unwrap()
            .is_none()
    );

    substitute(&restarted).delete(&link.key).unwrap();
    let after_delete = CredentialVault::substitute_file(path.clone(), SubstituteFailure::None);
    assert!(substitute(&after_delete).read(&link.key).unwrap().is_none());

    for failure in [SubstituteFailure::Unavailable, SubstituteFailure::Denied] {
        let failing = CredentialVault::substitute_memory(failure);
        let state = substitute(&failing);
        assert!(state.read(&link.key).is_err());
        assert!(
            state
                .write(&link.key, CREDENTIAL_ACCOUNT, &payload)
                .is_err()
        );
        assert!(state.delete(&link.key).is_err());
    }
    let denied = CredentialVault::substitute_memory(SubstituteFailure::Denied);
    assert_eq!(
        substitute(&denied).write(&link.key, CREDENTIAL_ACCOUNT, &payload),
        Err(CredentialFailure::Denied)
    );
    let unavailable = CredentialVault::substitute_memory(SubstituteFailure::Unavailable);
    assert_eq!(
        substitute(&unavailable).read(&link.key),
        Err(CredentialFailure::Unavailable)
    );
    let delete_only = CredentialVault::substitute_memory(SubstituteFailure::Delete);
    let state = substitute(&delete_only);
    state.write(&link.key, CREDENTIAL_ACCOUNT, &payload).unwrap();
    assert!(state.read(&link.key).unwrap().is_some());
    assert_eq!(state.delete(&link.key), Err(CredentialFailure::Storage));
    assert!(state.read(&link.key).unwrap().is_some());
}

#[test]
fn stale_write_cleanup_never_deletes_newer_authorization_and_still_cleans_without_one() {
    use crate::state::cloud_sync::{
        CloudCredentialAction, CloudCredentialReason, CloudCredentialTask, CloudSyncState,
    };
    use std::collections::{BTreeMap, VecDeque};

    let target = webdav_target("http://127.0.0.1:9/dav", "alice", "secret-value");
    let link = link_for(
        "fullfold-dev",
        "lib_1",
        "/tmp/lib-a",
        "inst_a",
        CredentialService::from_target(&target),
    );
    let key = link.key.clone();
    let stamp = "lib_1|/tmp/lib-a".to_string();
    let task = |id, generation, reason, action| CloudCredentialTask {
        id,
        generation,
        library_stamp: stamp.clone(),
        profile_key: "profile".into(),
        reason,
        action,
    };
    let write = |id, generation| {
        task(
            id,
            generation,
            CloudCredentialReason::Save,
            CloudCredentialAction::Write {
                key: key.clone(),
                link: link.clone(),
                target: target.clone(),
            },
        )
    };
    let delete = |id, generation, reason| {
        task(
            id,
            generation,
            reason,
            CloudCredentialAction::Delete { key: key.clone() },
        )
    };
    let run_queue = |state: &mut CloudSyncState, store: &mut BTreeMap<String, String>| {
        while let Some(task) = state.credential_queue.pop_front() {
            let task_id = task.id;
            let kind = task.kind();
            match task.action {
                CloudCredentialAction::Delete { key } => {
                    store.remove(&key);
                }
                CloudCredentialAction::Write { key, .. } => {
                    store.insert(key, "new-value".into());
                }
                CloudCredentialAction::Read { .. } => {}
            }
            state.credential_in_flight = Some((task_id, kind));
            state.refresh_credential_busy_flags();
            state.credential_in_flight = None;
            state.refresh_credential_busy_flags();
        }
    };

    // 保存中 → 关 → 再开：队列 D2 → Cleanup → W3，清理必须先于新授权，不能删掉新值。
    let mut reopen = CloudSyncState::default();
    reopen.credential_generation = 4;
    reopen.credential_saving = true;
    reopen.credential_queue = VecDeque::from([
        delete(2, 3, CloudCredentialReason::ToggleOff),
        write(3, 4),
    ]);
    let cleanup_id = reopen.queue_stale_write_cleanup(key.clone(), stamp.clone());
    let order: Vec<_> = reopen
        .credential_queue
        .iter()
        .map(|task| task.reason)
        .collect();
    assert_eq!(
        order,
        vec![
            CloudCredentialReason::ToggleOff,
            CloudCredentialReason::CleanupInvalid,
            CloudCredentialReason::Save
        ]
    );
    assert_eq!(reopen.credential_queue[1].id, cleanup_id);
    assert_eq!(reopen.credential_queue[1].generation, 4);
    assert!(reopen.credential_deleting);
    let mut store = BTreeMap::from([(key.clone(), "old-value".to_string())]);
    run_queue(&mut reopen, &mut store);
    assert_eq!(store.get(&key).map(String::as_str), Some("new-value"));
    assert!(!reopen.credential_deleting && !reopen.credential_saving);

    // 保存中断开后重连同一目标：同样不能把 Cleanup 排到新写入之后。
    let mut reconnect = CloudSyncState::default();
    reconnect.credential_generation = 4;
    reconnect.credential_saving = true;
    reconnect.credential_queue = VecDeque::from([
        delete(2, 3, CloudCredentialReason::Disconnect),
        write(3, 4),
    ]);
    reconnect.queue_stale_write_cleanup(key.clone(), stamp.clone());
    let order: Vec<_> = reconnect
        .credential_queue
        .iter()
        .map(|task| task.reason)
        .collect();
    assert_eq!(
        order,
        vec![
            CloudCredentialReason::Disconnect,
            CloudCredentialReason::CleanupInvalid,
            CloudCredentialReason::Save
        ]
    );
    let mut store = BTreeMap::from([(key.clone(), "old-value".to_string())]);
    run_queue(&mut reconnect, &mut store);
    assert_eq!(store.get(&key).map(String::as_str), Some("new-value"));

    // 没有新授权时旧写入清理仍必须保留并真正删除旧记录，不能因代次过期就整体忽略。
    for queued in [
        VecDeque::from([delete(2, 4, CloudCredentialReason::ToggleOff)]),
        VecDeque::new(),
    ] {
        let mut cleanup_only = CloudSyncState::default();
        cleanup_only.credential_generation = 4;
        cleanup_only.credential_queue = queued;
        let cleanup_id = cleanup_only.queue_stale_write_cleanup(key.clone(), stamp.clone());
        assert!(
            cleanup_only.credential_queue.iter().any(|task| {
                task.id == cleanup_id
                    && task.reason == CloudCredentialReason::CleanupInvalid
                    && matches!(task.action, CloudCredentialAction::Delete { .. })
            }),
            "没有后续授权时也必须保留过期清理任务"
        );
        let mut store = BTreeMap::from([(key.clone(), "old-value".to_string())]);
        run_queue(&mut cleanup_only, &mut store);
        assert!(store.is_empty());
        assert!(!cleanup_only.credential_deleting && !cleanup_only.credential_saving);
    }
}

#[test]
fn receipt_generation_rejects_stale_library_or_profile_replies() {
    assert!(receipt_is_current(
        3,
        "lib-a|/a",
        "lib-a|/a",
        3,
        Some("lib-a|/a"),
        Some("lib-a|/a")
    ));
    assert!(!receipt_is_current(
        2,
        "lib-a|/a",
        "lib-a|/a",
        3,
        Some("lib-a|/a"),
        Some("lib-a|/a")
    ));
    assert!(!receipt_is_current(
        3,
        "lib-a|/a",
        "lib-a|/a",
        3,
        Some("lib-b|/b"),
        Some("lib-b|/b")
    ));
    assert!(!receipt_is_current(
        3,
        "lib-a|/a",
        "lib-a|/a",
        3,
        Some("lib-a|/a"),
        None
    ));
}

#[test]
fn body_conflict_path_is_safe_and_restricted_to_library_text_copies() {
    assert!(is_body_conflict_path("files/conflict-abc123-content.md"));
    assert!(is_body_conflict_path("conflict-abc123-content.md"));
    assert!(!is_body_conflict_path("files/conflict-abc123-cover.png"));
    assert!(!is_body_conflict_path("files/resume.exe"));
    assert!(!is_body_conflict_path("files/content.md"));

    let root = tempfile::tempdir().unwrap();
    let item = root.path().join("items").join("cap_1").join("files");
    std::fs::create_dir_all(&item).unwrap();
    let body = item.join("conflict-abc-content.md");
    std::fs::write(&body, "# 原文\n\n正文内容").unwrap();
    assert_eq!(
        read_conflict_body_text(root.path(), &body).unwrap(),
        "# 原文\n\n正文内容"
    );
    let exe = item.join("conflict-abc-run.exe");
    std::fs::write(&exe, b"MZ").unwrap();
    assert!(read_conflict_body_text(root.path(), &exe).is_err());
    let other = item.join("conflict-abc-cover.png");
    std::fs::write(&other, b"png").unwrap();
    assert!(read_conflict_body_text(root.path(), &other).is_err());

    let outside = tempfile::tempdir().unwrap();
    let outside_body = outside.path().join("conflict-out-content.md");
    std::fs::write(&outside_body, "outside").unwrap();
    assert!(read_conflict_body_text(root.path(), &outside_body).is_err());

    let big = item.join("conflict-big-content.md");
    std::fs::write(&big, vec![b'a'; MAX_CONFLICT_BODY_BYTES as usize + 1]).unwrap();
    assert!(read_conflict_body_text(root.path(), &big).is_err());

    #[cfg(unix)]
    {
        let link_file = item.join("conflict-link-content.md");
        std::os::unix::fs::symlink(&body, &link_file).unwrap();
        assert!(read_conflict_body_text(root.path(), &link_file).is_err());
    }
}

#[test]
fn credential_files_never_log_and_ui_keeps_secret_inputs_masked() {
    let credentials = include_str!("../../src/state/cloud_credentials.rs");
    let flow = include_str!("../../src/app/cloud_sync_credentials.rs");
    let tasks = include_str!("../../src/app/cloud_sync_credentials_tasks.rs");
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    for text in [credentials, flow, tasks, actions] {
        for forbidden in ["eprintln!", "println!", "dbg!(", "logging::line"] {
            assert!(
                !text.contains(forbidden),
                "云同步凭据模块不得输出日志：{forbidden}"
            );
        }
    }
    let ui = include_str!("../../src/ui/settings/cloud_sync.rs");
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    let form_controls = include_str!("../../src/ui/settings/cloud_sync_form_controls.rs");
    let library = include_str!("../../src/ui/settings/cloud_sync_library.rs");
    assert!(ui.contains("state = state.masked(true)"));
    assert!(ui.contains("secret: make_input!(secret_value, p_secret, true)"));
    assert!(ui.contains("session_token: make_input!(token_value, p_token, true)"));
    assert!(form_controls.contains("Input::new(input).appearance(false)"));
    assert!(onboarding.contains("cloud_secret_field"));
    assert!(library.contains("系统安全保存"));
    assert!(library.contains("允许系统在本机保存凭据，重启后仍能自动连接。"));
    assert!(ui.contains("普通视频原件与实况照片的伴生视频留在本机"));
    assert!(ui.contains("视频只同步标题、封面和配图等信息，原件不同步。"));
}

#[test]
fn conflict_ui_uses_unique_ids_and_never_opens_cloud_attachments_with_system_app() {
    let conflicts = include_str!("../../src/ui/settings/cloud_sync_conflicts.rs");
    assert!(conflicts.contains("set:conn:cloud:conflict-reveal-{conflict_index}"));
    assert!(conflicts.contains("set:conn:cloud:conflict-body-{conflict_index}"));
    assert!(conflicts.contains("set:conn:cloud:conflict-body-view-{conflict_index}"));
    assert!(conflicts.contains("cloud_sync_request_conflict_body"));
    assert!(!conflicts.contains("Job::OpenPath"));
    assert!(conflicts.contains("Job::RevealPath"));
    assert!(conflicts.contains("readonly(true)"));
}
