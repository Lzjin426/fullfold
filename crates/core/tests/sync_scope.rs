//! 同步范围（图像/剪藏/视频）、显式开始门、未选零上传与不误删、容量统计回归。
//!
//! 全部在临时目录 + `MemoryRemote` 内存桩内完成，隔离真实账号与正式资源。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use fullfold_core::sync::*;
use fullfold_core::Fullfold;

fn init_library(root: &Path, id: &str) {
    fs::create_dir_all(root).unwrap();
    let _ = Fullfold::open(root).unwrap();
    let lib_path = root.join(".fullfold/library.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&lib_path).unwrap()).unwrap();
    value["id"] = serde_json::Value::String(id.to_string());
    value["name"] = serde_json::Value::String("示例库".to_string());
    fs::write(&lib_path, serde_json::to_vec(&value).unwrap()).unwrap();
}

fn write_item(
    root: &Path,
    id: &str,
    kind: &str,
    item_extra: serde_json::Value,
    files: &[(&str, &[u8])],
) -> std::path::PathBuf {
    let dir = root.join("2026/2026-12").join(id);
    fs::create_dir_all(&dir).unwrap();
    let mut json = serde_json::json!({
        "id": id,
        "kind": kind,
        "title": format!("{kind}-{id}"),
        "updated_at": "2026-12-20T00:00:00Z",
        "rev": 1,
    });
    if let (Some(obj), Some(extra)) = (json.as_object_mut(), item_extra.as_object()) {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
    for (rel, bytes) in files {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
    }
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    dir
}

fn write_scope_assets(root: &Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let img = write_item(
        root,
        "cap_img_000000000000000000000001",
        "image",
        serde_json::json!({"files": [{"path": "files/original.png"}]}),
        &[("files/original.png", b"image-original-bytes")],
    );
    let clip = write_item(
        root,
        "cap_clip_00000000000000000000002",
        "article",
        serde_json::json!({}),
        &[
            ("files/content.md", b"# clip body\n\nhello world\n"),
            ("files/cover.jpg", b"clip-cover-bytes"),
        ],
    );
    let video = write_item(
        root,
        "cap_vid_000000000000000000000003",
        "video",
        serde_json::json!({"videos": [{"id": "v0", "file": "files/videos/v0.mp4"}]}),
        &[
            ("files/poster.jpg", b"video-poster-bytes"),
            ("files/videos/v0.mp4", b"video-big-original-bytes"),
        ],
    );
    (img, clip, video)
}

fn engine(root: &Path, config: &Path, device: &str) -> SyncEngine {
    SyncEngine::open(root, config, device).unwrap()
}

fn tree_paths(remote: &MemoryRemote) -> BTreeSet<String> {
    let Some(head) = remote.head() else {
        return BTreeSet::new();
    };
    let commit_key = ObjectKey::Commit(head.head.commit);
    let commit = Commit::parse(&remote.stored_key(&commit_key).unwrap()).unwrap();
    let tree_key = ObjectKey::Tree(commit.tree);
    let tree = Tree::parse(&remote.stored_key(&tree_key).unwrap()).unwrap();
    tree.entries.into_iter().map(|entry| entry.path).collect()
}

#[test]
fn scope_defaults_and_legacy_state_migration() {
    let default = SyncScope::default();
    assert!(default.images);
    assert!(default.clips);
    assert!(!default.videos);

    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("config");
    let paths = SyncPaths::for_library(&config, "lib_alice");
    paths.ensure_dirs().unwrap();
    // 旧库 sync_videos=true：迁移为 videos=true、images/clips 默认开、已明确开始。
    fs::write(
        paths.state_path(),
        r#"{"v":1,"library_id":"lib_alice","sync_videos":true,"last_sync_ms":123}"#,
    )
    .unwrap();
    let state = paths.load_state().unwrap();
    assert!(state.sync_scope.images);
    assert!(state.sync_scope.clips);
    assert!(state.sync_scope.videos);
    assert_eq!(state.sync_start, SyncStartState::Started);
    assert!(!fs::read_to_string(paths.state_path()).unwrap().is_empty());

    // 旧库 sync_videos=false：videos=false、已开始（老用户不被强制停传）。
    fs::write(
        paths.state_path(),
        r#"{"v":1,"library_id":"lib_alice","sync_videos":false}"#,
    )
    .unwrap();
    let state = paths.load_state().unwrap();
    assert!(state.sync_scope.images);
    assert!(state.sync_scope.clips);
    assert!(!state.sync_scope.videos);
    assert_eq!(state.sync_start, SyncStartState::Started);

    // 新状态序列化携带范围与开始状态，可原样重载。
    let fresh = SyncScope {
        images: true,
        clips: false,
        videos: true,
    };
    let mut next = LibrarySyncState::new("lib_alice");
    next.sync_scope = fresh;
    next.sync_start = SyncStartState::Deferred;
    paths.save_state(&next).unwrap();
    let reloaded = paths.load_state().unwrap();
    assert_eq!(reloaded.sync_scope, fresh);
    assert_eq!(reloaded.sync_start, SyncStartState::Deferred);
}

#[test]
fn unselected_categories_never_uploaded_and_existing_remote_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    init_library(&root, "lib_scope_a");
    write_scope_assets(&root);
    let remote = MemoryRemote::new();
    let eng = engine(&root, &config, "A");

    // 只选剪藏：图像与视频原文件零上传，但视频元数据/封面仍同步。
    let scope = SyncScope {
        images: false,
        clips: true,
        videos: false,
    };
    eng.save_scope(scope, SyncStartState::Started).unwrap();
    let out = eng.sync_once(&remote, 1_800_000_000_000).unwrap();
    assert!(matches!(out.status, SyncOutcomeStatus::Uploaded { .. }));
    let paths = tree_paths(&remote);
    assert!(paths.iter().any(|p| p.ends_with(
        "cap_clip_00000000000000000000002/item.json"
    )));
    assert!(paths
        .iter()
        .all(|p| !p.contains("cap_img_000000000000000000000001")));
    assert!(paths
        .iter()
        .any(|p| p.ends_with("cap_vid_000000000000000000000003/item.json")));
    assert!(paths
        .iter()
        .any(|p| p.ends_with("cap_vid_000000000000000000000003/files/poster.jpg")));
    assert!(paths
        .iter()
        .all(|p| !p.ends_with("files/videos/v0.mp4")));
    // 排除资产的 SHA 未出现在任何写入对象中。
    let img_sha = sha256_hex(b"image-original-bytes");
    let video_sha = sha256_hex(b"video-big-original-bytes");
    assert!(!remote.stored_keys().iter().any(|k| k.contains(&img_sha)));
    assert!(!remote.stored_keys().iter().any(|k| k.contains(&video_sha)));

    // 远端已有全量内容（另一台设备上传）：切换为不选剪藏/图像后，远端已有内容不被删除，
    // 本地新增的未选分类也不上传，云端不产生墓碑。
    let root_b = tmp.path().join("lib_b");
    fs::create_dir_all(&root_b).unwrap();
    fs::copy(
        root.join(".fullfold/library.json"),
        {
            fs::create_dir_all(root_b.join(".fullfold")).unwrap();
            root_b.join(".fullfold/library.json")
        },
    )
    .unwrap();
    write_scope_assets(&root_b);
    let remote_full = MemoryRemote::new();
    let eng_b = engine(&root_b, &config, "B");
    eng_b
        .save_scope(
            SyncScope {
                images: true,
                clips: true,
                videos: true,
            },
            SyncStartState::Started,
        )
        .unwrap();
    eng_b.sync_once(&remote_full, 1_800_000_001_000).unwrap();
    assert!(tree_paths(&remote_full)
        .iter()
        .any(|p| p.ends_with("cap_clip_00000000000000000000002/files/content.md")));
    assert!(tree_paths(&remote_full)
        .iter()
        .any(|p| p.ends_with("files/videos/v0.mp4")));

    // 同一库改为只选图像 + 本地新增一条剪藏与一张新图，再同步。
    let _added_clip = write_item(
        &root_b,
        "cap_clip_new_000000000000000004",
        "article",
        serde_json::json!({}),
        &[("files/content.md", b"# new clip not selected\n")],
    );
    let _added_img = write_item(
        &root_b,
        "cap_img_new_00000000000000000000005",
        "image",
        serde_json::json!({}),
        &[("files/original.png", b"new-image-bytes")],
    );
    let before_puts = remote_full.put_object_log().len();
    eng_b
        .save_scope(
            SyncScope {
                images: true,
                clips: false,
                videos: false,
            },
            SyncStartState::Started,
        )
        .unwrap();
    let out = eng_b.sync_once(&remote_full, 1_800_000_002_000).unwrap();
    assert!(matches!(
        out.status,
        SyncOutcomeStatus::Uploaded { .. } | SyncOutcomeStatus::Merged { .. }
    ));
    let paths_after = tree_paths(&remote_full);
    assert!(
        paths_after
            .iter()
            .any(|p| p.ends_with("cap_clip_00000000000000000000002/files/content.md")),
        "远端已有剪藏不得被删除：{paths_after:?}"
    );
    assert!(
        paths_after
            .iter()
            .any(|p| p.ends_with("cap_vid_000000000000000000000003/files/videos/v0.mp4")),
        "远端已有视频原文件不得被删除"
    );
    assert!(
        paths_after
            .iter()
            .any(|p| p.ends_with("cap_img_new_00000000000000000000005/item.json")),
        "新选中的图像应上传"
    );
    assert!(
        paths_after
            .iter()
            .all(|p| !p.contains("cap_clip_new_000000000000000004")),
        "未选剪藏零上传：{paths_after:?}"
    );
    // 远端墓碑文档为空（未选 ≠ 删除）。
    let head = remote_full.head().unwrap();
    let commit = Commit::parse(
        &remote_full
            .stored_key(&ObjectKey::Commit(head.head.commit))
            .unwrap(),
    )
    .unwrap();
    let tree = Tree::parse(&remote_full.stored_key(&ObjectKey::Tree(commit.tree)).unwrap()).unwrap();
    let tomb_entry = tree
        .entries
        .iter()
        .find(|entry| entry.path == "meta/tombstones.json")
        .unwrap();
    let tomb_doc: serde_json::Value = serde_json::from_slice(
        &remote_full
            .stored_key(&ObjectKey::Blob(tomb_entry.sha.clone()))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(tomb_doc["items"].as_array().unwrap().len(), 0);

    // 新增未选剪藏/旧剪藏的对象在本次同步中零 PUT。
    let new_puts: Vec<String> = remote_full.put_object_log()[before_puts..]
        .iter()
        .map(|(key, _)| key.relative_path())
        .collect();
    let new_clip_sha = sha256_hex(b"# new clip not selected\n");
    assert!(!new_puts.iter().any(|k| k.contains(&new_clip_sha)));
    assert!(!new_puts.iter().any(|k| k.contains("cap_clip_00000000000000000000002")));
    // 本地原件仍保留。
    assert!(root_b
        .join("2026/2026-12/cap_clip_00000000000000000000002/files/content.md")
        .is_file());
    assert!(root_b
        .join("2026/2026-12/cap_clip_new_000000000000000004/files/content.md")
        .is_file());
}

#[test]
fn explicit_start_gate_blocks_until_started_and_deferred_persists() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    init_library(&root, "lib_scope_gate");
    write_scope_assets(&root);
    let remote = MemoryRemote::new();
    let eng = engine(&root, &config, "A");

    eng.save_scope(SyncScope::default(), SyncStartState::NotStarted)
        .unwrap();
    let out = eng.sync_once(&remote, 1_800_000_000_000).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::ScopeNotStarted);
    assert_eq!(remote.get_head_calls(), 0);
    assert_eq!(remote.put_object_calls(), 0);
    assert_eq!(remote.put_head_calls(), 0);

    // 稍后设置：记住勾选，重启（重新打开引擎）后仍零上传。
    let chosen = SyncScope {
        images: false,
        clips: true,
        videos: false,
    };
    eng.defer_sync_scope(chosen).unwrap();
    drop(eng);
    let reopened = engine(&root, &config, "A");
    let state = reopened.load_state().unwrap();
    assert_eq!(state.sync_start, SyncStartState::Deferred);
    assert_eq!(state.sync_scope, chosen);
    let out = reopened.sync_once(&remote, 1_800_000_000_100).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::ScopeNotStarted);
    assert_eq!(remote.get_head_calls(), 0);
    assert_eq!(remote.put_object_calls(), 0);

    // 明确开始后按所选范围上传。
    reopened.start_sync_scope(chosen).unwrap();
    let out = reopened.sync_once(&remote, 1_800_000_000_200).unwrap();
    assert!(matches!(out.status, SyncOutcomeStatus::Uploaded { .. }));
    let paths = tree_paths(&remote);
    assert!(paths.iter().any(|p| p.contains("cap_clip_00000000000000000000002")));
    assert!(paths.iter().all(|p| !p.contains("cap_img_000000000000000000000001")));
}

#[test]
fn capacity_stats_estimate_and_unknown_state() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    init_library(&root, "lib_scope_cap");
    let (_img, clip, video) = write_scope_assets(&root);
    let remote = MemoryRemote::new();
    let eng = engine(&root, &config, "A");

    let scope = SyncScope::default();
    let cap = eng.capacity(None, scope).unwrap();
    assert_eq!(cap.usage.images.count, 1);
    assert_eq!(cap.usage.clips.count, 1);
    assert_eq!(cap.usage.videos.count, 1);
    assert!(cap.usage.images.bytes > 0);
    assert!(cap.usage.clips.bytes > 0);
    assert!(cap.usage.videos.bytes > 0);
    assert_eq!(
        cap.selected_bytes,
        cap.usage.images.bytes + cap.usage.clips.bytes
    );
    assert!(cap.estimated_upload_bytes > 0);
    assert_eq!(cap.cloud_used_bytes, None);

    // 空远端：已用 0（已知），预计上传为所选范围本地快照大小。
    let cap = eng.capacity(Some(&remote), scope).unwrap();
    assert_eq!(cap.cloud_used_bytes, Some(0));
    assert_eq!(cap.estimated_upload_bytes, cap.estimated_upload_bytes.max(1));

    // 同步后云端已用已知、预计上传归零（未选视频原文件不计入）。
    eng.save_scope(scope, SyncStartState::Started).unwrap();
    eng.sync_once(&remote, 1_800_000_000_000).unwrap();
    let cap = eng.capacity(Some(&remote), scope).unwrap();
    assert!(cap.cloud_used_bytes.unwrap() > 0);
    assert_eq!(cap.estimated_upload_bytes, 0);
    let clip_item_bytes = fs::read(clip.join("item.json")).unwrap().len() as u64
        + fs::read(clip.join("files/content.md")).unwrap().len() as u64
        + fs::read(clip.join("files/cover.jpg")).unwrap().len() as u64;
    assert_eq!(cap.usage.clips.bytes, clip_item_bytes);
    assert!(cap.usage.videos.bytes >= fs::read(video.join("files/videos/v0.mp4")).unwrap().len() as u64);

    // 远端故障：云端已用为 None（未知），本地统计与预计上传仍可用且不报错。
    let failing = MemoryRemote::new();
    failing.fail_next(RemoteError::new(RemoteErrorKind::Network));
    let cap = eng.capacity(Some(&failing), scope).unwrap();
    assert_eq!(cap.cloud_used_bytes, None);
    assert_eq!(cap.usage.clips.count, 1);

    // 视频开启后预计上传包含视频原文件（远端尚无）。
    let cap_videos = eng
        .capacity(
            Some(&failing_after_clear(failing)),
            SyncScope {
                images: true,
                clips: true,
                videos: true,
            },
        )
        .unwrap();
    assert!(cap_videos.estimated_upload_bytes >= cap_videos.selected_bytes);
}

fn failing_after_clear(remote: MemoryRemote) -> MemoryRemote {
    remote.clear_faults();
    remote
}
