//! M1c 同步引擎集成回归：初始推送、单边/双边合并、删除防复活、视频保护、
//! 分块续传、隐私红线、配额/鉴权错误自愈、头部并发冲突、首次备份与退避。
//!
//! 全部图库与配置目录都在 `tempfile` 临时目录中，远端用 `MemoryRemote`。

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fullfold_core::sync::*;
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, ImportSource,
    Patch,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

// ---------------------------------------------------------------- 通用辅助

fn png_bytes(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(4 * 4 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn import_png(backend: &Fullfold, name: &str, color: [u8; 4]) -> String {
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(color),
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .expect("导入图片");
    assert!(report.failed.is_empty(), "导入失败：{:?}", report.failed);
    report.imported_ids[0].clone()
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
    assert!(report.failed.is_empty(), "捕获失败：{:?}", report.failed);
    assert_eq!(report.accepted, 1);
    report.items[0].clone()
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
        if let Ok(value) = read_json(&dir.join("item.json")) {
            if value.get("id").and_then(|v| v.as_str()) == Some(id) {
                return dir;
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn has_item_dir(root: &Path, id: &str) -> bool {
    let mut dirs = Vec::new();
    find_item_dirs(root, &mut dirs);
    dirs.iter().any(|dir| {
        read_json(&dir.join("item.json"))
            .ok()
            .and_then(|value| value.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .as_deref()
            == Some(id)
    })
}

fn read_json(path: &Path) -> serde_json::Result<serde_json::Value> {
    serde_json::from_slice(&fs::read(path).expect("读取 JSON 文件"))
}

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

/// 以源库的 `.fullfold/library.json` 建一个同 `library.id` 的空库外壳。
fn clone_library_shell(from: &Path, to: &Path) {
    fs::create_dir_all(to.join(".fullfold")).unwrap();
    fs::copy(
        from.join(".fullfold").join("library.json"),
        to.join(".fullfold").join("library.json"),
    )
    .unwrap();
}

fn engine(root: &Path, config: &Path, name: &str) -> SyncEngine {
    let engine = SyncEngine::open(root, config, name).unwrap();
    if !engine.paths().state_path().is_file() {
        engine.start_sync_scope(SyncScope::default()).unwrap();
    }
    engine
}

fn add_video_refs(root: &Path, id: &str, video_rel: &str) -> Vec<u8> {
    let dir = item_dir(root, id);
    let poster_rel = "files/videos/v1.jpg";
    let poster = dir.join(poster_rel);
    fs::create_dir_all(poster.parent().unwrap()).unwrap();
    fs::write(&poster, b"poster-bytes").unwrap();
    let video_path = dir.join(video_rel);
    fs::create_dir_all(video_path.parent().unwrap()).unwrap();
    let video_bytes = b"fake-video-bytes".to_vec();
    fs::write(&video_path, &video_bytes).unwrap();
    let video_sha = sha256_hex(&video_bytes);
    let path = dir.join("item.json");
    let mut value = read_json(&path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert("video_file".into(), serde_json::json!(video_rel));
    object.insert(
        "videos".into(),
        serde_json::json!([{
            "id": "v1",
            "page_url": "https://example.com/v",
            "platform": "generic",
            "poster": poster_rel,
            "file": video_rel,
            "duration_ms": 0,
            "width": 0,
            "height": 0,
            "bytes": 16,
            "content_sha256": video_sha,
            "content_bytes": 16,
            "is_gif": false
        }]),
    );
    write_json(&path, &value);
    video_bytes
}

fn tree_of_head(remote: &MemoryRemote) -> Tree {
    let head = remote.head().expect("远端应有 head");
    let commit_bytes = remote
        .stored_key(&ObjectKey::Commit(head.head.commit.clone()))
        .expect("应有提交对象");
    let commit = Commit::parse(&commit_bytes).unwrap();
    let tree_bytes = remote
        .stored_key(&ObjectKey::Tree(commit.tree.clone()))
        .expect("应有树对象");
    Tree::parse(&tree_bytes).unwrap()
}

fn tree_paths(tree: &Tree) -> BTreeSet<String> {
    tree.entries.iter().map(|entry| entry.path.clone()).collect()
}

fn walk_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            walk_files(root, &path, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_path_buf());
        }
    }
}

// ---------------------------------------------------------------- 1. 初始推送与新设备接入

#[test]
fn sync_initial_push_and_new_device_pull_then_up_to_date() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;

    let (id1, id2, original_sha) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id1 = import_png(&backend, "one.png", [10, 20, 30, 255]);
        let id2 = import_png(&backend, "two.png", [40, 50, 60, 255]);
        backend
            .patch(
                &id1,
                &Patch {
                    title: Some("第一篇".into()),
                    note: Some("A 的备注".into()),
                    tags: Some(vec!["旅行".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
        let dir1 = item_dir(&root_a, &id1);
        let original = fs::read(dir1.join("files/original.png")).unwrap();
        (id1, id2, sha256_hex(&original))
    };

    let remote = MemoryRemote::new();
    let engine_a = engine(&root_a, &config_a, "Alice 的电脑");
    let out_a = engine_a.sync_once(&remote, now).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert_eq!(out_a.seq, Some(1));
    assert!(out_a.head_commit.is_some());
    assert!(out_a.report.is_none());
    assert!(out_a.uploaded_objects > 0);
    assert!(out_a.uploaded_bytes > 0);
    assert!(out_a.summary.contains("已上传"), "summary={}", out_a.summary);
    let head_seq1 = remote.head().expect("远端 head");
    assert_eq!(head_seq1.head.seq, 1);
    assert_eq!(out_a.head_commit.as_deref(), Some(head_seq1.head.commit.as_str()));

    let state_a = engine_a.load_state().unwrap();
    assert_eq!(state_a.last_head.as_ref().unwrap().seq, 1);
    assert!(state_a.baseline_commit.is_some());
    assert!(state_a.baseline_tree.is_some());
    assert_eq!(state_a.last_error, None);
    assert!(state_a.backup_done);
    assert!(engine_a.paths().cache_dir().join("baseline.json").is_file());

    // B：同 library.id 的空库，首次接入直接拉取。
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "Bob 的电脑");
    let out_b = engine_b.sync_once(&remote, now + 1000).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Downloaded { seq: 1 });
    assert_eq!(out_b.head_commit, out_a.head_commit);
    assert!(out_b.downloaded_objects > 0);
    assert!(out_b.downloaded_bytes > 0);
    assert!(out_b.summary.contains("同步"), "summary={}", out_b.summary);
    assert_eq!(remote.put_head_calls(), 1, "B 不应产生新提交");

    let backend_b = Fullfold::open(&root_b).unwrap();
    let item1 = backend_b.item(&id1).unwrap();
    assert_eq!(item1.title, "第一篇");
    assert_eq!(item1.note, "A 的备注");
    assert_eq!(item1.tags, vec!["旅行".to_string()]);
    let item2 = backend_b.item(&id2).unwrap();
    assert_eq!(item2.title, "two");
    drop(backend_b);
    let dir_b = item_dir(&root_b, &id1);
    let pulled = fs::read(dir_b.join("files/original.png")).unwrap();
    assert_eq!(sha256_hex(&pulled), original_sha, "文件字节必须一致");

    // 再次同步：两边都 UpToDate，且不产生新提交。
    let before_head_calls = remote.put_head_calls();
    let out_a2 = engine_a.sync_once(&remote, now + 2000).unwrap();
    assert_eq!(out_a2.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(out_a2.report, None);
    assert_eq!(out_a2.uploaded_objects, 0);
    assert_eq!(out_a2.downloaded_objects, 0);
    let out_b2 = engine_b.sync_once(&remote, now + 3000).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(out_b2.uploaded_objects, 0);
    assert_eq!(out_b2.downloaded_objects, 0);
    assert_eq!(remote.put_head_calls(), before_head_calls);
    assert_eq!(remote.head().unwrap().head.seq, 1);
}

// ---------------------------------------------------------------- 2. 单边编辑

#[test]
fn sync_single_side_edit_propagates_and_other_device_then_up_to_date() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [1, 2, 3, 255])
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    title: Some("改后的标题".into()),
                    note: Some("改后的备注".into()),
                    tags: Some(vec!["新标签".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let out_a = engine_a.sync_once(&remote, now + 200).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 2 });

    let out_b = engine_b.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Downloaded { seq: 2 });
    let item = Fullfold::open(&root_b).unwrap().item(&id).unwrap();
    assert_eq!(item.title, "改后的标题");
    assert_eq!(item.note, "改后的备注");
    assert_eq!(item.tags, vec!["新标签".to_string()]);

    let head_calls = remote.put_head_calls();
    let again = engine_b.sync_once(&remote, now + 400).unwrap();
    assert_eq!(again.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(remote.put_head_calls(), head_calls);
}

// ---------------------------------------------------------------- 3. 双方改不同字段

#[test]
fn sync_both_sides_edit_merge_cleanly_and_preserve_device_local_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id = import_png(&backend, "one.png", [9, 8, 7, 255]);
        backend
            .patch(
                &id,
                &Patch {
                    note: Some("原始备注".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        id
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    // A 改 note；B 改 favorite / tags / folders，并注入设备本地字段。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    note: Some("A 改的备注".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let folder_id = {
        let backend = Fullfold::open(&root_b).unwrap();
        let folder = backend.create_folder("B 的文件夹", None).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    favorite: Some(true),
                    tags: Some(vec!["B标签".into()]),
                    folders: Some(vec![folder.id.clone()]),
                    source_path: Some("/Users/alice/private/secret.png".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        folder.id
    };
    // 直接在 B 的 item.json 注入 quiet_doc 设备本地字段。
    let item_path_b = item_dir(&root_b, &id).join("item.json");
    let mut raw_b = read_json(&item_path_b).unwrap();
    raw_b.as_object_mut().unwrap().insert(
        "quiet_doc".into(),
        serde_json::json!({"library": "local-only-lib", "path": "notes/secret.md"}),
    );
    write_json(&item_path_b, &raw_b);

    engine_a.sync_once(&remote, now + 200).unwrap();
    let out_b = engine_b.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Merged { seq: 3 });
    assert!(out_b.conflicts.is_empty());
    assert_eq!(out_b.report.as_ref().unwrap().conflicts.len(), 0);

    let item_b = Fullfold::open(&root_b).unwrap().item(&id).unwrap();
    assert_eq!(item_b.note, "A 改的备注");
    assert!(item_b.favorite);
    assert_eq!(item_b.tags, vec!["b标签".to_string()]);
    assert_eq!(item_b.folders, vec![folder_id.clone()]);
    drop(item_b);
    // B 的设备本地字段不被覆盖。
    let raw_b_after = read_json(&item_dir(&root_b, &id).join("item.json")).unwrap();
    assert_eq!(
        raw_b_after["source_path"],
        serde_json::json!("/Users/alice/private/secret.png")
    );
    assert_eq!(
        raw_b_after["quiet_doc"]["path"],
        serde_json::json!("notes/secret.md")
    );

    // A 拉取合并结果。
    let out_a = engine_a.sync_once(&remote, now + 400).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Downloaded { seq: 3 });
    let item_a = Fullfold::open(&root_a).unwrap().item(&id).unwrap();
    assert_eq!(item_a.note, "A 改的备注");
    assert!(item_a.favorite);
    assert_eq!(item_a.tags, vec!["b标签".to_string()]);
    assert_eq!(item_a.folders, vec![folder_id]);

    // 设备本地字段绝不出现在任何上传对象字节中。
    for (key, bytes) in remote.stored_objects() {
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("source_path"), "{key} 泄露 source_path");
        assert!(!text.contains("/Users/alice/private/secret.png"), "{key} 泄露本地路径");
        assert!(!text.contains("quiet_doc"), "{key} 泄露 quiet_doc");
        assert!(!text.contains("local-only-lib"), "{key} 泄露本地 quiet 库");
        assert!(!text.contains("notes/secret.md"), "{key} 泄露本地 quiet 路径");
    }
}

// ---------------------------------------------------------------- 4. 删除防复活

#[test]
fn sync_delete_stays_deleted_unless_other_device_modified() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let root_c = tmp.path().join("c");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let config_c = tmp.path().join("config_c");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id1, id2) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id1 = import_png(&backend, "one.png", [11, 22, 33, 255]);
        let id2 = import_png(&backend, "two.png", [44, 55, 66, 255]);
        (id1, id2)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    clone_library_shell(&root_a, &root_c);
    let engine_b = engine(&root_b, &config_b, "B");
    let engine_c = engine(&root_c, &config_c, "C");
    engine_b.sync_once(&remote, now + 100).unwrap();
    engine_c.sync_once(&remote, now + 200).unwrap();

    // A 把条目 1 移入回收站并同步。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend.trash(&[id1.clone()]).unwrap();
    }
    let out_a = engine_a.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 2 });

    // B 未改条目 1：同步后删除，不复活（墓碑 seen_by 会登记本机设备并产生提交）。
    let out_b = engine_b.sync_once(&remote, now + 400).unwrap();
    assert!(matches!(
        out_b.status,
        SyncOutcomeStatus::Downloaded { .. } | SyncOutcomeStatus::Merged { .. }
    ));
    assert!(!has_item_dir(&root_b, &id1), "B 应删除条目 1 目录");
    let backend_b = Fullfold::open(&root_b).unwrap();
    assert!(backend_b.item(&id1).is_err());
    assert!(backend_b.item(&id2).is_ok());
    let head_after_b = remote.head().unwrap().head;

    // C 在同步前修改了条目 1：改方胜，条目保留。
    {
        let backend = Fullfold::open(&root_c).unwrap();
        backend
            .patch(
                &id1,
                &Patch {
                    note: Some("C 离线修改".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let out_c = engine_c.sync_once(&remote, now + 500).unwrap();
    let seq_c = remote.head().unwrap().head.seq;
    assert_eq!(out_c.status, SyncOutcomeStatus::Merged { seq: seq_c });
    assert_eq!(seq_c, head_after_b.seq + 1);
    let item_c = Fullfold::open(&root_c).unwrap().item(&id1).unwrap();
    assert_eq!(item_c.note, "C 离线修改");
    assert!(item_dir(&root_c, &id1).exists());

    // A 再同步收到改方胜恢复的条目（含原图文件）。
    let out_a2 = engine_a.sync_once(&remote, now + 600).unwrap();
    assert_eq!(out_a2.status, SyncOutcomeStatus::Downloaded { seq: seq_c });
    let backend_a = Fullfold::open(&root_a).unwrap();
    let restored = backend_a.item(&id1).unwrap();
    assert_eq!(restored.note, "C 离线修改");
    assert!(item_dir(&root_a, &id1).join("files/original.png").is_file());
}

// ---------------------------------------------------------------- 5. 视频开关与释放

#[test]
fn sync_video_toggle_release_and_off_device_never_download_video() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let root_c = tmp.path().join("c");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let config_c = tmp.path().join("config_c");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [1, 1, 1, 255])
    };
    let video_bytes = add_video_refs(&root_a, &id, "files/videos/v1.mp4");
    let video_sha = sha256_hex(&video_bytes);
    let video_rel = format!("{}/files/videos/v1.mp4", {
        let rel = item_dir(&root_a, &id).strip_prefix(&root_a).unwrap().to_string_lossy().replace('\\', "/");
        rel
    });
    let poster_rel = format!("{}/files/videos/v1.jpg", {
        let rel = item_dir(&root_a, &id).strip_prefix(&root_a).unwrap().to_string_lossy().replace('\\', "/");
        rel
    });

    // A 默认关：远端无视频 blob，树无视频，元数据与封面照常上传。
    let engine_a = engine(&root_a, &config_a, "A");
    let out_a = engine_a.sync_once(&remote, now).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(remote.stored_key(&ObjectKey::Blob(video_sha.clone())).is_none());
    let paths = tree_paths(&tree_of_head(&remote));
    assert!(!paths.contains(&video_rel));
    assert!(paths.contains(&poster_rel));

    // B 默认关：拿到条目与封面，不下载视频。
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    let out_b = engine_b.sync_once(&remote, now + 100).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Downloaded { seq: 1 });
    assert!(Fullfold::open(&root_b).unwrap().item(&id).is_ok());
    let dir_b = item_dir(&root_b, &id);
    assert!(dir_b.join("files/videos/v1.jpg").is_file());
    assert!(!dir_b.join("files/videos/v1.mp4").is_file());

    // A 打开视频范围并同步：上传视频。
    engine_a.set_options(true, false, true).unwrap();
    let out_a2 = engine_a.sync_once(&remote, now + 200).unwrap();
    assert_eq!(out_a2.status, SyncOutcomeStatus::Uploaded { seq: 2 });
    assert!(remote.stored_key(&ObjectKey::Blob(video_sha.clone())).is_some());
    assert!(tree_paths(&tree_of_head(&remote)).contains(&video_rel));

    // B 打开开关并同步：下载视频，sha 一致。
    engine_b.set_options(true, false, true).unwrap();
    let out_b2 = engine_b.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::Downloaded { seq: 2 });
    let b_video = item_dir(&root_b, &id).join("files/videos/v1.mp4");
    assert!(b_video.is_file());
    assert_eq!(sha256_hex(&fs::read(&b_video).unwrap()), video_sha);
    let log_b = engine_b.load_state().unwrap().log.len();
    let out_b2b = engine_b.sync_once(&remote, now + 320).unwrap();
    assert_eq!(out_b2b.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(out_b2b.report, None);
    assert_eq!(engine_b.load_state().unwrap().log.len(), log_b);

    // A 释放本地视频文件（保留元数据与 content_sha256）后同步：远端与树仍保留视频。
    fs::remove_file(item_dir(&root_a, &id).join("files/videos/v1.mp4")).unwrap();
    let out_a3 = engine_a.sync_once(&remote, now + 400).unwrap();
    assert_eq!(out_a3.status, SyncOutcomeStatus::Downloaded { seq: 2 });
    assert!(remote.stored_key(&ObjectKey::Blob(video_sha.clone())).is_some());
    assert!(tree_paths(&tree_of_head(&remote)).contains(&video_rel));
    let state_a = engine_a.load_state().unwrap();
    assert!(
        state_a
            .baseline_tree
            .as_deref()
            .is_some_and(|_| tree_paths(&tree_of_head(&remote)).contains(&video_rel))
    );

    // B 已有视频不受影响，再同步 UpToDate。
    let out_b3 = engine_b.sync_once(&remote, now + 500).unwrap();
    assert_eq!(out_b3.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(sha256_hex(&fs::read(&b_video).unwrap()), video_sha);

    // 新设备 C 默认关：不下载视频。
    clone_library_shell(&root_a, &root_c);
    let engine_c = engine(&root_c, &config_c, "C");
    let out_c = engine_c.sync_once(&remote, now + 600).unwrap();
    assert_eq!(out_c.status, SyncOutcomeStatus::Downloaded { seq: 2 });
    assert!(Fullfold::open(&root_c).unwrap().item(&id).is_ok());
    let dir_c = item_dir(&root_c, &id);
    assert!(dir_c.join("files/videos/v1.jpg").is_file());
    assert!(!dir_c.join("files/videos/v1.mp4").is_file());
    assert_eq!(remote.head().unwrap().head.seq, 2);
    let report_c = out_c.report.as_ref().unwrap();
    assert!(
        !report_c.added_assets.contains(&video_rel),
        "未下载的云端视频不应计入 added_assets：{:?}",
        report_c.added_assets
    );

    // 关闭视频的新设备再次同步：视频剥离后已是最新，不重复 merge/apply/日志。
    let state_c = engine_c.load_state().unwrap();
    let log_before = state_c.log.len();
    let put_before = remote.put_head_calls();
    let head_before = remote.head().unwrap().head.commit.clone();
    let out_c2 = engine_c.sync_once(&remote, now + 700).unwrap();
    assert_eq!(out_c2.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(out_c2.report, None);
    assert_eq!(out_c2.head_commit.as_deref(), Some(head_before.as_str()));
    assert_eq!(out_c2.seq, Some(2));
    assert_eq!(out_c2.uploaded_objects, 0);
    assert_eq!(out_c2.downloaded_objects, 0);
    assert_eq!(out_c2.summary, "已是最新");
    assert_eq!(remote.head().unwrap().head.seq, 2);
    assert_eq!(remote.put_head_calls(), put_before);
    let state_c2 = engine_c.load_state().unwrap();
    assert_eq!(state_c2.log.len(), log_before);
    assert!(!dir_c.join("files/videos/v1.mp4").is_file(), "关闭开关不得生成视频文件");
    let head_tree = tree_of_head(&remote);
    let head_tree_sha = head_tree.sha();
    assert_eq!(state_c2.baseline_tree.as_deref(), Some(head_tree_sha.as_str()));
    let cache = read_json(&engine_c.paths().cache_dir().join("baseline.json")).unwrap();
    assert!(
        cache["assets"].as_object().unwrap().contains_key(&video_rel),
        "命中快速路径也要用完整远端快照写 baseline 缓存"
    );
}

// ---------------------------------------------------------------- 6. 分块续传

fn big_chunk_bytes(offset: u64, len: usize) -> Vec<u8> {
    (0..len)
        .map(|index| ((offset + index as u64) % 251) as u8)
        .collect()
}

#[test]
fn sync_chunked_upload_resumes_only_missing_chunks_and_peer_downloads() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [3, 3, 3, 255])
    };
    let big_size = CHUNK_THRESHOLD_BYTES + 1024 * 1024;
    let big_path = item_dir(&root_a, &id).join("files/big.bin");
    {
        let plan = chunk_plan(big_size).unwrap();
        let mut file = fs::File::create(&big_path).unwrap();
        let mut offset = 0u64;
        for size in &plan.chunk_sizes {
            let bytes = big_chunk_bytes(offset, *size as usize);
            file.write_all(&bytes).unwrap();
            offset += *size;
        }
        file.sync_all().unwrap();
    }
    let scanned = scan_file(&big_path).unwrap();
    assert!(scanned.plan.chunked);
    assert_eq!(scanned.chunks.len(), 5);
    assert_eq!(scanned.size, big_size);

    // 预先放入第 0、2 块，模拟中断续传。
    let mut offset = 0u64;
    for (index, spec) in scanned.chunks.iter().enumerate() {
        if index == 0 || index == 2 {
            let bytes = big_chunk_bytes(offset, spec.size as usize);
            assert_eq!(sha256_hex(&bytes), spec.sha);
            remote
                .put_object(&ObjectKey::Chunk(spec.sha.clone()), &bytes)
                .unwrap();
        }
        offset += spec.size;
    }
    let preexisting: BTreeSet<String> = [0usize, 2]
        .iter()
        .map(|index| format!("c/{}", scanned.chunks[*index].sha))
        .collect();
    let log_before = remote.put_object_log().len();

    let engine_a = engine(&root_a, &config_a, "A");
    let out_a = engine_a.sync_once(&remote, now).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 1 });

    let put_keys: BTreeSet<String> = remote
        .put_object_log()
        .into_iter()
        .skip(log_before)
        .map(|(key, _)| key.relative_path())
        .collect();
    for (index, spec) in scanned.chunks.iter().enumerate() {
        let key = format!("c/{}", spec.sha);
        if preexisting.contains(&key) {
            assert!(!put_keys.contains(&key), "已存在的分块 {index} 不应重传");
        } else {
            assert!(put_keys.contains(&key), "缺失的分块 {index} 应补传");
        }
    }
    let index_key = ObjectKey::FileIndex(scanned.sha256.clone());
    assert!(put_keys.contains(&index_key.relative_path()));
    let stored_index = remote
        .stored_key(&index_key)
        .expect("应上传 FileIndex");
    let index = FileIndex::parse(&stored_index).unwrap();
    assert_eq!(index.sha256, scanned.sha256);
    assert_eq!(index.size, big_size);
    assert_eq!(index.chunks, scanned.chunks);

    // 另一设备下载并校验整文件 sha。
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    let out_b = engine_b.sync_once(&remote, now + 1000).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Downloaded { seq: 1 });
    let b_big = item_dir(&root_b, &id).join("files/big.bin");
    assert!(b_big.is_file());
    let b_scanned = scan_file(&b_big).unwrap();
    assert_eq!(b_scanned.size, big_size);
    assert_eq!(b_scanned.sha256, scanned.sha256);
    assert!(out_b.downloaded_bytes >= big_size);
}

// ---------------------------------------------------------------- 7. 隐私红线

#[test]
fn sync_remote_objects_never_leak_private_or_local_state() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let config_a = tmp.path().join("config_a");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();
    let root_abs = root_a.to_string_lossy().replace('\\', "/");

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id = import_png(&backend, "one.png", [7, 7, 7, 255]);
        backend
            .patch(
                &id,
                &Patch {
                    source_path: Some("/Users/alice/private/secret-origin.png".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        id
    };
    add_video_refs(&root_a, &id, "files/videos/secret-local-video.mp4");
    let item_path = item_dir(&root_a, &id).join("item.json");
    let mut raw = read_json(&item_path).unwrap();
    raw.as_object_mut().unwrap().insert(
        "quiet_doc".into(),
        serde_json::json!({"library": "quiet-private", "path": "private/secret.md"}),
    );
    write_json(&item_path, &raw);
    // 本机运行态/密钥/缓存/锁文件一律不得进入远端。
    fs::write(root_a.join(".fullfold/bridge.json"), b"{\"token\":\"secret-token\"}").unwrap();
    fs::create_dir_all(root_a.join("cache/thumbs")).unwrap();
    fs::write(root_a.join("cache/thumbs/thumb.jpg"), b"cache-only").unwrap();
    fs::write(item_dir(&root_a, &id).join("files/.download.lock"), b"lock").unwrap();
    fs::write(item_dir(&root_a, &id).join("files/temp.part"), b"partial").unwrap();
    fs::create_dir_all(root_a.join(".fullfold/staging/old")).unwrap();
    fs::write(root_a.join(".fullfold/staging/old/junk.bin"), b"junk").unwrap();

    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();

    let objects = remote.stored_objects();
    assert!(!objects.is_empty());
    let forbidden = [
        ".fullfold",
        ".tuxia",
        "bridge.json",
        "index.db",
        "cache/",
        "staging/",
        ".download.lock",
        "temp.part",
        "source_path",
        "quiet_doc",
        "secret-origin.png",
        "secret-local-video.mp4",
        "quiet-private",
        "private/secret.md",
        "secret-token",
        "cache-only",
    ];
    for (key, bytes) in &objects {
        let text = String::from_utf8_lossy(bytes);
        for needle in forbidden {
            assert!(!text.contains(needle), "{key} 泄露 {needle}");
        }
        assert!(!text.contains(&root_abs), "{key} 泄露图库绝对路径");
        assert!(
            !key.contains(".fullfold")
                && !key.contains("bridge")
                && !key.contains("index.db")
                && !key.contains("cache")
                && !key.contains("staging")
                && !key.contains(".download.lock"),
            "远端键泄露本地运行态：{key}"
        );
    }

    // 同步状态、基线缓存、冲突、备份只在 config_dir；库根无同步状态文件。
    let mut root_files = Vec::new();
    walk_files(&root_a, &root_a, &mut root_files);
    for rel in &root_files {
        let text = rel.to_string_lossy().replace('\\', "/");
        assert!(!text.ends_with("state.json"), "库根出现 state.json: {text}");
        assert!(!text.ends_with("device.json"), "库根出现 device.json: {text}");
        assert!(!text.ends_with("baseline.json"), "库根出现 baseline.json: {text}");
        assert!(!text.contains("/conflicts/"), "库根出现冲突目录: {text}");
        assert!(!text.contains("staging/sync-"), "同步临时目录未清理: {text}");
    }
    assert!(!root_a.join("sync").exists());
    assert!(config_a.join("sync/libraries").is_dir());
}

// ---------------------------------------------------------------- 8. 配额满

#[test]
fn sync_quota_exceeded_reports_human_message_and_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let config_a = tmp.path().join("config_a");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [5, 5, 5, 255])
    };
    remote.set_quota_bytes(Some(8));
    let engine_a = engine(&root_a, &config_a, "A");
    let error = engine_a.sync_once(&remote, now).unwrap_err();
    assert!(
        error.human_message().contains("空间已满"),
        "人话应含空间已满：{}",
        error.human_message()
    );
    let state = engine_a.load_state().unwrap();
    assert!(
        state.last_error.as_deref().unwrap_or("").contains("空间已满"),
        "last_error={:?}",
        state.last_error
    );
    assert!(state.backup_done);

    // 本地图库仍可正常编辑。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    note: Some("配额恢复后同步".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    remote.set_quota_bytes(None);
    let out = engine_a.sync_once(&remote, now + 100).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let state = engine_a.load_state().unwrap();
    assert_eq!(state.last_error, None);
    assert_eq!(state.last_sync_summary.as_deref(), Some(out.summary.as_str()));
    let _ = id;
}

// ---------------------------------------------------------------- 9. 凭据失效自愈

#[test]
fn sync_auth_failure_records_error_and_next_remote_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let config_a = tmp.path().join("config_a");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();
    {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [6, 6, 6, 255]);
    }
    remote.fail_next(RemoteError::new(RemoteErrorKind::Auth));
    let engine_a = engine(&root_a, &config_a, "A");
    let error = engine_a.sync_once(&remote, now).unwrap_err();
    assert!(matches!(
        error,
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::Auth
        })
    ));
    assert!(error.human_message().contains("密钥"));
    let state = engine_a.load_state().unwrap();
    assert!(state
        .last_error
        .as_deref()
        .is_some_and(|message| message.contains("密钥")));
    assert!(state.baseline_commit.is_none());

    let fresh = MemoryRemote::new();
    let out = engine_a.sync_once(&fresh, now + 100).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let state = engine_a.load_state().unwrap();
    assert_eq!(state.last_error, None);
    assert!(state.baseline_commit.is_some());
}

// ---------------------------------------------------------------- 10. 头部并发冲突

#[test]
fn sync_head_conflict_retries_remerge_and_keeps_both_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id1, id2) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id1 = import_png(&backend, "one.png", [1, 0, 0, 255]);
        let id2 = import_png(&backend, "two.png", [0, 1, 0, 255]);
        (id1, id2)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();
    let head_seq1 = remote.head().unwrap();

    // A 改条目 2 并上传 seq 2；B 离线改条目 1（基线仍是 seq 1）。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend
            .patch(
                &id2,
                &Patch {
                    note: Some("A 改条目2".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    engine_a.sync_once(&remote, now + 200).unwrap();
    let head_seq2 = remote.head().unwrap();
    assert_eq!(head_seq2.head.seq, 2);

    {
        let backend = Fullfold::open(&root_b).unwrap();
        backend
            .patch(
                &id1,
                &Patch {
                    note: Some("B 改条目1".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    // 让 B 先看到旧头部，并在其 put_head 比较前由 A 抢先写入 seq 2。
    remote.replace_head_as_other_device(head_seq1.head.clone());
    remote.inject_concurrent_head_before_next_put(head_seq2.head.clone());
    let out_b = engine_b.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Merged { seq: 3 });
    assert!(remote.put_head_calls() >= 3);

    let final_commit = remote.head().unwrap().head.commit;
    let commit_bytes = remote
        .stored_key(&ObjectKey::Commit(final_commit.clone()))
        .unwrap();
    let final_commit_obj = Commit::parse(&commit_bytes).unwrap();
    assert_eq!(final_commit_obj.seq, 3);
    assert_eq!(final_commit_obj.parents, vec![head_seq2.head.commit.clone()]);
    assert!(remote
        .stored_key(&ObjectKey::Commit(head_seq2.head.commit.clone()))
        .is_some());

    let item1_b = Fullfold::open(&root_b).unwrap().item(&id1).unwrap();
    let item2_b = Fullfold::open(&root_b).unwrap().item(&id2).unwrap();
    assert_eq!(item1_b.note, "B 改条目1");
    assert_eq!(item2_b.note, "A 改条目2");

    // A 拉取最终提交，两设备一致。
    let out_a = engine_a.sync_once(&remote, now + 400).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Downloaded { seq: 3 });
    let backend_a = Fullfold::open(&root_a).unwrap();
    let item1_a = backend_a.item(&id1).unwrap();
    let item2_a = backend_a.item(&id2).unwrap();
    assert_eq!(item1_a.note, "B 改条目1");
    assert_eq!(item2_a.note, "A 改条目2");
}

// ---------------------------------------------------------------- 11. 首次备份与日志

#[test]
fn sync_first_backup_is_lightweight_and_log_history_recorded() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let config_a = tmp.path().join("config_a");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();
    {
        let backend = Fullfold::open(&root_a).unwrap();
        let id = import_png(&backend, "one.png", [2, 4, 6, 255]);
        capture_article(&backend, "文章", "第一段\n\n第二段\n");
        let _ = id;
    }
    let engine_a = engine(&root_a, &config_a, "A");
    // 首次远端调用失败也要保留已完成备份标记。
    remote.fail_next(RemoteError::new(RemoteErrorKind::Auth));
    assert!(engine_a.sync_once(&remote, now).is_err());

    let state = engine_a.load_state().unwrap();
    assert!(state.backup_done);
    let backups_dir = engine_a.paths().backups_dir();
    let backup_dirs: Vec<PathBuf> = fs::read_dir(&backups_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("first-"))
        })
        .collect();
    assert_eq!(backup_dirs.len(), 1);
    let backup = &backup_dirs[0];
    assert!(backup.join("manifest.json").is_file());
    let manifest = read_json(&backup.join("manifest.json")).unwrap();
    assert_eq!(manifest["v"], serde_json::json!(1));
    assert_eq!(manifest["items"], serde_json::json!(2));
    let files = manifest["files"].as_object().unwrap();
    assert!(files.keys().any(|key| key.ends_with("/item.json")));
    assert!(files.contains_key(".fullfold/library.json"));
    assert!(files.len() == 3, "备份只含 item.json + library.json：{files:?}");
    let mut backup_files = Vec::new();
    walk_files(backup, backup, &mut backup_files);
    for rel in &backup_files {
        let text = rel.to_string_lossy();
        assert!(
            text == "manifest.json"
                || text.ends_with("item.json")
                || text.replace('\\', "/") == ".fullfold/library.json",
            "备份不应包含大文件：{text}"
        );
    }

    let out = engine_a.sync_once(&remote, now + 100).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let state = engine_a.load_state().unwrap();
    assert_eq!(state.log.len(), 1);
    assert!(state.log[0].summary.contains("已上传"), "{:?}", state.log);
    assert_eq!(state.log[0].uploaded_items, 2);
    assert!(state.log[0].uploaded_files >= 2);
    assert_eq!(state.history.len(), 1);
    let entry = &state.history[0];
    assert_eq!(entry.commit, out.head_commit.clone().unwrap());
    assert_eq!(entry.time_ms, now + 100);
    assert!(
        now - entry.time_ms <= VERSION_HISTORY_RETENTION_DAYS as i64 * 86_400_000,
        "历史应在 30 天内"
    );
    // 只有一个备份目录，不会重复备份。
    let count_after = fs::read_dir(&backups_dir)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("first-")
        })
        .count();
    assert_eq!(count_after, 1);

    // UpToDate 不追加日志。
    let again = engine_a.sync_once(&remote, now + 200).unwrap();
    assert_eq!(again.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(engine_a.load_state().unwrap().log.len(), 1);
}

// ---------------------------------------------------------------- 12. 暂停/关闭

#[test]
fn sync_disable_and_pause_issue_zero_remote_calls_and_options_persist() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let config_a = tmp.path().join("config_a");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();
    {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [8, 8, 8, 255]);
    }
    let engine_a = engine(&root_a, &config_a, "A");
    let state = engine_a.set_options(false, false, true).unwrap();
    assert!(!state.sync_enabled);
    assert!(state.sync_scope.videos);
    let out = engine_a.sync_once(&remote, now).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Disabled);
    assert_eq!(remote.get_head_calls(), 0);
    assert_eq!(remote.put_head_calls(), 0);
    assert_eq!(remote.get_object_calls(), 0);
    assert_eq!(remote.put_object_calls(), 0);
    assert_eq!(remote.test_connection_calls(), 0);

    let state = engine_a.set_options(true, true, true).unwrap();
    assert!(state.paused);
    let out = engine_a.sync_once(&remote, now + 100).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Paused);
    assert_eq!(remote.get_head_calls(), 0);
    assert_eq!(remote.put_head_calls(), 0);
    assert_eq!(remote.get_object_calls(), 0);
    assert_eq!(remote.put_object_calls(), 0);

    engine_a.set_options(true, false, true).unwrap();
    // 重新打开引擎读取持久化选项。
    let reopened = engine(&root_a, &config_a, "A");
    let persisted = reopened.load_state().unwrap();
    assert!(persisted.sync_enabled);
    assert!(!persisted.paused);
    assert!(persisted.sync_scope.videos);
    let out = reopened.sync_once(&remote, now + 200).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(reopened.load_state().unwrap().sync_scope.videos);
}

// ---------------------------------------------------------------- 13. 退避策略

#[test]
fn sync_backoff_policy_grows_caps_jitters_and_respects_retry_after() {
    let defaults = BackoffPolicy::default();
    assert_eq!(defaults.base_ms, 2000);
    assert_eq!(defaults.max_ms, 300_000);
    assert_eq!(defaults.factor, 2.0);
    assert_eq!(defaults.jitter_fraction, 0.2);

    let pure = BackoffPolicy {
        base_ms: 1000,
        max_ms: 8000,
        factor: 2.0,
        jitter_fraction: 0.0,
    };
    let expected = [1000u64, 2000, 4000, 8000, 8000, 8000];
    for (attempt, ms) in expected.iter().enumerate() {
        assert_eq!(
            pure.next_delay(attempt as u32, None, 42),
            Duration::from_millis(*ms),
            "attempt={attempt}"
        );
    }

    // 抖动确定性且在界内，封顶不突破 max。
    let jittered = BackoffPolicy {
        base_ms: 1000,
        max_ms: 8000,
        factor: 2.0,
        jitter_fraction: 0.2,
    };
    for seed in 0..32u64 {
        let d0 = jittered.next_delay(0, None, seed);
        assert!(d0 >= Duration::from_millis(800) && d0 <= Duration::from_millis(1200));
        assert_eq!(d0, jittered.next_delay(0, None, seed));
        let d10 = jittered.next_delay(10, None, seed);
        assert!(d10 >= Duration::from_millis(6400) && d10 <= Duration::from_millis(8000));
    }
    let distinct: BTreeSet<u64> = (0..16u64)
        .map(|seed| jittered.next_delay(0, None, seed).as_millis() as u64)
        .collect();
    assert!(distinct.len() > 1, "不同种子应产生不同抖动");

    // RateLimited 的 Retry-After 构成下界。
    let limited = SyncError::Remote(RemoteError::new(RemoteErrorKind::RateLimited {
        retry_after: Some(Duration::from_secs(7)),
    }));
    let small = BackoffPolicy {
        base_ms: 100,
        max_ms: 1000,
        factor: 2.0,
        jitter_fraction: 0.2,
    };
    assert!(small.next_delay(0, Some(&limited), 1) >= Duration::from_secs(7));
    assert_eq!(
        small.next_delay(0, Some(&limited), 1),
        Duration::from_secs(7)
    );
    let larger = BackoffPolicy {
        base_ms: 10_000,
        max_ms: 60_000,
        factor: 2.0,
        jitter_fraction: 0.0,
    };
    assert_eq!(
        larger.next_delay(0, Some(&limited), 1),
        Duration::from_secs(10)
    );
    let non_remote = SyncError::Invalid("本地错误".to_string());
    assert_eq!(
        pure.next_delay(0, Some(&non_remote), 1),
        Duration::from_millis(1000)
    );
}

// ---------------------------------------------------------------- 14. 基线缓存损坏回退

#[test]
fn sync_corrupt_baseline_cache_falls_back_to_remote_and_rewrites_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id = import_png(&backend, "one.png", [12, 34, 56, 255]);
        backend
            .patch(
                &id,
                &Patch {
                    note: Some("base".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        id
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    // A 改备注上传 seq 2。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    note: Some("A 的更新".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    engine_a.sync_once(&remote, now + 200).unwrap();

    // B 本地缓存损坏 + 本地改收藏，仍应按远端基线正确合并。
    let cache_path = engine_b.paths().cache_dir().join("baseline.json");
    assert!(cache_path.is_file());
    fs::write(&cache_path, b"{not valid json").unwrap();
    {
        let backend = Fullfold::open(&root_b).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    favorite: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let out_b = engine_b.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Merged { seq: 3 });
    let item_b = Fullfold::open(&root_b).unwrap().item(&id).unwrap();
    assert_eq!(item_b.note, "A 的更新");
    assert!(item_b.favorite);
    let cache = read_json(&cache_path).unwrap();
    assert_eq!(cache["v"], serde_json::json!(1));
    let state_b = engine_b.load_state().unwrap();
    assert_eq!(
        cache["commit"].as_str(),
        state_b.baseline_commit.as_deref()
    );
    assert_eq!(cache["tree_sha"].as_str(), state_b.baseline_tree.as_deref());
}

// ---------------------------------------------------------------- 15. 冲突草稿落库外

#[test]
fn sync_body_conflict_drafts_are_written_outside_library() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id = capture_article(&backend, "冲突", "P1\n\nP2\n\nP3\n\nP4\n");
        backend
            .patch(
                &id,
                &Patch {
                    title: Some("冲突文章".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        id
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    let edit = |root: &Path, text: &str, updated_at: &str| {
        let dir = item_dir(root, &id);
        fs::write(dir.join("files/content.md"), text.as_bytes()).unwrap();
        let path = dir.join("item.json");
        let mut value = read_json(&path).unwrap();
        let object = value.as_object_mut().unwrap();
        object.insert("updated_at".into(), serde_json::json!(updated_at));
        object.insert("rev".into(), serde_json::json!(2));
        write_json(&path, &value);
    };
    edit(&root_a, "A1\n\nA2\n\nA3\n\nA4\n", "2026-12-20T00:00:00.000Z");
    edit(&root_b, "B1\n\nB2\n\nB3\n\nB4\n", "2026-12-20T00:20:00.000Z");

    let out_a = engine_a.sync_once(&remote, now + 200).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 2 });
    let out_b = engine_b.sync_once(&remote, now + 300).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Merged { seq: 3 });
    assert_eq!(out_b.conflicts.len(), 1);
    let draft = &out_b.conflicts[0];
    assert_eq!(draft.item_id, id);
    assert!(draft.path.ends_with("/files/content.md"));
    assert_eq!(out_b.report.as_ref().unwrap().conflicts.len(), 1);

    let conflict_files = engine_b.paths().list_conflicts().unwrap();
    assert_eq!(conflict_files.len(), 1, "冲突草稿应落库外 conflicts/");
    let stored: serde_json::Value = read_json(&conflict_files[0]).unwrap();
    assert_eq!(stored["id"], serde_json::json!(draft.id));
    assert_eq!(stored["item_id"], serde_json::json!(id));
    assert!(!root_b.join(".fullfold/conflicts").exists());
    let mut root_files = Vec::new();
    walk_files(&root_b, &root_b, &mut root_files);
    for rel in &root_files {
        assert!(
            !rel.to_string_lossy().contains("conflicts"),
            "冲突草稿不得写进图库：{}",
            rel.display()
        );
    }
    // 冲突时主版本保留本机正文。
    let b_content = fs::read_to_string(item_dir(&root_b, &id).join("files/content.md")).unwrap();
    assert_eq!(b_content, "B1\n\nB2\n\nB3\n\nB4\n");
}


// ---------------------------------------------------------------- 16. 基线重建错误分级

struct FailKeyOnceRemote<'a> {
    inner: &'a MemoryRemote,
    target: ObjectKey,
    error: RemoteError,
    fired: std::sync::Mutex<bool>,
}

impl<'a> FailKeyOnceRemote<'a> {
    fn new(inner: &'a MemoryRemote, target: ObjectKey, error: RemoteError) -> Self {
        Self {
            inner,
            target,
            error,
            fired: std::sync::Mutex::new(false),
        }
    }
}

impl SyncRemote for FailKeyOnceRemote<'_> {
    fn test_connection(&self) -> Result<(), RemoteError> {
        self.inner.test_connection()
    }
    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        self.inner.get_head()
    }
    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError> {
        self.inner.put_head(expected, new)
    }
    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        self.inner.object_exists(key)
    }
    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        if key == &self.target {
            let mut fired = self.fired.lock().unwrap();
            if !*fired {
                *fired = true;
                return Err(self.error.clone());
            }
        }
        self.inner.get_object(key)
    }
    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        self.inner.put_object(key, bytes)
    }
    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        self.inner.delete_object(key)
    }
}

#[test]
fn sync_baseline_rebuild_transient_error_propagates_without_resurrection() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id1, id2) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id1 = import_png(&backend, "one.png", [21, 22, 23, 255]);
        let id2 = import_png(&backend, "two.png", [24, 25, 26, 255]);
        (id1, id2)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    let head_seq1 = remote.head().unwrap().head;
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    // A 删除条目 1 并上传 seq 2。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend.trash(&[id1.clone()]).unwrap();
    }
    engine_a.sync_once(&remote, now + 200).unwrap();
    let head_seq2 = remote.head().unwrap().head;
    assert_eq!(head_seq2.seq, 2);

    // B 的基线缓存按设计可删；重建旧基线 commit 时遇瞬时网络错误。
    let cache_path = engine_b.paths().cache_dir().join("baseline.json");
    fs::remove_file(&cache_path).unwrap();
    let state_before = engine_b.load_state().unwrap();
    assert_eq!(state_before.baseline_commit.as_deref(), Some(head_seq1.commit.as_str()));
    let put_before = remote.put_head_calls();
    let failing = FailKeyOnceRemote::new(
        &remote,
        ObjectKey::Commit(head_seq1.commit.clone()),
        RemoteError::new(RemoteErrorKind::Network),
    );
    let error = engine_b.sync_once(&failing, now + 300).unwrap_err();
    assert!(
        matches!(
            error,
            SyncError::Remote(RemoteError {
                kind: RemoteErrorKind::Network
            })
        ),
        "瞬时网络错误必须透传：{error:?}"
    );
    let state_after = engine_b.load_state().unwrap();
    assert!(
        state_after
            .last_error
            .as_deref()
            .is_some_and(|message| message.contains("网络")),
        "last_error={:?}",
        state_after.last_error
    );
    assert_eq!(
        state_after.baseline_commit.as_deref(),
        Some(head_seq1.commit.as_str()),
        "失败必须保留旧 baseline"
    );
    assert_eq!(state_after.last_head.as_ref().unwrap().seq, 1);
    assert_eq!(state_after.log.len(), state_before.log.len());
    assert_eq!(remote.put_head_calls(), put_before, "不得产生新提交");
    assert_eq!(remote.head().unwrap().head.commit, head_seq2.commit);
    assert!(has_item_dir(&root_b, &id1), "失败发生在应用前，本地未改动");

    // 下一次正常同步成功应用远端删除，条目 1 不再存在。
    let out_b = engine_b.sync_once(&remote, now + 400).unwrap();
    assert!(matches!(
        out_b.status,
        SyncOutcomeStatus::Downloaded { .. } | SyncOutcomeStatus::Merged { .. }
    ));
    assert!(!has_item_dir(&root_b, &id1));
    assert!(has_item_dir(&root_b, &id2));
    assert_eq!(engine_b.load_state().unwrap().last_error, None);
}

#[test]
fn sync_baseline_missing_object_downgrades_to_first_merge() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id1, id2) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id1 = import_png(&backend, "one.png", [31, 32, 33, 255]);
        let id2 = import_png(&backend, "two.png", [34, 35, 36, 255]);
        (id1, id2)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    let head_seq1 = remote.head().unwrap().head;
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend.trash(&[id1.clone()]).unwrap();
    }
    engine_a.sync_once(&remote, now + 200).unwrap();

    // 基线缓存损坏且基线 commit 对象确实缺失 → 只有这种情形才降级 base=None。
    fs::write(engine_b.paths().cache_dir().join("baseline.json"), b"{broken").unwrap();
    remote
        .delete_object(&ObjectKey::Commit(head_seq1.commit.clone()))
        .unwrap();
    let out_b = engine_b.sync_once(&remote, now + 300).unwrap();
    assert!(matches!(
        out_b.status,
        SyncOutcomeStatus::Merged { .. } | SyncOutcomeStatus::Downloaded { .. }
    ));
    assert!(
        out_b.summary.contains("基线不可用") || out_b.summary.contains("已按首次合并"),
        "summary={}",
        out_b.summary
    );
    assert_eq!(engine_b.load_state().unwrap().last_error, None);
    assert!(has_item_dir(&root_b, &id1));
    assert!(has_item_dir(&root_b, &id2));
    let _ = id2;
}

// ---------------------------------------------------------------- 轻量 head 检查与取消

#[test]
fn remote_head_only_reads_head_without_scan_or_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    let now = 1_800_000_000_000_i64;
    {
        let backend = Fullfold::open(&root).unwrap();
        capture_article(&backend, "head", "P1\n\nP2");
    }
    let mut remote = MemoryRemote::new();
    let engine = engine(&root, &config, "A");

    // 远端尚无 head：只请求一次 get_head，不下载对象。
    assert_eq!(engine.remote_head(&remote).unwrap(), None);
    assert_eq!(remote.get_head_calls(), 1);
    assert_eq!(remote.get_object_calls(), 0);
    assert_eq!(remote.put_object_calls(), 0);
    assert_eq!(remote.put_head_calls(), 0);

    // 首次同步后远端 head 与本地 last_head 一致；轻量检查只增加一次 get_head。
    engine.sync_once(&remote, now).unwrap();
    let state_before = engine.load_state().unwrap();
    let head_before = remote.get_head_calls();
    let objects_before = remote.get_object_calls();
    let puts_before = remote.put_object_calls();
    let heads_put_before = remote.put_head_calls();
    let checked = engine.remote_head(&remote).unwrap().expect("远端应存在 head");
    assert_eq!(Some(&checked), state_before.last_head.as_ref());
    assert_eq!(remote.get_head_calls(), head_before + 1);
    assert_eq!(remote.get_object_calls(), objects_before);
    assert_eq!(remote.put_object_calls(), puts_before);
    assert_eq!(remote.put_head_calls(), heads_put_before);
    // 只读检查不修改本地状态（检查时间由调用方更新）。
    let state_after = engine.load_state().unwrap();
    assert_eq!(state_after.last_head, state_before.last_head);
    assert_eq!(state_after.last_sync_ms, state_before.last_sync_ms);
    assert_eq!(state_after.log.len(), state_before.log.len());

    // 远端 head 变化后返回值随之变化。
    {
        let backend = Fullfold::open(&root).unwrap();
        capture_article(&backend, "changed", "P1\n\nP2\n\nP3");
    }
    engine.sync_once(&remote, now + 100).unwrap();
    let checked_again = engine.remote_head(&remote).unwrap().unwrap();
    assert_ne!(checked_again, checked);
}

struct CancelledRemote;

impl SyncRemote for CancelledRemote {
    fn is_cancelled(&self) -> bool {
        true
    }
    fn test_connection(&self) -> Result<(), RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn put_head(&self, _: Option<&HeadRef>, _: &Head) -> Result<HeadRef, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn object_exists(&self, _: &ObjectKey) -> Result<bool, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn get_object(&self, _: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn put_object(&self, _: &ObjectKey, _: &[u8]) -> Result<(), RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
    fn delete_object(&self, _: &ObjectKey) -> Result<(), RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Cancelled))
    }
}

#[test]
fn cancellation_is_not_recorded_as_sync_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config = tmp.path().join("config");
    {
        let backend = Fullfold::open(&root).unwrap();
        capture_article(&backend, "cancel", "P1");
    }
    let engine = engine(&root, &config, "A");
    let error = engine.sync_once(&CancelledRemote, 1_800_000_000_000).unwrap_err();
    assert!(matches!(
        error,
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::Cancelled
        })
    ));
    let state = engine.load_state().unwrap();
    assert!(state.last_error.is_none());
    assert!(state.last_head.is_none());
    let error = engine.remote_head(&CancelledRemote).unwrap_err();
    assert!(matches!(
        error,
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::Cancelled
        })
    ));
}
