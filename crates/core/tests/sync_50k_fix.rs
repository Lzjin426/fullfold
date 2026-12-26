//! 50k 增量同步修复定向回归（基线复用、回读范围、缓存降级与远端缺失报错契约）。
//!
//! 全部使用 `tempfile` 隔离库/配置目录与 `MemoryRemote`，不触真实图库与正式配置。

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::sync::*;
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, ImportSource,
    Patch,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use serde_json::json;

fn png_bytes(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(8 * 8 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 8, 8, ExtendedColorType::Rgba8)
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

fn read_json(path: &Path) -> serde_json::Result<serde_json::Value> {
    serde_json::from_slice(&fs::read(path).expect("读取 JSON 文件"))
}

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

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

fn modify_item_note(root: &Path, id: &str, note: &str) {
    let path = item_dir(root, id).join("item.json");
    let mut item = read_json(&path).unwrap();
    item["note"] = json!(note);
    item["updated_at"] = json!("2026-12-26T00:00:00Z");
    item["rev"] = json!(2);
    write_json(&path, &item);
}

fn modify_clip_content(root: &Path, id: &str, markdown: &str) {
    let dir = item_dir(root, id);
    let bytes = markdown.as_bytes();
    fs::write(dir.join("files/content.md"), bytes).unwrap();
    let path = dir.join("item.json");
    let mut item = read_json(&path).unwrap();
    item["sha256"] = json!(sha256_hex(bytes));
    item["bytes"] = json!(bytes.len() as u64);
    item["updated_at"] = json!("2026-12-26T00:00:00Z");
    item["rev"] = json!(2);
    write_json(&path, &item);
}

fn assert_missing_object_error<T: std::fmt::Debug>(result: Result<T, SyncError>) {
    let error = result.expect_err("远端对象缺失必须报错");
    let text = format!("{error}");
    assert!(
        text.contains("云端缺少对象"),
        "期望云端缺少对象错误，实际：{text}"
    );
}

#[test]
fn strip_scope_cow_borrows_when_scope_covers_everything() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    {
        let backend = Fullfold::open(&root).unwrap();
        import_png(&backend, "one.png", [1, 2, 3, 255]);
        capture_article(&backend, "clip", "正文一");
    }
    let state = LibrarySyncState::new("lib_probe");
    let snapshot = Snapshot::from_library(
        &root,
        &SnapshotOptions {
            scope: SyncScope::default(),
            tombstones: state.tombstones,
        },
    )
    .unwrap();
    let scope = SyncScope {
        images: true,
        clips: true,
        videos: false,
    };
    let borrowed = strip_scope_cow(&snapshot, &scope, &BTreeSet::new(), true).unwrap();
    assert!(matches!(borrowed, Cow::Borrowed(_)), "全选范围应零拷贝借用");

    let images_only = SyncScope {
        images: true,
        clips: false,
        videos: false,
    };
    let owned = strip_scope_cow(&snapshot, &images_only, &BTreeSet::new(), true).unwrap();
    assert!(matches!(owned, Cow::Owned(_)), "存在未选分类时必须剥离");
    assert!(owned.items.len() < snapshot.items.len());
}

#[test]
fn incremental_pull_reuses_baseline_and_reads_only_changed_item() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id_edit, clip_id) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let mut first = None;
        for i in 0..5u8 {
            let id = import_png(&backend, &format!("p{i}.png"), [i + 1, 2, 3, 255]);
            first.get_or_insert(id);
        }
        let clip = capture_article(&backend, "clip", "第一段\n\n第二段");
        (first.unwrap(), clip)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    let first_b = engine_b.sync_once(&remote, now + 100).unwrap();
    assert!(matches!(first_b.status, SyncOutcomeStatus::Downloaded { seq: 1 }));
    assert!(engine_b.paths().cache_dir().join("baseline.json").is_file());

    // 仅改一条图片条目的 note：item.json 变化，资产与其余条目/正文均未变。
    modify_item_note(&root_a, &id_edit, "仅改一条");
    let push_inc = engine_a.sync_once(&remote, now + 200).unwrap();
    assert!(matches!(push_inc.status, SyncOutcomeStatus::Uploaded { seq: 2 }));

    // B 增量拉取：基线复用后只回读 meta/library.json、meta/tombstones.json 与 1 条变更 item.json。
    let gets_before = remote.get_object_calls();
    let pull_inc = engine_b.sync_once(&remote, now + 300).unwrap();
    let sync_gets = remote.get_object_calls() - gets_before;
    assert!(
        matches!(pull_inc.status, SyncOutcomeStatus::Downloaded { seq: 2 }),
        "got {:?}",
        pull_inc.status
    );
    assert_eq!(
        pull_inc.downloaded_objects, 3,
        "只应回读 library/tombstones 与变更条目，实际 {}",
        pull_inc.downloaded_objects
    );
    assert!(
        sync_gets <= pull_inc.downloaded_objects as u64 + 8,
        "get_object 调用数 {sync_gets} 不得回到全量条目回读量级"
    );
    let b_item = read_json(&item_dir(&root_b, &id_edit).join("item.json")).unwrap();
    assert_eq!(b_item["note"], json!("仅改一条"));
    assert!(item_dir(&root_b, &clip_id).join("files/content.md").is_file());

    // 下一轮无变化：B 直接 UpToDate，只读提交/树两个元数据对象，零内容回读。
    let gets_idle = remote.get_object_calls();
    let idle = engine_b.sync_once(&remote, now + 400).unwrap();
    assert_eq!(idle.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(
        remote.get_object_calls() - gets_idle,
        2,
        "UpToDate 仅应读取提交与树对象"
    );
}

#[test]
fn incremental_pull_reads_changed_content_and_reports_missing_objects() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id_img, clip_id) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let img = import_png(&backend, "one.png", [9, 8, 7, 255]);
        let clip = capture_article(&backend, "clip", "原文\n\n第二段");
        (img, clip)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();

    // 改正文：item.json 与 files/content.md 都变化；B 只回读这两项 + 2 个元数据对象。
    modify_clip_content(&root_a, &clip_id, "改后正文\n\n新第二段");
    let push_content = engine_a.sync_once(&remote, now + 200).unwrap();
    assert!(matches!(push_content.status, SyncOutcomeStatus::Uploaded { seq: 2 }));
    let pull_content = engine_b.sync_once(&remote, now + 300).unwrap();
    assert!(matches!(pull_content.status, SyncOutcomeStatus::Downloaded { seq: 2 }));
    assert_eq!(
        pull_content.downloaded_objects, 4,
        "应只回读 library/tombstones + 变更 item.json + 变更 content.md"
    );
    let b_content = fs::read(item_dir(&root_b, &clip_id).join("files/content.md")).unwrap();
    assert_eq!(b_content, "改后正文\n\n新第二段".as_bytes());

    // 契约 1：新设备首拉时远端缺 item.json 对象必须报错，恢复后重试成功。
    let tree = tree_of_head(&remote);
    let item_entry = tree
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("/item.json"))
        .unwrap();
    let item_key = ObjectKey::Blob(item_entry.sha.clone());
    let item_bytes = remote.stored_key(&item_key).unwrap();
    remote.delete_object(&item_key).unwrap();
    let root_c = tmp.path().join("c");
    let config_c = tmp.path().join("config_c");
    clone_library_shell(&root_a, &root_c);
    let engine_c = engine(&root_c, &config_c, "C");
    assert_missing_object_error(engine_c.sync_once(&remote, now + 400));
    remote.put_object(&item_key, &item_bytes).unwrap();
    let retry_c = engine_c.sync_once(&remote, now + 500).unwrap();
    assert!(matches!(retry_c.status, SyncOutcomeStatus::Downloaded { seq: 2 }));

    // 契约 2：新设备首拉时远端缺资产对象（original.png）必须报错，恢复后重试成功。
    let asset_entry = tree
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("/files/original.png"))
        .unwrap();
    let asset_key = ObjectKey::Blob(asset_entry.sha.clone());
    let asset_bytes = remote.stored_key(&asset_key).unwrap();
    remote.delete_object(&asset_key).unwrap();
    let root_d = tmp.path().join("d");
    let config_d = tmp.path().join("config_d");
    clone_library_shell(&root_a, &root_d);
    let engine_d = engine(&root_d, &config_d, "D");
    assert_missing_object_error(engine_d.sync_once(&remote, now + 600));
    remote.put_object(&asset_key, &asset_bytes).unwrap();
    let retry_d = engine_d.sync_once(&remote, now + 700).unwrap();
    assert!(matches!(retry_d.status, SyncOutcomeStatus::Downloaded { seq: 2 }));

    // 契约 3：B 已有基线缓存时，缺失“本轮变更条目”的远端对象仍必须报错（不被复用掩盖）。
    modify_item_note(&root_a, &id_img, "第二轮变更");
    let push_again = engine_a.sync_once(&remote, now + 800).unwrap();
    assert!(matches!(push_again.status, SyncOutcomeStatus::Uploaded { seq: 3 }));
    let tree3 = tree_of_head(&remote);
    let changed_entry = tree3
        .entries
        .iter()
        .find(|entry| entry.path.ends_with(&format!("{id_img}/item.json")))
        .unwrap();
    let changed_key = ObjectKey::Blob(changed_entry.sha.clone());
    let changed_bytes = remote.stored_key(&changed_key).unwrap();
    remote.delete_object(&changed_key).unwrap();
    assert_missing_object_error(engine_b.sync_once(&remote, now + 900));
    remote.put_object(&changed_key, &changed_bytes).unwrap();
    let retry_b = engine_b.sync_once(&remote, now + 1000).unwrap();
    assert!(matches!(retry_b.status, SyncOutcomeStatus::Downloaded { seq: 3 }));
    let b_img = read_json(&item_dir(&root_b, &id_img).join("item.json")).unwrap();
    assert_eq!(b_img["note"], json!("第二轮变更"));
}

#[test]
fn corrupt_or_missing_baseline_cache_falls_back_and_still_converges() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();

    let (id1, clip_id) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id1 = import_png(&backend, "one.png", [4, 4, 4, 255]);
        let clip = capture_article(&backend, "clip", "正文一\n\n正文二");
        (id1, clip)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, now).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, now + 100).unwrap();
    let baseline_path = engine_b.paths().cache_dir().join("baseline.json");
    assert!(baseline_path.is_file());

    // 边界 1：B 的基线缓存损坏 + 远端前进（条目与正文均改）。
    fs::write(&baseline_path, b"{broken").unwrap();
    modify_item_note(&root_a, &id1, "坏缓存后的变更");
    modify_clip_content(&root_a, &clip_id, "坏缓存后的正文");
    let push1 = engine_a.sync_once(&remote, now + 200).unwrap();
    assert!(matches!(push1.status, SyncOutcomeStatus::Uploaded { seq: 2 }));
    let pull_corrupt = engine_b.sync_once(&remote, now + 300).unwrap();
    assert!(matches!(pull_corrupt.status, SyncOutcomeStatus::Downloaded { seq: 2 }));
    let b_item = read_json(&item_dir(&root_b, &id1).join("item.json")).unwrap();
    assert_eq!(b_item["note"], json!("坏缓存后的变更"));
    let b_content = fs::read(item_dir(&root_b, &clip_id).join("files/content.md")).unwrap();
    assert_eq!(b_content, "坏缓存后的正文".as_bytes());
    let rebuilt: serde_json::Value =
        serde_json::from_slice(&fs::read(&baseline_path).unwrap()).expect("缓存应被重建为合法 JSON");
    assert_eq!(rebuilt["v"], json!(1));

    // 边界 2：缓存被删除 + 远端再次前进；缺失缓存回退远端重建基线后仍正确合并。
    fs::remove_file(&baseline_path).unwrap();
    modify_item_note(&root_a, &id1, "缺缓存后的变更");
    let push2 = engine_a.sync_once(&remote, now + 400).unwrap();
    assert!(matches!(push2.status, SyncOutcomeStatus::Uploaded { seq: 3 }));
    let pull_missing = engine_b.sync_once(&remote, now + 500).unwrap();
    assert!(matches!(pull_missing.status, SyncOutcomeStatus::Downloaded { seq: 3 }));
    let b_item2 = read_json(&item_dir(&root_b, &id1).join("item.json")).unwrap();
    assert_eq!(b_item2["note"], json!("缺缓存后的变更"));
    assert!(baseline_path.is_file());

    // 缓存在位且无变化：B UpToDate，A UpToDate。
    assert_eq!(
        engine_b.sync_once(&remote, now + 600).unwrap().status,
        SyncOutcomeStatus::UpToDate
    );
    assert_eq!(
        engine_a.sync_once(&remote, now + 700).unwrap().status,
        SyncOutcomeStatus::UpToDate
    );
}

#[test]
fn patch_through_backend_does_not_break_baseline_reuse() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let now = 1_800_000_000_000_i64;
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "one.png", [7, 7, 7, 255])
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
                    title: Some("后端补丁标题".into()),
                    rating: Some(4),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let pushed = engine_a.sync_once(&remote, now + 200).unwrap();
    assert!(matches!(pushed.status, SyncOutcomeStatus::Uploaded { seq: 2 }));
    let pulled = engine_b.sync_once(&remote, now + 300).unwrap();
    assert!(matches!(pulled.status, SyncOutcomeStatus::Downloaded { seq: 2 }));
    assert_eq!(
        pulled.downloaded_objects, 3,
        "仅变更条目 + 2 个元数据对象需要回读"
    );
    let b_item = read_json(&item_dir(&root_b, &id).join("item.json")).unwrap();
    assert_eq!(b_item["title"], json!("后端补丁标题"));
    assert_eq!(b_item["rating"], json!(4));
}
