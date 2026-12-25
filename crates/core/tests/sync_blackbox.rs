//! M1d 黑盒考卷：冲突解决/撤销、版本历史恢复、按需下载视频、删除防复活、
//! 配额与错误人话、库外状态隔离。
//!
//! 全部用 `tempfile` 临时图库 + `MemoryRemote`，走真实 `Fullfold` / `SyncEngine` 读写。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fullfold_core::sync::*;
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Patch,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

const NOW: i64 = 1_800_000_000_000;
const BASE_TEXT: &str = "P1\n\nP2\n\nP3\n\nP4\n";
const OURS_TEXT: &str = "B1\n\nB2\n\nB3\n\nB4\n";
const THEIRS_TEXT: &str = "A1\n\nA2\n\nA3\n\nA4\n";
const A_UPDATED: &str = "2027-01-15T07:50:00.000Z";
const B_UPDATED: &str = "2027-01-15T07:57:00.000Z";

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
            vec![fullfold_core::ImportSource::Bytes {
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
    let report = backend
        .save_capture(&payload, &mut |_| {})
        .expect("捕获文章");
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

fn tree_has_path(tree: &Tree, path: &str) -> bool {
    tree.entries.iter().any(|entry| entry.path == path)
}

fn tree_suffix_bytes(remote: &MemoryRemote, suffix: &str) -> Option<Vec<u8>> {
    let tree = tree_of_head(remote);
    let entry = tree
        .entries
        .iter()
        .find(|entry| entry.path.ends_with(suffix))?;
    assert!(!entry.chunked, "测试辅助仅处理小文件：{}", entry.path);
    remote.stored_key(&ObjectKey::Blob(entry.sha.clone()))
}

fn commit_obj(remote: &MemoryRemote, sha: &str) -> Commit {
    let bytes = remote
        .stored_key(&ObjectKey::Commit(sha.to_string()))
        .expect("提交对象应在远端");
    Commit::parse(&bytes).unwrap()
}

fn edit_article(root: &Path, id: &str, text: &str, updated_at: &str, rev: u64) {
    let dir = item_dir(root, id);
    fs::write(dir.join("files/content.md"), text.as_bytes()).unwrap();
    let path = dir.join("item.json");
    let mut value = read_json(&path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert("updated_at".into(), serde_json::json!(updated_at));
    object.insert("rev".into(), serde_json::json!(rev));
    object.insert(
        "sha256".into(),
        serde_json::json!(sha256_hex(text.as_bytes())),
    );
    object.insert("bytes".into(), serde_json::json!(text.len() as u64));
    write_json(&path, &value);
}

/// 在条目目录写入视频文件、封面与 `videos[]` 内容身份；返回视频字节。
fn add_video_refs(root: &Path, id: &str, video_rel: &str, video_bytes: &[u8]) -> Vec<u8> {
    let dir = item_dir(root, id);
    let poster_rel = "files/videos/v1.jpg";
    let poster = dir.join(poster_rel);
    fs::create_dir_all(poster.parent().unwrap()).unwrap();
    fs::write(&poster, b"poster-bytes").unwrap();
    let video_path = dir.join(video_rel);
    fs::create_dir_all(video_path.parent().unwrap()).unwrap();
    fs::write(&video_path, video_bytes).unwrap();
    let video_sha = sha256_hex(video_bytes);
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
            "bytes": video_bytes.len() as u64,
            "content_sha256": video_sha,
            "content_bytes": video_bytes.len() as u64,
            "is_gif": false
        }]),
    );
    write_json(&path, &value);
    video_bytes.to_vec()
}

fn release_video(root: &Path, id: &str, video_rel_in_item: &str) {
    let dir = item_dir(root, id);
    let _ = fs::remove_file(dir.join(video_rel_in_item));
    let path = dir.join("item.json");
    let mut value = read_json(&path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.remove("video_file");
    if let Some(serde_json::Value::Array(videos)) = object.get_mut("videos") {
        for video in videos {
            if let Some(item) = video.as_object_mut() {
                item.remove("file");
            }
        }
    }
    write_json(&path, &value);
}

fn assert_no_sync_state_in_library(root: &Path) {
    let mut files = Vec::new();
    walk_files(root, root, &mut files);
    for rel in files {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let lower = rel_str.to_ascii_lowercase();
        let name = rel
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        assert!(
            !lower.contains("conflict"),
            "图库出现冲突状态文件：{rel_str}"
        );
        assert!(
            !lower.contains("resolved") && !lower.contains("/undo/") && !lower.contains("undo_"),
            "图库出现已解决/撤销状态文件：{rel_str}"
        );
        assert!(
            !matches!(
                name.as_str(),
                "state.json" | "device.json" | "baseline.json" | "history.json"
            ),
            "图库出现同步状态文件：{rel_str}"
        );
        assert!(
            !lower.starts_with("sync/") && !lower.contains("/sync/"),
            "图库出现同步目录：{rel_str}"
        );
        assert!(
            !lower.contains("/staging/sync-") && !lower.contains("staging\\sync-"),
            "图库残留同步暂存文件：{rel_str}"
        );
        if !lower.starts_with(".fullfold/") && !lower.starts_with(".tuxia/") {
            let allowed = name == "item.json"
                || lower.starts_with("files/")
                || lower.contains("/files/")
                || lower.starts_with("trash/")
                || lower.contains("/trash/")
                || name == "external-tags.json";
            assert!(allowed, "图库目录出现非 Truth 文件：{rel_str}");
        }
    }
    assert!(!root.join("sync").exists(), "图库根出现 sync 目录");
}

// ---------------------------------------------------------------- 冲突夹具

struct ConflictFixture {
    root_a: PathBuf,
    root_b: PathBuf,
    engine_a: SyncEngine,
    engine_b: SyncEngine,
    remote: MemoryRemote,
    id: String,
    head_seq2: String,
    head_seq3: String,
    draft: ConflictRecordDraft,
}

fn setup_conflict(tmp: &Path) -> ConflictFixture {
    let root_a = tmp.join("a");
    let root_b = tmp.join("b");
    let config_a = tmp.join("config_a");
    let config_b = tmp.join("config_b");
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        capture_article(&backend, "冲突文章", BASE_TEXT)
    };
    let engine_a = engine(&root_a, &config_a, "A 的设备");
    let out_a1 = engine_a.sync_once(&remote, NOW).unwrap();
    assert_eq!(out_a1.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B 的设备");
    let out_b1 = engine_b.sync_once(&remote, NOW + 100).unwrap();
    assert_eq!(out_b1.status, SyncOutcomeStatus::Downloaded { seq: 1 });

    edit_article(&root_a, &id, THEIRS_TEXT, A_UPDATED, 3);
    edit_article(&root_b, &id, OURS_TEXT, B_UPDATED, 3);
    let out_a2 = engine_a.sync_once(&remote, NOW + 200).unwrap();
    assert_eq!(out_a2.status, SyncOutcomeStatus::Uploaded { seq: 2 });
    let head_seq2 = remote.head().unwrap().head.commit.clone();
    let out_b2 = engine_b.sync_once(&remote, NOW + 300).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::Merged { seq: 3 });
    assert_eq!(out_b2.conflicts.len(), 1, "应生成 1 条真冲突");
    let draft = out_b2.conflicts[0].clone();
    let head_seq3 = remote.head().unwrap().head.commit.clone();

    // 冲突记录只落库外配置目录，图库内无任何冲突/同步状态文件。
    let conflict_files = engine_b.paths().list_conflicts().unwrap();
    assert_eq!(conflict_files.len(), 1);
    assert!(conflict_files[0].starts_with(&config_b));
    assert!(engine_a.paths().list_conflicts().unwrap().is_empty());
    assert_no_sync_state_in_library(&root_b);
    assert_no_sync_state_in_library(&root_a);

    ConflictFixture {
        root_a,
        root_b,
        engine_a,
        engine_b,
        remote,
        id,
        head_seq2,
        head_seq3,
        draft,
    }
}

// ---------------------------------------------------------------- 1. 冲突：保留本机 + 撤销 + 历史恢复

#[test]
fn sync_blackbox_conflict_keep_local_undo_history_and_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = setup_conflict(tmp.path());
    let id = fx.id.clone();

    // 冲突视图：list 只返回开放记录，词级差异 red/green 可还原双方全文。
    let open_list = fx.engine_b.list_conflicts().unwrap();
    assert_eq!(open_list.len(), 1);
    assert_eq!(open_list[0].id, fx.draft.id);
    assert_eq!(open_list[0].item_id, id);
    assert_eq!(open_list[0].ours_text, OURS_TEXT);
    assert_eq!(open_list[0].theirs_text, THEIRS_TEXT);
    let detail = fx
        .engine_b
        .read_conflict(&fx.draft.id)
        .unwrap()
        .expect("应能读取冲突详情");
    assert!(detail.open);
    assert!(!detail.word_diff.is_empty());
    assert!(
        detail
            .word_diff
            .iter()
            .any(|segment| segment.kind == WordDiffKind::OursOnly)
    );
    assert!(
        detail
            .word_diff
            .iter()
            .any(|segment| segment.kind == WordDiffKind::TheirsOnly)
    );
    let ours_rebuilt: String = detail
        .word_diff
        .iter()
        .filter(|segment| segment.kind != WordDiffKind::TheirsOnly)
        .map(|segment| segment.text.as_str())
        .collect();
    let theirs_rebuilt: String = detail
        .word_diff
        .iter()
        .filter(|segment| segment.kind != WordDiffKind::OursOnly)
        .map(|segment| segment.text.as_str())
        .collect();
    assert_eq!(ours_rebuilt, OURS_TEXT);
    assert_eq!(theirs_rebuilt, THEIRS_TEXT);

    let dir_b = item_dir(&fx.root_b, &id);
    let pre_item = fs::read(dir_b.join("item.json")).unwrap();
    let pre_content = fs::read(dir_b.join("files/content.md")).unwrap();
    let pre_rev = read_json(&dir_b.join("item.json")).unwrap()["rev"]
        .as_u64()
        .unwrap();

    // 保留本机：正文不变，更新 updated_at/rev，不触发网络，冲突移出开放列表。
    let t0 = NOW + 1_000;
    let resolution = fx
        .engine_b
        .resolve_conflict(&fx.draft.id, ConflictChoice::KeepLocal, t0)
        .unwrap();
    assert_eq!(resolution.conflict_id, fx.draft.id);
    assert_eq!(resolution.choice, ConflictChoice::KeepLocal);
    assert!(resolution.undo_token.starts_with("undo_"));
    assert_eq!(resolution.undo_expires_ms, t0 + UNDO_WINDOW_MS);
    assert_eq!(resolution.duplicate_path, None);
    assert_eq!(
        fs::read(dir_b.join("files/content.md")).unwrap(),
        pre_content
    );
    let after_item = read_json(&dir_b.join("item.json")).unwrap();
    assert_eq!(after_item["rev"].as_u64().unwrap(), pre_rev + 1);
    assert_eq!(after_item["updated_at"], "2027-01-15T08:00:01.000Z");
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    let resolved_detail = fx
        .engine_b
        .read_conflict(&fx.draft.id)
        .unwrap()
        .expect("已解决记录仍可读取");
    assert!(!resolved_detail.open);
    assert_eq!(resolved_detail.record.ours_text, OURS_TEXT);
    assert_eq!(resolved_detail.record.theirs_text, THEIRS_TEXT);
    assert!(
        fx.engine_b
            .paths()
            .resolved_conflict_path(&fx.draft.id)
            .is_file()
    );
    assert_eq!(fx.remote.put_head_calls(), 3, "解决冲突不得直接触发网络");

    // 10 秒内撤销：item.json 与 content.md 字节级恢复，冲突重新 open，副本/撤销记录清理。
    assert!(
        fx.engine_b
            .undo_conflict_resolution(&resolution.undo_token, t0 + 5_000)
            .unwrap()
    );
    assert_eq!(fs::read(dir_b.join("item.json")).unwrap(), pre_item);
    assert_eq!(
        fs::read(dir_b.join("files/content.md")).unwrap(),
        pre_content
    );
    assert!(
        !fx.engine_b
            .paths()
            .undo_path(&resolution.undo_token)
            .exists()
    );
    assert!(
        !fx.engine_b
            .paths()
            .resolved_conflict_path(&fx.draft.id)
            .exists()
    );
    assert_eq!(fx.engine_b.list_conflicts().unwrap().len(), 1);
    assert!(
        fx.engine_b
            .read_conflict(&fx.draft.id)
            .unwrap()
            .unwrap()
            .open
    );
    assert!(
        !fx.engine_b
            .undo_conflict_resolution(&resolution.undo_token, t0 + 6_000)
            .unwrap()
    );

    // 再次解决并同步：自动推送新提交，不重复弹同一冲突，远端与对端收敛。
    let t1 = t0 + 7_000;
    let resolution2 = fx
        .engine_b
        .resolve_conflict(&fx.draft.id, ConflictChoice::KeepLocal, t1)
        .unwrap();
    assert_eq!(resolution2.undo_expires_ms, t1 + UNDO_WINDOW_MS);
    let out_b = fx.engine_b.sync_once(&fx.remote, t1 + 100).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Uploaded { seq: 4 });
    assert!(out_b.conflicts.is_empty());
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    let head_seq4 = fx.remote.head().unwrap().head.commit.clone();
    let out_b_again = fx.engine_b.sync_once(&fx.remote, t1 + 200).unwrap();
    assert_eq!(out_b_again.status, SyncOutcomeStatus::UpToDate);
    assert!(out_b_again.conflicts.is_empty());
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    let out_a = fx.engine_a.sync_once(&fx.remote, t1 + 300).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Downloaded { seq: 4 });
    assert!(out_a.conflicts.is_empty());
    assert_eq!(
        fs::read_to_string(item_dir(&fx.root_a, &id).join("files/content.md")).unwrap(),
        OURS_TEXT
    );
    assert_eq!(
        tree_suffix_bytes(&fx.remote, "/files/content.md").unwrap(),
        OURS_TEXT.as_bytes()
    );
    assert_eq!(fx.engine_a.list_conflicts().unwrap().len(), 0);

    // 版本历史：列出多版本、时间倒序、仅 head 标 current，摘要合并自 state.history。
    let t_hist = t1 + 400;
    let history = fx.engine_b.version_history(&fx.remote, t_hist).unwrap();
    assert!(history.len() >= 4, "历史应含多版本：{:?}", history);
    for pair in history.windows(2) {
        assert!(pair[0].time_ms >= pair[1].time_ms, "历史应按时间倒序");
    }
    let current_entries: Vec<&VersionEntry> =
        history.iter().filter(|entry| entry.current).collect();
    assert_eq!(current_entries.len(), 1);
    assert_eq!(current_entries[0].commit, head_seq4);
    for entry in &history {
        assert!(!entry.summary.trim().is_empty(), "summary 不应为空");
        assert!(!entry.device_name.trim().is_empty(), "device_name 不应为空");
    }
    assert!(history.iter().any(|entry| entry.commit == fx.head_seq2));
    assert!(history.iter().any(|entry| entry.commit == fx.head_seq3));

    // 恢复旧版本：写新提交（父为当前 head），内容回退到旧树，旧提交历史保留。
    let t_restore = t1 + 500;
    let restored = fx
        .engine_b
        .restore_version(&fx.remote, &fx.head_seq2, t_restore)
        .unwrap();
    assert_eq!(restored.status, SyncOutcomeStatus::Restored { seq: 5 });
    assert_eq!(restored.seq, Some(5));
    let new_head = fx.remote.head().unwrap().head.commit.clone();
    assert_eq!(restored.head_commit.as_deref(), Some(new_head.as_str()));
    let new_commit = commit_obj(&fx.remote, &new_head);
    let old_commit = commit_obj(&fx.remote, &fx.head_seq2);
    assert_eq!(new_commit.seq, 5);
    assert_eq!(new_commit.parents, vec![head_seq4.clone()]);
    assert_eq!(new_commit.tree, old_commit.tree);
    assert_eq!(
        new_commit.message,
        format!("恢复版本 {}", &fx.head_seq2[..8])
    );
    assert_eq!(
        fs::read_to_string(item_dir(&fx.root_b, &id).join("files/content.md")).unwrap(),
        THEIRS_TEXT
    );
    let b_item = read_json(&item_dir(&fx.root_b, &id).join("item.json")).unwrap();
    assert_eq!(b_item["sha256"], sha256_hex(THEIRS_TEXT.as_bytes()));
    assert_eq!(b_item["bytes"].as_u64().unwrap(), THEIRS_TEXT.len() as u64);
    assert_eq!(b_item["updated_at"], A_UPDATED);
    // 历史旧提交对象全部仍在远端。
    for old in [&fx.head_seq2, &fx.head_seq3, &head_seq4] {
        assert!(
            fx.remote
                .stored_key(&ObjectKey::Commit(old.clone()))
                .is_some()
        );
    }
    let history_after = fx
        .engine_b
        .version_history(&fx.remote, t_restore + 100)
        .unwrap();
    let head_entry = history_after
        .iter()
        .find(|entry| entry.commit == new_head)
        .expect("新恢复提交应在历史中");
    assert!(head_entry.current);
    assert!(head_entry.message.contains("恢复版本"));
    let old_entry = history_after
        .iter()
        .find(|entry| entry.commit == head_seq4)
        .expect("恢复前的 head 仍应保留在历史中");
    assert!(!old_entry.current);
    assert!(
        history_after
            .iter()
            .any(|entry| entry.commit == fx.head_seq2)
    );

    // 恢复到与当前 head 相同的树：直接 UpToDate，不再写提交。
    let same = fx
        .engine_b
        .restore_version(&fx.remote, &fx.head_seq2, t_restore + 200)
        .unwrap();
    assert_eq!(same.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(fx.remote.head().unwrap().head.seq, 5);

    // 目标提交不存在时返回明确错误。
    let bad = "0".repeat(64);
    let error = fx
        .engine_b
        .restore_version(&fx.remote, &bad, t_restore + 300)
        .unwrap_err();
    assert!(matches!(error, SyncError::Protocol(_)), "error={error:?}");

    // 30 天窗口：远端更久之后的 now 只保留当前 head。
    let distant = t_restore + 31 * 86_400_000;
    let clipped = fx.engine_b.version_history(&fx.remote, distant).unwrap();
    assert_eq!(clipped.len(), 1);
    assert!(clipped[0].current);
    assert_eq!(clipped[0].commit, new_head);
}

#[test]
fn sync_blackbox_version_article_preview_is_read_only_and_verifies() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = setup_conflict(tmp.path());
    let state_path = fx.engine_b.paths().state_path();
    let before = fs::read(&state_path).unwrap();
    let before_conflicts = fx.engine_b.list_conflicts().unwrap();

    // 目标提交 seq2 是 A 写入的对端正文，标题来自同版本 item.json。
    let preview = fx
        .engine_b
        .version_article_preview(&fx.remote, &fx.head_seq2, &fx.id, NOW + 500)
        .unwrap()
        .expect("应能预览目标版本正文");
    assert_eq!(preview.content_md, THEIRS_TEXT);
    assert_eq!(preview.title.as_deref(), Some("冲突文章"));

    // 另一提交得到该版本自己的正文，说明确实按目标树读取而非读当前图库。
    let preview_head = fx
        .engine_b
        .version_article_preview(&fx.remote, &fx.head_seq3, &fx.id, NOW + 600)
        .unwrap()
        .expect("应能预览 head 版本");
    assert_eq!(preview_head.content_md, OURS_TEXT);
    assert_eq!(
        fs::read_to_string(item_dir(&fx.root_b, &fx.id).join("files/content.md")).unwrap(),
        OURS_TEXT
    );

    // 找不到该条目返回 None；非法提交哈希报明确协议错误。
    assert!(
        fx.engine_b
            .version_article_preview(&fx.remote, &fx.head_seq2, "no-such-item", NOW)
            .unwrap()
            .is_none()
    );
    assert!(
        fx.engine_b
            .version_article_preview(&fx.remote, &"0".repeat(64), &fx.id, NOW)
            .is_err()
    );

    // 纯只读：同步状态与开放冲突均不被改动。
    assert_eq!(fs::read(&state_path).unwrap(), before);
    assert_eq!(fx.engine_b.list_conflicts().unwrap(), before_conflicts);
}

// ---------------------------------------------------------------- 2. 冲突：用对方的 + 过期撤销

#[test]
fn sync_blackbox_conflict_use_theirs_updates_article_and_expires_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = setup_conflict(tmp.path());
    let id = fx.id.clone();
    let dir_b = item_dir(&fx.root_b, &id);
    let pre_rev = read_json(&dir_b.join("item.json")).unwrap()["rev"]
        .as_u64()
        .unwrap();

    let t0 = NOW + 1_000;
    let resolution = fx
        .engine_b
        .resolve_conflict(&fx.draft.id, ConflictChoice::UseTheirs, t0)
        .unwrap();
    assert_eq!(resolution.duplicate_path, None);
    assert_eq!(
        fs::read_to_string(dir_b.join("files/content.md")).unwrap(),
        THEIRS_TEXT
    );
    let item = read_json(&dir_b.join("item.json")).unwrap();
    assert_eq!(item["rev"].as_u64().unwrap(), pre_rev + 1);
    assert_eq!(item["sha256"], sha256_hex(THEIRS_TEXT.as_bytes()));
    assert_eq!(item["bytes"].as_u64().unwrap(), THEIRS_TEXT.len() as u64);
    assert_eq!(item["updated_at"], "2027-01-15T08:00:01.000Z");
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    let detail = fx.engine_b.read_conflict(&fx.draft.id).unwrap().unwrap();
    assert!(!detail.open);
    assert_eq!(detail.record.ours_text, OURS_TEXT);
    assert_eq!(detail.record.theirs_text, THEIRS_TEXT);

    // 过期后撤销返回 false 并清理撤销记录，冲突保持已解决。
    let expired_at = t0 + UNDO_WINDOW_MS + 1;
    assert!(
        !fx.engine_b
            .undo_conflict_resolution(&resolution.undo_token, expired_at)
            .unwrap()
    );
    assert!(
        !fx.engine_b
            .paths()
            .undo_path(&resolution.undo_token)
            .exists()
    );
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(dir_b.join("files/content.md")).unwrap(),
        THEIRS_TEXT
    );

    // 同步：远端收敛到对方正文，不重复冲突；对端拉取后保持一致。
    let out_b = fx.engine_b.sync_once(&fx.remote, expired_at + 100).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Uploaded { seq: 4 });
    assert!(out_b.conflicts.is_empty());
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    assert_eq!(
        tree_suffix_bytes(&fx.remote, "/files/content.md").unwrap(),
        THEIRS_TEXT.as_bytes()
    );
    let out_b2 = fx.engine_b.sync_once(&fx.remote, expired_at + 200).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::UpToDate);
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());
    let out_a = fx.engine_a.sync_once(&fx.remote, expired_at + 300).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Downloaded { seq: 4 });
    assert_eq!(
        fs::read_to_string(item_dir(&fx.root_a, &id).join("files/content.md")).unwrap(),
        THEIRS_TEXT
    );
    assert!(out_a.conflicts.is_empty());
    assert!(fx.engine_a.list_conflicts().unwrap().is_empty());

    // 本地被覆盖的版本无损：仍保存在已解决记录与远端历史提交里。
    assert_eq!(detail.record.ours_text, OURS_TEXT);
    let seq3_commit = commit_obj(&fx.remote, &fx.head_seq3);
    let seq3_tree = Tree::parse(
        &fx.remote
            .stored_key(&ObjectKey::Tree(seq3_commit.tree.clone()))
            .unwrap(),
    )
    .unwrap();
    let seq3_content = seq3_tree
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("/files/content.md"))
        .expect("seq3 树应含正文");
    assert_eq!(
        fx.remote
            .stored_key(&ObjectKey::Blob(seq3_content.sha.clone()))
            .unwrap(),
        OURS_TEXT.as_bytes()
    );
}

// ---------------------------------------------------------------- 3. 冲突：都保留 + 副本递增与撤销

#[test]
fn sync_blackbox_conflict_keep_both_duplicate_and_no_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = setup_conflict(tmp.path());
    let id = fx.id.clone();
    let dir_b = item_dir(&fx.root_b, &id);
    let pre_item = fs::read(dir_b.join("item.json")).unwrap();

    let t0 = NOW + 1_000;
    let first = fx
        .engine_b
        .resolve_conflict(&fx.draft.id, ConflictChoice::KeepBoth, t0)
        .unwrap();
    let dup_rel = first
        .duplicate_path
        .clone()
        .expect("KeepBoth 应返回副本路径");
    assert!(
        dup_rel.ends_with("/files/content (2).md"),
        "首份副本应为 content (2).md：{dup_rel}"
    );
    assert_eq!(
        fs::read(dir_b.join("files/content.md")).unwrap(),
        OURS_TEXT.as_bytes()
    );
    assert_eq!(
        fs::read(fx.root_b.join(&dup_rel)).unwrap(),
        THEIRS_TEXT.as_bytes()
    );
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());

    // 撤销：删除副本并恢复原 item.json/正文，冲突重新 open。
    assert!(
        fx.engine_b
            .undo_conflict_resolution(&first.undo_token, t0 + 3_000)
            .unwrap()
    );
    assert!(!fx.root_b.join(&dup_rel).exists());
    assert_eq!(fs::read(dir_b.join("item.json")).unwrap(), pre_item);
    assert_eq!(
        fs::read(dir_b.join("files/content.md")).unwrap(),
        OURS_TEXT.as_bytes()
    );
    assert_eq!(fx.engine_b.list_conflicts().unwrap().len(), 1);

    // 已有 content (2).md 时递增到 (3)，绝不覆盖已有文件。
    let existing_dup = dir_b.join("files/content (2).md");
    fs::write(&existing_dup, b"already-there").unwrap();
    let t1 = t0 + 4_000;
    let second = fx
        .engine_b
        .resolve_conflict(&fx.draft.id, ConflictChoice::KeepBoth, t1)
        .unwrap();
    let dup_rel2 = second
        .duplicate_path
        .clone()
        .expect("KeepBoth 应返回副本路径");
    assert!(
        dup_rel2.ends_with("/files/content (3).md"),
        "已占用时递增到 content (3).md：{dup_rel2}"
    );
    assert_eq!(fs::read(&existing_dup).unwrap(), b"already-there");
    assert_eq!(
        fs::read(fx.root_b.join(&dup_rel2)).unwrap(),
        THEIRS_TEXT.as_bytes()
    );
    assert_eq!(
        fs::read(dir_b.join("files/content.md")).unwrap(),
        OURS_TEXT.as_bytes()
    );
    let item_b = read_json(&dir_b.join("item.json")).unwrap();
    assert_eq!(item_b["updated_at"], "2027-01-15T08:00:05.000Z");

    // 同步：两边正文都在远端树；重复同步不产生新冲突。
    let out_b = fx.engine_b.sync_once(&fx.remote, t1 + 100).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Uploaded { seq: 4 });
    assert!(out_b.conflicts.is_empty());
    let tree = tree_of_head(&fx.remote);
    assert!(tree_has_path(&tree, &dup_rel2));
    assert_eq!(
        tree_suffix_bytes(&fx.remote, "/files/content.md").unwrap(),
        OURS_TEXT.as_bytes()
    );
    let out_b2 = fx.engine_b.sync_once(&fx.remote, t1 + 200).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::UpToDate);
    assert!(fx.engine_b.list_conflicts().unwrap().is_empty());

    // 对端同步后：双方库内都能找到 ours 与 theirs 两份内容（副本不丢）。
    let out_a = fx.engine_a.sync_once(&fx.remote, t1 + 300).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Downloaded { seq: 4 });
    assert!(out_a.conflicts.is_empty());
    let dir_a = item_dir(&fx.root_a, &id);
    assert_eq!(
        fs::read(dir_a.join("files/content.md")).unwrap(),
        OURS_TEXT.as_bytes()
    );
    assert_eq!(
        fs::read(dir_a.join("files/content (3).md")).unwrap(),
        THEIRS_TEXT.as_bytes()
    );
    assert_eq!(
        fs::read(dir_a.join("files/content (2).md")).unwrap(),
        b"already-there"
    );
    for dir in [&dir_a, &dir_b] {
        assert_eq!(
            fs::read(dir.join("files/content.md")).unwrap(),
            OURS_TEXT.as_bytes(),
            "ours 应在 content.md"
        );
        assert_eq!(
            fs::read(dir.join("files/content (3).md")).unwrap(),
            THEIRS_TEXT.as_bytes(),
            "theirs 应在副本中"
        );
    }
    assert!(fx.engine_a.list_conflicts().unwrap().is_empty());
}

// ---------------------------------------------------------------- 4. 视频释放 ≠ 云端删除 + 按需下载 + 隐私

#[test]
fn sync_blackbox_video_release_on_demand_and_privacy() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let root_c = tmp.path().join("c");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let config_c = tmp.path().join("config_c");
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "封面图.png", [9, 8, 7, 255])
    };
    let video_bytes = add_video_refs(&root_a, &id, "files/videos/v1.mp4", b"fake-video-bytes");
    let video_sha = sha256_hex(&video_bytes);
    let dir_rel = item_dir(&root_a, &id)
        .strip_prefix(&root_a)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let video_rel = format!("{dir_rel}/files/videos/v1.mp4");
    let poster_rel = format!("{dir_rel}/files/videos/v1.jpg");

    // 本机私有/派生文件与设备本地字段：绝不进入上传清单。
    let meta = root_a.join(".fullfold");
    fs::create_dir_all(meta.join("cache/thumbs")).unwrap();
    fs::write(meta.join("bridge.json"), b"SECRET_BRIDGE_MARKER").unwrap();
    fs::write(meta.join("index.db"), b"SECRET_INDEX_MARKER").unwrap();
    fs::write(meta.join("cache/thumbs/x.jpg"), b"SECRET_THUMB_MARKER").unwrap();
    fs::write(
        dir_rel_abs(&root_a, &dir_rel).join("files/.download.lock"),
        b"SECRET_LOCK_MARKER",
    )
    .unwrap();
    {
        let path = item_dir(&root_a, &id).join("item.json");
        let mut value = read_json(&path).unwrap();
        value.as_object_mut().unwrap().insert(
            "source_path".to_string(),
            serde_json::json!("C:/Users/alice/SECRET_SOURCE_PATH_MARKER"),
        );
        write_json(&path, &value);
    }

    // A 打开「同步视频」上传视频原文件。
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.set_options(true, false, true).unwrap();
    let out_a = engine_a.sync_once(&remote, NOW).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(
        remote
            .stored_key(&ObjectKey::Blob(video_sha.clone()))
            .is_some()
    );
    let tree = tree_of_head(&remote);
    assert!(tree_has_path(&tree, &video_rel));
    assert!(tree_has_path(&tree, &poster_rel));

    // 隐私零泄漏：键名与对象内容都不含私有/本地状态。
    for (key, value) in remote.stored_objects() {
        let text = String::from_utf8_lossy(&value).to_string();
        let haystack = format!("{key}\n{text}");
        for bad in [
            ".fullfold",
            "bridge.json",
            "index.db",
            "thumbs",
            ".download.lock",
            "SECRET_",
            "alice",
        ] {
            assert!(
                !haystack.contains(bad),
                "远端对象泄漏 {bad}：key={key} content={text:?}"
            );
        }
    }

    // 释放本地视频（删文件、清 file 槽位，保留 content_sha256/content_bytes 与封面）。
    engine_a.set_options(true, false, false).unwrap();
    release_video(&root_a, &id, "files/videos/v1.mp4");
    assert!(!item_dir(&root_a, &id).join("files/videos/v1.mp4").exists());
    let out_a2 = engine_a.sync_once(&remote, NOW + 100).unwrap();
    assert!(
        matches!(
            out_a2.status,
            SyncOutcomeStatus::UpToDate | SyncOutcomeStatus::Downloaded { .. }
        ),
        "释放只影响本地，状态={:?}",
        out_a2.status
    );
    // 远端视频对象仍在、树仍含视频、条目与封面完好。
    assert!(
        remote
            .stored_key(&ObjectKey::Blob(video_sha.clone()))
            .is_some()
    );
    let tree = tree_of_head(&remote);
    assert!(tree_has_path(&tree, &video_rel));
    assert!(tree_has_path(&tree, &poster_rel));
    let item_a = read_json(&item_dir(&root_a, &id).join("item.json")).unwrap();
    assert_eq!(
        item_a["videos"][0]["content_sha256"].as_str().unwrap(),
        video_sha.as_str()
    );
    assert_eq!(
        item_a["videos"][0]["content_bytes"].as_u64().unwrap(),
        video_bytes.len() as u64
    );
    assert!(item_dir(&root_a, &id).join("files/videos/v1.jpg").is_file());

    // 新设备 B 默认关闭「同步视频」：自动同步拿到条目与封面但不下载视频。
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    let out_b = engine_b.sync_once(&remote, NOW + 200).unwrap();
    assert_eq!(out_b.status, SyncOutcomeStatus::Downloaded { seq: 1 });
    let dir_b = item_dir(&root_b, &id);
    assert!(dir_b.join("files/videos/v1.jpg").is_file());
    assert!(!dir_b.join("files/videos/v1.mp4").is_file());
    assert_eq!(
        read_json(&dir_b.join("item.json")).unwrap()["videos"][0]["content_sha256"]
            .as_str()
            .unwrap(),
        video_sha.as_str()
    );

    // B 按需下载：成功落盘、哈希匹配，只更新设备本地槽位，不推进 rev/updated_at。
    let b_item_pre = read_json(&dir_b.join("item.json")).unwrap();
    let pre_rev = b_item_pre["rev"].as_u64();
    let pre_updated = b_item_pre["updated_at"].clone();
    let downloaded = engine_b
        .download_video_on_demand(&remote, &id, NOW + 300)
        .unwrap()
        .expect("远端有对象时应下载成功");
    assert_eq!(downloaded, dir_b.join("files/videos/v1.mp4"));
    assert_eq!(sha256_hex(&fs::read(&downloaded).unwrap()), video_sha);
    let b_item_after = read_json(&dir_b.join("item.json")).unwrap();
    assert_eq!(b_item_after["rev"].as_u64(), pre_rev);
    assert_eq!(b_item_after["updated_at"], pre_updated);
    assert_eq!(b_item_after["video_file"], "files/videos/v1.mp4");
    assert_eq!(b_item_after["videos"][0]["file"], "files/videos/v1.mp4");
    assert_eq!(
        b_item_after["videos"][0]["content_sha256"]
            .as_str()
            .unwrap(),
        video_sha.as_str()
    );
    assert_eq!(
        b_item_after["videos"][0]["content_bytes"].as_u64().unwrap(),
        video_bytes.len() as u64
    );

    // 已存在且哈希匹配：直接返回路径，不再请求远端。
    let gets_before = remote.get_object_calls();
    let again = engine_b
        .download_video_on_demand(&remote, &id, NOW + 400)
        .unwrap()
        .expect("应直接命中本地文件");
    assert_eq!(again, downloaded);
    assert_eq!(remote.get_object_calls(), gets_before);

    // 关闭同步视频时自动同步仍不下载；按需写入的设备本地槽位不污染共享树。
    let put_before = remote.put_head_calls();
    let out_b2 = engine_b.sync_once(&remote, NOW + 500).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::UpToDate);
    assert_eq!(remote.put_head_calls(), put_before);
    assert_no_sync_state_in_library(&root_b);

    // 新设备 C：远端内容对象缺失时返回 Ok(None)，不报错、不写文件。
    clone_library_shell(&root_a, &root_c);
    let engine_c = engine(&root_c, &config_c, "C");
    engine_c.sync_once(&remote, NOW + 600).unwrap();
    let dir_c = item_dir(&root_c, &id);
    assert!(!dir_c.join("files/videos/v1.mp4").is_file());
    remote
        .delete_object(&ObjectKey::Blob(video_sha.clone()))
        .unwrap();
    let c_item_before = fs::read(dir_c.join("item.json")).unwrap();
    let missing = engine_c
        .download_video_on_demand(&remote, &id, NOW + 700)
        .unwrap();
    assert!(missing.is_none(), "远端对象缺失应返回 Ok(None)");
    assert!(!dir_c.join("files/videos/v1.mp4").exists());
    assert_eq!(fs::read(dir_c.join("item.json")).unwrap(), c_item_before);
    let mut leftover = Vec::new();
    walk_files(&root_c, &root_c, &mut leftover);
    for rel in &leftover {
        let text = rel.to_string_lossy().to_string();
        assert!(
            !text.contains("sync-") && !text.contains(".part"),
            "残留临时文件：{text}"
        );
    }
}

fn dir_rel_abs(root: &Path, dir_rel: &str) -> PathBuf {
    dir_rel
        .split('/')
        .fold(root.to_path_buf(), |acc, part| acc.join(part))
}

// ---------------------------------------------------------------- 5. 按需下载分块视频与缺块失败

#[test]
fn sync_blackbox_on_demand_chunked_video_and_missing_chunk() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_c = tmp.path().join("c");
    let root_d = tmp.path().join("d");
    let config_a = tmp.path().join("config_a");
    let config_c = tmp.path().join("config_c");
    let config_d = tmp.path().join("config_d");
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "封面.png", [2, 3, 4, 255])
    };
    let big_size = CHUNK_THRESHOLD_BYTES + 1024 * 1024;
    let mut big_video = Vec::with_capacity(big_size as usize);
    for index in 0..big_size {
        big_video.push((index % 251) as u8);
    }
    add_video_refs(&root_a, &id, "files/videos/v1.mp4", &big_video);
    let video_sha = sha256_hex(&big_video);
    let dir_rel = item_dir(&root_a, &id)
        .strip_prefix(&root_a)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let video_rel = format!("{dir_rel}/files/videos/v1.mp4");

    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.set_options(true, false, true).unwrap();
    let out_a = engine_a.sync_once(&remote, NOW).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert!(
        remote
            .stored_key(&ObjectKey::Blob(video_sha.clone()))
            .is_none(),
        "大视频应走分块清单而非 Blob"
    );
    let index_bytes = remote
        .stored_key(&ObjectKey::FileIndex(video_sha.clone()))
        .expect("应上传 FileIndex");
    let index = FileIndex::parse(&index_bytes).unwrap();
    assert_eq!(index.sha256, video_sha);
    assert_eq!(index.size, big_size);
    assert_eq!(index.chunks.len(), 5);

    // C 默认关视频：同步不下载；按需下载走 i/<sha> + c/<sha> 成功。
    clone_library_shell(&root_a, &root_c);
    let engine_c = engine(&root_c, &config_c, "C");
    engine_c.sync_once(&remote, NOW + 100).unwrap();
    let dir_c = item_dir(&root_c, &id);
    assert!(!dir_c.join("files/videos/v1.mp4").is_file());
    let downloaded = engine_c
        .download_video_on_demand(&remote, &id, NOW + 200)
        .unwrap()
        .expect("分块视频应下载成功");
    assert_eq!(downloaded, dir_c.join("files/videos/v1.mp4"));
    let scanned = scan_file(&downloaded).unwrap();
    assert_eq!(scanned.size, big_size);
    assert_eq!(scanned.sha256, video_sha);
    let item_c = read_json(&dir_c.join("item.json")).unwrap();
    assert_eq!(item_c["videos"][0]["file"], "files/videos/v1.mp4");
    assert_eq!(item_c["video_file"], "files/videos/v1.mp4");
    let tree = tree_of_head(&remote);
    assert!(tree_has_path(&tree, &video_rel));

    // D：删掉一个分块后按需下载返回 Ok(None)，不写半成品文件。
    clone_library_shell(&root_a, &root_d);
    let engine_d = engine(&root_d, &config_d, "D");
    engine_d.sync_once(&remote, NOW + 300).unwrap();
    remote
        .delete_object(&ObjectKey::Chunk(index.chunks[1].sha.clone()))
        .unwrap();
    let dir_d = item_dir(&root_d, &id);
    let d_item_before = fs::read(dir_d.join("item.json")).unwrap();
    let missing = engine_d
        .download_video_on_demand(&remote, &id, NOW + 400)
        .unwrap();
    assert!(missing.is_none(), "缺块应返回 Ok(None)");
    assert!(!dir_d.join("files/videos/v1.mp4").exists());
    assert_eq!(fs::read(dir_d.join("item.json")).unwrap(), d_item_before);
}

// ---------------------------------------------------------------- 6. 删除防复活 + 配额硬顶

#[test]
fn sync_blackbox_delete_anti_resurrection_and_quota_hard_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let root_c = tmp.path().join("c");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let config_c = tmp.path().join("config_c");
    let remote = MemoryRemote::new();
    let (id_del, id_mod) = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id_del = import_png(&backend, "del.png", [1, 2, 3, 255]);
        let id_mod = import_png(&backend, "mod.png", [4, 5, 6, 255]);
        (id_del, id_mod)
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, NOW).unwrap();
    clone_library_shell(&root_a, &root_b);
    clone_library_shell(&root_a, &root_c);
    let engine_b = engine(&root_b, &config_b, "B");
    let engine_c = engine(&root_c, &config_c, "C");
    engine_b.sync_once(&remote, NOW + 100).unwrap();
    engine_c.sync_once(&remote, NOW + 200).unwrap();

    // A 删除两个条目并同步；B 未改，C 离线改了 id_mod。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend.trash(&[id_del.clone(), id_mod.clone()]).unwrap();
    }
    let out_a = engine_a.sync_once(&remote, NOW + 300).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 2 });
    {
        let backend = Fullfold::open(&root_c).unwrap();
        backend
            .patch(
                &id_mod,
                &Patch {
                    note: Some("C 离线修改".into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }

    // B 未改：两个条目都删除且不复活；再次同步仍保持删除。
    let out_b = engine_b.sync_once(&remote, NOW + 400).unwrap();
    assert!(matches!(
        out_b.status,
        SyncOutcomeStatus::Downloaded { .. } | SyncOutcomeStatus::Merged { .. }
    ));
    assert!(!has_item_dir(&root_b, &id_del), "B 未改，id_del 不应复活");
    assert!(!has_item_dir(&root_b, &id_mod), "B 未改，id_mod 应跟随删除");
    let out_b2 = engine_b.sync_once(&remote, NOW + 500).unwrap();
    assert!(!has_item_dir(&root_b, &id_del));
    assert!(!has_item_dir(&root_b, &id_mod));
    let _ = out_b2;

    // C 改过 id_mod：改方胜，保留条目；id_del 未改仍删除。
    let out_c = engine_c.sync_once(&remote, NOW + 600).unwrap();
    let seq_c = remote.head().unwrap().head.seq;
    assert_eq!(out_c.status, SyncOutcomeStatus::Merged { seq: seq_c });
    assert!(has_item_dir(&root_c, &id_mod), "改方胜应保留修改过的条目");
    assert!(!has_item_dir(&root_c, &id_del));
    let item_c = Fullfold::open(&root_c).unwrap().item(&id_mod).unwrap();
    assert_eq!(item_c.note, "C 离线修改");

    // B 再同步：收到被 C 救回的 id_mod，id_del 仍保持删除不复活。
    let out_b3 = engine_b.sync_once(&remote, NOW + 700).unwrap();
    assert_eq!(out_b3.status, SyncOutcomeStatus::Downloaded { seq: seq_c });
    assert!(has_item_dir(&root_b, &id_mod));
    assert!(!has_item_dir(&root_b, &id_del));
    assert_eq!(
        Fullfold::open(&root_b).unwrap().item(&id_mod).unwrap().note,
        "C 离线修改"
    );

    // 配额硬顶：本地读写正常，sync 报空间已满并记录 last_error；配额解除后自愈。
    let quota_remote = MemoryRemote::new();
    quota_remote.set_quota_bytes(Some(8));
    let id_new = {
        let backend = Fullfold::open(&root_a).unwrap();
        import_png(&backend, "new.png", [7, 8, 9, 255])
    };
    let error = engine_a.sync_once(&quota_remote, NOW + 800).unwrap_err();
    assert!(
        error.human_message().contains("空间已满"),
        "人话应含空间已满：{}",
        error.human_message()
    );
    let state = engine_a.load_state().unwrap();
    assert!(
        state
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("空间已满"),
        "last_error={:?}",
        state.last_error
    );
    // 配额满时本地读写仍正常。
    {
        let backend = Fullfold::open(&root_a).unwrap();
        backend
            .patch(
                &id_new,
                &Patch {
                    note: Some("配额满也能本地编辑".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(backend.item(&id_new).unwrap().note, "配额满也能本地编辑");
    }
    quota_remote.set_quota_bytes(None);
    let out = engine_a.sync_once(&quota_remote, NOW + 900).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let state = engine_a.load_state().unwrap();
    assert_eq!(state.last_error, None);
}

// ---------------------------------------------------------------- 7. 错误人话、退避与远端自愈

#[test]
fn sync_blackbox_human_messages_backoff_and_remote_self_heal() {
    let auth = RemoteError::new(RemoteErrorKind::Auth);
    assert!(auth.human_message_for(SyncBackend::S3).contains("密钥"));
    assert!(
        auth.human_message_for(SyncBackend::WebDav)
            .contains("认证失败")
    );
    let bucket = RemoteError::new(RemoteErrorKind::BucketNotFound);
    assert!(bucket.human_message_for(SyncBackend::S3).contains("存储桶"));
    let perm = RemoteError::new(RemoteErrorKind::Permission);
    assert!(perm.human_message_for(SyncBackend::S3).contains("无法写入"));
    assert!(
        perm.human_message_for(SyncBackend::WebDav)
            .contains("没有写入权限")
    );
    let network = RemoteError::new(RemoteErrorKind::Network);
    assert!(
        network
            .human_message_for(SyncBackend::S3)
            .contains("网络不通")
    );
    assert!(
        network
            .human_message_for(SyncBackend::WebDav)
            .contains("地址不可达")
    );
    let limited = RemoteError::new(RemoteErrorKind::RateLimited {
        retry_after: Some(Duration::from_secs(13)),
    });
    assert!(limited.human_message_for(SyncBackend::S3).contains("13 秒"));
    assert!(
        limited
            .human_message_for(SyncBackend::WebDav)
            .contains("请求过于频繁")
    );
    let quota = RemoteError::new(RemoteErrorKind::QuotaExceeded);
    assert!(
        quota
            .human_message_for(SyncBackend::S3)
            .contains("空间已满")
    );
    assert!(
        quota
            .human_message_for(SyncBackend::WebDav)
            .contains("空间已满")
    );

    // BackoffPolicy 尊重 Retry-After 下界（任意抖动种子均不低于服务端建议）。
    let policy = BackoffPolicy {
        base_ms: 100,
        max_ms: 1_000,
        factor: 2.0,
        jitter_fraction: 0.2,
    };
    let limited_error = SyncError::Remote(limited.clone());
    for seed in 0..16u64 {
        assert!(
            policy.next_delay(0, Some(&limited_error), seed) >= Duration::from_secs(13),
            "seed={seed}"
        );
    }

    // 远端连续失败：每类错误都给出人话并写入 last_error。
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("a");
    let config = tmp.path().join("config_a");
    let remote = MemoryRemote::new();
    {
        let backend = Fullfold::open(&root).unwrap();
        import_png(&backend, "one.png", [1, 5, 9, 255]);
    }
    let engine = engine(&root, &config, "A");

    remote.fail_next(RemoteError::new(RemoteErrorKind::Auth));
    let error = engine.sync_once(&remote, NOW).unwrap_err();
    assert!(
        error.human_message().contains("密钥"),
        "{}",
        error.human_message()
    );
    let state = engine.load_state().unwrap();
    assert!(state.last_error.as_deref().unwrap_or("").contains("密钥"));
    assert!(state.baseline_commit.is_none());

    remote.fail_next(RemoteError::new(RemoteErrorKind::Network));
    let error = engine.sync_once(&remote, NOW + 100).unwrap_err();
    assert!(error.human_message().contains("网络不通"));
    let state = engine.load_state().unwrap();
    assert!(
        state
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("网络不通")
    );

    remote.set_rate_limit(1, Some(Duration::from_secs(9)));
    let error = engine.sync_once(&remote, NOW + 200).unwrap_err();
    assert!(error.retryable());
    match &error {
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::RateLimited { retry_after },
        }) => assert_eq!(*retry_after, Some(Duration::from_secs(9))),
        other => panic!("应为限流错误：{other:?}"),
    }
    assert!(error.human_message().contains("限流"));
    assert!(BackoffPolicy::default().next_delay(0, Some(&error), 7) >= Duration::from_secs(9));
    let state = engine.load_state().unwrap();
    assert!(state.last_error.as_deref().unwrap_or("").contains("限流"));

    remote.set_quota_bytes(Some(4));
    let error = engine.sync_once(&remote, NOW + 300).unwrap_err();
    assert!(error.human_message().contains("空间已满"));
    let state = engine.load_state().unwrap();
    assert!(
        state
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("空间已满")
    );

    // 换正常 remote 后自愈：上次错误清空并成功上传。
    let fresh = MemoryRemote::new();
    let out = engine.sync_once(&fresh, NOW + 400).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    let state = engine.load_state().unwrap();
    assert_eq!(state.last_error, None);
    assert!(state.baseline_commit.is_some());
}

// ---------------------------------------------------------------- 8. 库外状态隔离

#[test]
fn sync_blackbox_state_isolated_outside_library() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        let id = capture_article(&backend, "隔离文章", BASE_TEXT);
        import_png(&backend, "pic.png", [8, 8, 8, 255]);
        id
    };
    let engine_a = engine(&root_a, &config_a, "A");
    engine_a.sync_once(&remote, NOW).unwrap();
    clone_library_shell(&root_a, &root_b);
    let engine_b = engine(&root_b, &config_b, "B");
    engine_b.sync_once(&remote, NOW + 100).unwrap();

    // 制造冲突、解决并保留撤销记录，确认这些状态全部只写在 config_dir。
    edit_article(&root_a, &id, THEIRS_TEXT, A_UPDATED, 3);
    edit_article(&root_b, &id, OURS_TEXT, B_UPDATED, 3);
    engine_a.sync_once(&remote, NOW + 200).unwrap();
    let out_b = engine_b.sync_once(&remote, NOW + 300).unwrap();
    assert_eq!(out_b.conflicts.len(), 1);
    let draft = &out_b.conflicts[0];
    let resolution = engine_b
        .resolve_conflict(&draft.id, ConflictChoice::KeepBoth, NOW + 400)
        .unwrap();

    // 库外状态确实存在。
    assert!(
        config_b
            .join("sync/libraries")
            .read_dir()
            .unwrap()
            .flatten()
            .any(|entry| entry.path().is_dir())
    );
    assert!(engine_b.paths().undo_path(&resolution.undo_token).is_file());
    assert!(engine_b.paths().resolved_conflict_path(&draft.id).is_file());

    // 扫描图库目录：除 Truth 外没有新增同步状态/冲突/历史/暂存文件。
    assert_no_sync_state_in_library(&root_a);
    assert_no_sync_state_in_library(&root_b);

    // 两次同步后也不能在库内冒出任何状态文件。
    engine_b.sync_once(&remote, NOW + 500).unwrap();
    engine_a.sync_once(&remote, NOW + 600).unwrap();
    assert_no_sync_state_in_library(&root_a);
    assert_no_sync_state_in_library(&root_b);
    let mut roots = BTreeSet::new();
    let mut files = Vec::new();
    walk_files(&root_b, &root_b, &mut files);
    for rel in files {
        roots.insert(rel.to_string_lossy().replace('\\', "/"));
    }
    assert!(roots.iter().all(|rel| !rel.contains("conflict")));
}

// ---------------------------------------------------------------- 9. 按需下载：正文哈希不得冒充视频

#[test]
fn sync_blackbox_on_demand_article_never_uses_content_hash_as_video() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("a");
    let config = tmp.path().join("config_a");
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root).unwrap();
        capture_article(&backend, "普通文章", BASE_TEXT)
    };
    let dir = item_dir(&root, &id);
    let content_sha = sha256_hex(BASE_TEXT.as_bytes());
    let original_video = b"legit-legacy-video-bytes".to_vec();
    fs::write(dir.join("files/original.mp4"), &original_video).unwrap();
    let item_path = dir.join("item.json");
    let mut value = read_json(&item_path).unwrap();
    assert_eq!(value["sha256"], serde_json::json!(content_sha));
    let object = value.as_object_mut().unwrap();
    object.insert(
        "video_file".into(),
        serde_json::json!("files/original.mp4"),
    );
    object.remove("videos");
    write_json(&item_path, &value);
    let item_before = fs::read(&item_path).unwrap();

    let engine = engine(&root, &config, "A");
    let out = engine.sync_once(&remote, NOW).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    // 远端该 blob 键正是 article 顶层 sha256，内容却是 Markdown 正文。
    assert_eq!(
        remote
            .stored_key(&ObjectKey::Blob(content_sha.clone()))
            .expect("远端应已上传正文对象"),
        BASE_TEXT.as_bytes()
    );

    let result = engine
        .download_video_on_demand(&remote, &id, NOW + 100)
        .unwrap();
    assert!(result.is_none(), "article 不得拿正文哈希当视频身份");
    assert_eq!(
        fs::read(dir.join("files/original.mp4")).unwrap(),
        original_video,
        "已有视频文件不得被正文覆盖"
    );
    assert_eq!(
        fs::read(&item_path).unwrap(),
        item_before,
        "找不到视频内容身份时不得改写 item.json"
    );
    let mut leftovers = Vec::new();
    walk_files(&root, &root, &mut leftovers);
    for rel in &leftovers {
        let text = rel.to_string_lossy().to_string();
        assert!(
            !text.contains("sync-") && !text.contains(".part"),
            "残留临时文件：{text}"
        );
    }
}

#[test]
fn sync_blackbox_on_demand_legacy_video_single_slot_succeeds() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("v");
    let config = tmp.path().join("config_v");
    let remote = MemoryRemote::new();
    let id = {
        let backend = Fullfold::open(&root).unwrap();
        import_png(&backend, "seed.png", [3, 3, 3, 255])
    };
    let dir = item_dir(&root, &id);
    let video_bytes = b"legacy-single-slot-video-bytes".to_vec();
    let video_sha = sha256_hex(&video_bytes);
    fs::write(dir.join("files/original.mp4"), &video_bytes).unwrap();
    let item_path = dir.join("item.json");
    let mut value = read_json(&item_path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert("kind".into(), serde_json::json!("video"));
    object.insert(
        "video_file".into(),
        serde_json::json!("files/original.mp4"),
    );
    object.insert("sha256".into(), serde_json::json!(video_sha));
    object.insert("bytes".into(), serde_json::json!(video_bytes.len() as u64));
    object.remove("videos");
    write_json(&item_path, &value);

    let engine = engine(&root, &config, "V");
    engine.set_options(true, false, true).unwrap();
    let out = engine.sync_once(&remote, NOW).unwrap();
    assert_eq!(out.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert_eq!(
        remote
            .stored_key(&ObjectKey::Blob(video_sha.clone()))
            .expect("旧单槽视频应上传为 blob"),
        video_bytes
    );

    // 本地视频缺失后按需下载：kind=video 且无 videos[] 的旧单槽词条允许顶层 sha256 回退。
    fs::remove_file(dir.join("files/original.mp4")).unwrap();
    let downloaded = engine
        .download_video_on_demand(&remote, &id, NOW + 100)
        .unwrap()
        .expect("legacy kind=video 单槽条目应下载成功");
    assert_eq!(downloaded, dir.join("files/original.mp4"));
    assert_eq!(fs::read(&downloaded).unwrap(), video_bytes);
    let item_after = read_json(&item_path).unwrap();
    assert_eq!(item_after["video_file"], "files/original.mp4");
    assert!(item_after.get("videos").is_none());
}
