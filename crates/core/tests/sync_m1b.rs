//! M1b 同步数据层集成回归：快照脱敏、视频开关、三方合并、正文合并、
//! 落盘应用与库外状态/首次备份。所有库与配置目录都在 `tempfile` 临时目录中。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::sync::*;
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
    ImportSource, Patch,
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

fn sha(bytes: &[u8]) -> String {
    sha256_hex(bytes)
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
            url: format!("https://example.com/{}", title),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: Some("摘要".to_string()),
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!(
                "<html><body><h1>{title}</h1><p>正文</p></body></html>"
            ),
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

fn rel_item_dir(root: &Path, id: &str) -> String {
    let dir = item_dir(root, id);
    let rel = dir.strip_prefix(root).unwrap();
    rel.to_string_lossy().replace('\\', "/")
}

fn read_json(path: &Path) -> serde_json::Result<serde_json::Value> {
    serde_json::from_slice(&fs::read(path).expect("读取 JSON 文件"))
}

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap().flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_all(&from, &to);
        } else {
            fs::copy(&from, &to).unwrap();
        }
    }
}

fn snapshot(root: &Path, sync_videos: bool, tombstones: Vec<ItemTombstone>) -> Snapshot {
    Snapshot::from_library(
        root,
        &SnapshotOptions {
            scope: fullfold_core::sync::SyncScope {
                videos: sync_videos,
                ..Default::default()
            },
            tombstones,
        },
    )
    .unwrap()
}

fn tree_paths(snap: &Snapshot) -> Vec<&str> {
    snap.tree.entries.iter().map(|e| e.path.as_str()).collect()
}

fn all_relative_paths(root: &Path) -> BTreeSet<String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().unwrap().is_dir();
            if let Ok(rel) = path.strip_prefix(root) {
                out.insert(format!(
                    "{}{}",
                    rel.to_string_lossy().replace('\\', "/"),
                    if is_dir { "/" } else { "" }
                ));
            }
            if is_dir {
                walk(root, &path, out);
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(root, root, &mut out);
    out
}

fn set_item_meta(root: &Path, id: &str, updated_at: &str, rev: u64) {
    let path = item_dir(root, id).join("item.json");
    let mut value = read_json(&path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert("updated_at".into(), serde_json::json!(updated_at));
    object.insert("rev".into(), serde_json::json!(rev));
    write_json(&path, &value);
}

fn edit_library(root: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = root.join(".fullfold/library.json");
    let mut value = read_json(&path).unwrap();
    edit(&mut value);
    write_json(&path, &value);
}

fn highlight(id: &str, note: &str) -> Highlight {
    Highlight {
        id: id.to_string(),
        start: 0,
        end: 4,
        quote: "quote".to_string(),
        color: "yellow".to_string(),
        note: note.to_string(),
        created_at: 1_767_225_600_000,
        ..Default::default()
    }
}

fn add_video_refs(root: &Path, id: &str, video_rel: &str) {
    let dir = item_dir(root, id);
    let poster_rel = "files/videos/v1.jpg";
    let poster = dir.join(poster_rel);
    fs::create_dir_all(poster.parent().unwrap()).unwrap();
    fs::write(&poster, b"poster-bytes").unwrap();
    let video_path = dir.join(video_rel);
    fs::create_dir_all(video_path.parent().unwrap()).unwrap();
    fs::write(&video_path, b"fake-video-bytes").unwrap();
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
            "is_gif": false
        }]),
    );
    write_json(&path, &value);
}

// ---------------------------------------------------------------- 1. 快照脱敏与确定性

#[test]
fn sync_snapshot_only_contains_truth_and_strips_device_local_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let id = import_png(&backend, "photo.png", [10, 20, 30, 255]);
    backend
        .patch(
            &id,
            &Patch {
                source_path: Some("/Users/alice/private/secret.png".to_string()),
                tags: Some(vec!["旅行".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();
    drop(backend);

    // 注入设备本地/派生字段与视频原文件。
    add_video_refs(&root, &id, "files/videos/v1.mp4");
    let dir = item_dir(&root, &id);
    let item_path = dir.join("item.json");
    let mut value = read_json(&item_path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert(
        "quiet_doc".into(),
        serde_json::json!({"library": "doc", "path": "note.md"}),
    );
    object.insert("palette".into(), serde_json::json!(["#112233"]));
    object.insert("palette_version".into(), serde_json::json!(2));
    write_json(&item_path, &value);

    // 制造各种派生/本地/秘密文件。
    fs::create_dir_all(root.join(".fullfold/cache/thumbs")).unwrap();
    fs::write(root.join(".fullfold/cache/thumbs/x.jpg"), b"thumb").unwrap();
    fs::write(root.join(".fullfold/bridge.json"), b"{\"token\":\"secret\"}").unwrap();
    fs::write(root.join(".fullfold/external-tags.json"), b"{}").unwrap();
    fs::write(root.join(".fullfold/index.db-wal"), b"wal").unwrap();
    fs::create_dir_all(root.join("cache/thumbs")).unwrap();
    fs::write(root.join("cache/thumbs/y.jpg"), b"thumb").unwrap();
    fs::create_dir_all(root.join("staging/cap_x")).unwrap();
    fs::write(root.join("staging/cap_x/item.json"), b"{}").unwrap();
    fs::write(root.join("bridge.json"), b"{\"token\":\"secret\"}").unwrap();
    fs::write(root.join("index.db"), b"db").unwrap();
    fs::write(root.join(".DS_Store"), b"junk").unwrap();
    fs::create_dir_all(dir.join("files")).unwrap();
    fs::write(dir.join("files/.download.lock"), b"token").unwrap();
    fs::write(dir.join("files/pending.part"), b"part").unwrap();

    let snap = snapshot(&root, false, Vec::new());
    let dir_rel = rel_item_dir(&root, &id);
    let video_rel = format!("{dir_rel}/files/videos/v1.mp4");

    // 只收录 Truth：排除 .fullfold / bridge.json / index.db* / cache / staging / 锁与残片。
    let paths = tree_paths(&snap);
    for path in &paths {
        assert!(!path.starts_with(".fullfold"), "不应收录 {path}");
        assert!(!path.contains(".fullfold"), "不应收录 {path}");
        assert!(!path.contains(".tuxia"), "不应收录 {path}");
        assert_ne!(*path, "bridge.json");
        assert!(!path.contains("index.db"), "不应收录 {path}");
        assert!(!path.starts_with("cache/"), "不应收录 {path}");
        assert!(!path.starts_with("staging/"), "不应收录 {path}");
        assert!(!path.ends_with(".download.lock"), "不应收录 {path}");
        assert!(!path.ends_with(".part"), "不应收录 {path}");
        assert!(!path.ends_with(".tmp"), "不应收录 {path}");
    }
    assert!(paths.contains(&"meta/library.json"));
    assert!(paths.contains(&"meta/tombstones.json"));

    // 条目脱敏：剥离设备本地与派生字段，字节内不出现本机绝对路径。
    let item = snap.items.get(&id).expect("应包含条目");
    assert_eq!(item.path, format!("{dir_rel}/item.json"));
    let json_text = serde_json::to_string(&item.json).unwrap();
    for forbidden in [
        "source_path",
        "quiet_doc",
        "video_file",
        "palette",
        "palette_version",
        "secret.png",
        "/Users/alice",
    ] {
        assert!(!json_text.contains(forbidden), "条目共享文档泄露 {forbidden}");
        assert!(
            !item.json_bytes.windows(forbidden.len()).any(|w| w == forbidden.as_bytes()),
            "条目字节泄露 {forbidden}"
        );
    }
    assert!(item.json.get("videos").unwrap()[0].get("file").is_none());
    assert_eq!(item.json["tags"], serde_json::json!(["旅行"]));
    assert_eq!(item.json["videos"][0]["poster"], "files/videos/v1.jpg");

    let entry = snap
        .tree
        .entries
        .iter()
        .find(|e| e.path == item.path)
        .expect("树应含条目");
    assert_eq!(entry.sha, item.json_sha);
    assert_eq!(entry.size, item.json_bytes.len() as u64);
    assert_eq!(sha(&item.json_bytes), item.json_sha);

    // 视频原文件被排除，封面仍同步。
    assert!(!snap.assets.contains_key(&video_rel));
    assert!(snap.excluded_video_paths.contains(&video_rel));
    assert!(snap.assets.contains_key(&format!("{dir_rel}/files/videos/v1.jpg")));

    // 库元数据去掉本机专属字段。
    let inner = snap.library.json["library"].as_object().unwrap();
    assert!(inner.get("revision").is_none());
    assert!(inner.get("pending_folder_cleanup").is_none());
    assert!(inner.get("id").is_some());
    assert!(inner.get("folders").is_some());
    assert_eq!(sha(&snap.library.bytes), snap.library.sha);

    // 确定性：重复扫描字节级一致。
    let again = snapshot(&root, false, Vec::new());
    assert_eq!(snap.tree_sha, again.tree_sha);
    assert_eq!(snap, again);
    assert_eq!(snap.tree.sha(), snap.tree_sha);
}

// ---------------------------------------------------------------- 2. 视频开关

#[test]
fn sync_video_toggle_controls_original_but_keeps_cover_and_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let id = import_png(&backend, "clip.png", [1, 2, 3, 255]);
    drop(backend);
    add_video_refs(&root, &id, "files/original.mp4");
    let dir_rel = rel_item_dir(&root, &id);
    let video_rel = format!("{dir_rel}/files/original.mp4");
    let cover_rel = format!("{dir_rel}/files/videos/v1.jpg");
    let video_bytes = fs::read(root.join(&video_rel)).unwrap();

    let off = snapshot(&root, false, Vec::new());
    assert!(!off.assets.contains_key(&video_rel));
    assert!(off.excluded_video_paths.contains(&video_rel));
    assert!(off.assets.contains_key(&cover_rel), "封面必须同步");
    assert!(off.items.contains_key(&id), "条目元数据必须同步");

    let on = snapshot(&root, true, Vec::new());
    let entry = on.assets.get(&video_rel).expect("开启后视频原文件应进入树");
    assert_eq!(entry.sha, sha(&video_bytes));
    assert_eq!(entry.size, video_bytes.len() as u64);
    assert!(!entry.chunked);
    assert!(on.excluded_video_paths.is_empty());
    assert!(tree_paths(&on).contains(&video_rel.as_str()));
}

// ---------------------------------------------------------------- 3. 三方合并

#[test]
fn sync_merge_assets_items_library_and_tombstones_three_way() {
    let tmp = tempfile::tempdir().unwrap();
    let base_root = tmp.path().join("base");
    let ids;
    let folders;
    {
        let backend = Fullfold::open(&base_root).unwrap();
        let f_work = backend.create_folder("工作", None).unwrap();
        let f_life = backend.create_folder("生活", None).unwrap();
        let f_del = backend.create_folder("待删", None).unwrap();
        let f_delmod = backend.create_folder("删改", None).unwrap();
        let item_a = import_png(&backend, "a.png", [10, 0, 0, 255]);
        let item_b = import_png(&backend, "b.png", [20, 0, 0, 255]);
        let item_c = import_png(&backend, "c.png", [30, 0, 0, 255]);
        let item_d = import_png(&backend, "d.png", [40, 0, 0, 255]);
        let item_e = import_png(&backend, "e.png", [50, 0, 0, 255]);
        let item_g = import_png(&backend, "g.png", [60, 0, 0, 255]);
        backend
            .patch(
                &item_d,
                &Patch {
                    highlights: Some(vec![highlight("h1", "base1"), highlight("h2", "base2")]),
                    ..Default::default()
                },
            )
            .unwrap();
        backend
            .patch(
                &item_e,
                &Patch {
                    tags: Some(vec!["base".into()]),
                    folders: Some(vec![f_work.id.clone()]),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
        ids = (item_a, item_b, item_c, item_d, item_e, item_g);
        folders = (f_work.id, f_life.id, f_del.id, f_delmod.id);
        // 基础额外文件：双边改不同内容 / 删 vs 改。
        let dir_b = item_dir(&base_root, &ids.1);
        fs::create_dir_all(dir_b.join("files")).unwrap();
        fs::write(dir_b.join("files/shared.txt"), b"base-shared").unwrap();
        fs::write(dir_b.join("files/note.txt"), b"base-note").unwrap();
        fs::write(dir_b.join("files/del-me.txt"), b"delete-me").unwrap();
        // 库标签与额外记录。
        edit_library(&base_root, |lib| {
            let object = lib.as_object_mut().unwrap();
            object.insert(
                "clip_tags".into(),
                serde_json::json!(["keep", "ours_delete", "theirs_delete", "both_delete"]),
            );
            object.insert("gallery_tags".into(), serde_json::json!(["g1"]));
        });
    }
    let base_tombstones = vec![
        ItemTombstone {
            id: "cap_old_done".into(),
            purged_at_ms: 1_000_000 - 31 * 86_400_000,
            device: "dev_ours".into(),
            seen_by: vec!["dev_theirs".into(), "dev_ours".into()],
            kind: None,
        },
        ItemTombstone {
            id: "cap_old_missing".into(),
            purged_at_ms: 1_000_000 - 31 * 86_400_000,
            device: "dev_ours".into(),
            seen_by: vec!["dev_ours".into()],
            kind: None,
        },
        ItemTombstone {
            id: "cap_fresh".into(),
            purged_at_ms: 1_000_000 - 86_400_000,
            device: "dev_theirs".into(),
            seen_by: vec!["dev_ours".into(), "dev_theirs".into()],
            kind: None,
        },
    ];
    let base_snapshot = snapshot(&base_root, false, base_tombstones.clone());

    let ours_root = tmp.path().join("ours");
    let theirs_root = tmp.path().join("theirs");
    copy_dir_all(&base_root, &ours_root);
    copy_dir_all(&base_root, &theirs_root);

    let (item_a, item_b, item_c, item_d, item_e, item_g) = &ids;
    let (f_work, f_life, f_del, f_delmod) = &folders;

    // ---------------- ours 修改 ----------------
    // 单边改资产。
    let dir_a_ours = item_dir(&ours_root, item_a);
    fs::write(dir_a_ours.join("files/original.png"), png_bytes([99, 0, 0, 255])).unwrap();
    let ours_a_sha = sha(&fs::read(dir_a_ours.join("files/original.png")).unwrap());
    // 双边改 shared.txt（不同内容）+ 删 vs 改 note.txt（ours 改）。
    let dir_b_ours = item_dir(&ours_root, item_b);
    fs::write(dir_b_ours.join("files/shared.txt"), b"ours-shared").unwrap();
    fs::write(dir_b_ours.join("files/note.txt"), b"ours-note").unwrap();
    fs::write(dir_b_ours.join("files/ours-only.txt"), b"ours-only").unwrap();
    let ours_shared_sha = sha(b"ours-shared");
    let theirs_shared_sha = sha(b"theirs-shared");
    let ours_note_sha = sha(b"ours-note");
    // ours 删除 item_c 与 item_g。
    fs::remove_dir_all(item_dir(&ours_root, item_c)).unwrap();
    fs::remove_dir_all(item_dir(&ours_root, item_g)).unwrap();
    // 条目 tags vs folders 分别改；高亮按 id 合并。
    {
        let backend = Fullfold::open(&ours_root).unwrap();
        backend
            .patch(
                item_e,
                &Patch {
                    tags: Some(vec!["merged".into(), "ours-tag".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
        backend
            .patch(
                item_d,
                &Patch {
                    highlights: Some(vec![
                        highlight("h1", "ours1"),
                        highlight("h3", "ours3"),
                    ]),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
    }
    // 库元数据 ours 改动。
    edit_library(&ours_root, |lib| {
        let object = lib.as_object_mut().unwrap();
        for folder in object["folders"].as_array_mut().unwrap() {
            match folder["id"].as_str().unwrap() {
                id if id == f_work.as_str() => {
                    let map = folder.as_object_mut().unwrap();
                    map.insert("name".into(), serde_json::json!("工作-ours"));
                    map.insert("updated_at".into(), serde_json::json!(2000));
                }
                id if id == f_del.as_str() => {
                    let map = folder.as_object_mut().unwrap();
                    map.insert("deleted_at".into(), serde_json::json!(5000));
                    map.insert("updated_at".into(), serde_json::json!(5000));
                }
                id if id == f_delmod.as_str() => {
                    let map = folder.as_object_mut().unwrap();
                    map.insert("deleted_at".into(), serde_json::json!(6000));
                    map.insert("updated_at".into(), serde_json::json!(6000));
                }
                _ => {}
            }
        }
        object["folders"].as_array_mut().unwrap().push(serde_json::json!({
            "id": "fld_ours_new",
            "name": "本机新文件夹",
            "scope": "gallery",
            "updated_at": 1000
        }));
        object["clip_tags"] = serde_json::json!(["keep", "new_ours"]);
        object.insert("tag_styles".into(), serde_json::json!({
            "ours-style": {"updated_at": 100, "color": "#111111"}
        }));
    });

    // ---------------- theirs 修改 ----------------
    let dir_b_theirs = item_dir(&theirs_root, item_b);
    fs::write(dir_b_theirs.join("files/shared.txt"), b"theirs-shared").unwrap();
    fs::remove_file(dir_b_theirs.join("files/note.txt")).unwrap();
    fs::remove_file(dir_b_theirs.join("files/del-me.txt")).unwrap();
    fs::write(dir_b_theirs.join("files/theirs-only.txt"), b"theirs-only").unwrap();
    {
        let backend = Fullfold::open(&theirs_root).unwrap();
        backend
            .patch(
                item_c,
                &Patch {
                    note: Some("theirs-modified".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        backend
            .patch(
                item_e,
                &Patch {
                    folders: Some(vec![f_life.clone()]),
                    ..Default::default()
                },
            )
            .unwrap();
        backend
            .patch(
                item_d,
                &Patch {
                    highlights: Some(vec![
                        highlight("h1", "base1"),
                        highlight("h2", "theirs2"),
                        highlight("h4", "theirs4"),
                    ]),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
    }
    edit_library(&theirs_root, |lib| {
        let object = lib.as_object_mut().unwrap();
        for folder in object["folders"].as_array_mut().unwrap() {
            match folder["id"].as_str().unwrap() {
                id if id == f_work.as_str() => {
                    let map = folder.as_object_mut().unwrap();
                    map.insert("name".into(), serde_json::json!("工作-theirs"));
                    map.insert("updated_at".into(), serde_json::json!(3000));
                }
                id if id == f_delmod.as_str() => {
                    let map = folder.as_object_mut().unwrap();
                    map.insert("name".into(), serde_json::json!("删改-对端"));
                    map.insert("updated_at".into(), serde_json::json!(4000));
                }
                _ => {}
            }
        }
        object["folders"].as_array_mut().unwrap().push(serde_json::json!({
            "id": "fld_theirs_new",
            "name": "对端新文件夹",
            "scope": "gallery",
            "updated_at": 1000
        }));
        object.insert("clip_tags".into(), serde_json::json!(["keep", "new_theirs"]));
        object.insert("group_tags".into(), serde_json::json!(["from_theirs"]));
        object.insert("tag_styles".into(), serde_json::json!({
            "theirs-style": {"updated_at": 100, "color": "#222222"}
        }));
    });

    let ours_snapshot = snapshot(&ours_root, false, base_tombstones.clone());
    let theirs_snapshot = snapshot(&theirs_root, false, base_tombstones.clone());
    let ctx = MergeContext::new(
        1_000_000,
        "dev_ours",
        "dev_theirs",
        vec!["dev_ours".into(), "dev_theirs".into()],
    );
    let merged = merge_snapshots(Some(&base_snapshot), &ours_snapshot, &theirs_snapshot, &ctx)
        .unwrap();
    let snap = &merged.snapshot;
    let report = &merged.report;

    // 资产：单边改取改方；新增并集；删 vs 改改方胜；双边改不同保留双份。
    let dir_a_rel = rel_item_dir(&ours_root, item_a);
    assert_eq!(
        snap.assets[&format!("{dir_a_rel}/files/original.png")].sha,
        ours_a_sha
    );
    let dir_b_rel = rel_item_dir(&ours_root, item_b);
    let shared_rel = format!("{dir_b_rel}/files/shared.txt");
    let note_rel = format!("{dir_b_rel}/files/note.txt");
    assert_eq!(snap.assets[&shared_rel].sha, ours_shared_sha);
    assert_eq!(snap.assets[&note_rel].sha, ours_note_sha);
    assert!(snap.assets.contains_key(&format!("{dir_b_rel}/files/ours-only.txt")));
    assert!(snap.assets.contains_key(&format!("{dir_b_rel}/files/theirs-only.txt")));
    // 单边删除（本机未动）→ 删除生效。
    let del_rel = format!("{dir_b_rel}/files/del-me.txt");
    assert!(!snap.assets.contains_key(&del_rel));
    assert!(report.deleted_assets.contains(&del_rel));
    assert_eq!(report.kept_both.len(), 1);
    let kept = &report.kept_both[0];
    assert_eq!(kept.original_path, shared_rel);
    assert_eq!(kept.duplicate_path, format!("{dir_b_rel}/files/shared (2).txt"));
    assert_eq!(kept.ours_sha, ours_shared_sha);
    assert_eq!(kept.theirs_sha, theirs_shared_sha);
    assert_eq!(snap.assets[&kept.duplicate_path].sha, theirs_shared_sha);
    assert!(snap.assets.contains_key(&kept.duplicate_path));
    assert!(report.delete_vs_modify.contains(&note_rel));

    // 条目：删 vs 改 → 改方胜；本地删除且对端未改 → 删除并登记墓碑。
    assert!(snap.items.contains_key(item_c), "对端修改应复活条目");
    assert_eq!(snap.items[item_c].json["note"], "theirs-modified");
    assert!(report.delete_vs_modify.contains(item_c));
    assert!(!snap.items.contains_key(item_g));
    let tomb = snap.tombstones.get(item_g).expect("本地删除应登记墓碑");
    assert_eq!(tomb.purged_at_ms, ctx.now_ms);
    assert_eq!(tomb.device, "dev_ours");
    assert!(tomb.seen_by.contains(&"dev_ours".to_string()));
    assert!(!snap.tombstones.contains_key(item_c), "改方胜应撤销墓碑");

    // 条目字段/数组按实体合并。
    let merged_e = &snap.items[item_e];
    assert_eq!(merged_e.json["tags"], serde_json::json!(["merged", "ours-tag"]));
    assert_eq!(merged_e.json["folders"], serde_json::json!([f_life]));
    let merged_d = &snap.items[item_d];
    let highlights = merged_d.json["highlights"].as_array().unwrap();
    let by_id: BTreeMap<&str, &str> = highlights
        .iter()
        .map(|h| (h["id"].as_str().unwrap(), h["note"].as_str().unwrap()))
        .collect();
    assert_eq!(by_id.get("h1"), Some(&"ours1"));
    assert_eq!(by_id.get("h2"), Some(&"theirs2"));
    assert_eq!(by_id.get("h3"), Some(&"ours3"));
    assert_eq!(by_id.get("h4"), Some(&"theirs4"));
    assert_eq!(highlights.len(), 4);

    // 库元数据：文件夹三方、标签集合、标签样式与未知 extra。
    let inner = &snap.library.json["library"];
    let folders_by_id: BTreeMap<&str, &serde_json::Value> = inner["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["id"].as_str().unwrap(), f))
        .collect();
    assert_eq!(folders_by_id[f_work.as_str()]["name"], "工作-theirs");
    assert!(folders_by_id[f_del.as_str()].get("deleted_at").is_some(), "墓碑保留");
    assert_eq!(folders_by_id[f_delmod.as_str()]["name"], "删改-对端");
    assert!(folders_by_id[f_delmod.as_str()].get("deleted_at").is_none());
    assert!(folders_by_id.contains_key("fld_ours_new"));
    assert!(folders_by_id.contains_key("fld_theirs_new"));
    let clip: Vec<&str> = inner["clip_tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(clip, vec!["keep", "new_ours", "new_theirs"]);
    assert!(inner["tag_styles"].get("ours-style").is_some());
    assert!(inner["tag_styles"].get("theirs-style").is_some());
    assert_eq!(inner["group_tags"], serde_json::json!(["from_theirs"]));
    assert!(report.library_changed);

    // 墓碑并集与 30 天 + 活跃设备清理。
    assert!(!snap.tombstones.contains_key("cap_old_done"));
    let missing = snap.tombstones.get("cap_old_missing").unwrap();
    assert_eq!(missing.seen_by, vec!["dev_ours"]);
    assert!(snap.tombstones.contains_key("cap_fresh"));
    assert!(report.tombstones_changed);
    // 报告相对 ours：对端新增资产应出现在 added_assets。
    assert!(report
        .added_assets
        .contains(&format!("{dir_b_rel}/files/theirs-only.txt")));
    // 树与字节一致。
    assert_eq!(snap.tree.sha(), snap.tree_sha);
    for (path, entry) in &snap.assets {
        let tree_entry = snap
            .tree
            .entries
            .iter()
            .find(|e| e.path == *path)
            .expect("树应含资产");
        assert_eq!(tree_entry, entry);
    }
    for item in snap.items.values() {
        let tree_entry = snap
            .tree
            .entries
            .iter()
            .find(|e| e.path == item.path)
            .unwrap();
        assert_eq!(tree_entry.sha, item.json_sha);
        assert_eq!(tree_entry.size, item.json_bytes.len() as u64);
    }
    // 再次合并同样输入，除冲突 id 随机外快照稳定。
    let again = merge_snapshots(Some(&base_snapshot), &ours_snapshot, &theirs_snapshot, &ctx)
        .unwrap();
    assert_eq!(again.snapshot.tree_sha, snap.tree_sha);
}

// ---------------------------------------------------------------- 4. 正文合并

fn setup_article_base(tmp: &Path, markdown: &str) -> (PathBuf, String, Snapshot) {
    let root = tmp.join("base");
    let id;
    {
        let backend = Fullfold::open(&root).unwrap();
        id = capture_article(&backend, "同步文章", markdown);
        backend
            .patch(
                &id,
                &Patch {
                    status: None,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
    }
    set_item_meta(&root, &id, "2026-01-01T00:00:00.000Z", 1);
    let base = snapshot(&root, false, Vec::new());
    (root, id, base)
}

fn make_variant(
    tmp: &Path,
    name: &str,
    base_root: &Path,
    id: &str,
    markdown: &str,
    updated_at: &str,
    rev: u64,
) -> (PathBuf, Snapshot) {
    let root = tmp.join(name);
    copy_dir_all(base_root, &root);
    let dir = item_dir(&root, id);
    fs::write(dir.join("files/content.md"), markdown.as_bytes()).unwrap();
    set_item_meta(&root, id, updated_at, rev);
    let snap = snapshot(&root, false, Vec::new());
    (root, snap)
}

#[test]
fn sync_body_merge_clean_overlap_later_wins_and_true_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let base_md = "P1\n\nP2\n\nP3\n\nP4\n";
    let (base_root, id, base_snap) = setup_article_base(tmp.path(), base_md);
    let dir_rel = rel_item_dir(&base_root, &id);
    let content_rel = format!("{dir_rel}/files/content.md");
    let ctx = MergeContext::new(1_800_000_000_000, "dev_ours", "dev_theirs", vec![]);

    // 4.1 非重叠改动 → Clean。
    let ours_md = "P1-ours\n\nP2\n\nP3\n\nP4\n";
    let theirs_md = "P1\n\nP2\n\nP3\n\nP4-theirs\n";
    let (_, ours) = make_variant(
        tmp.path(),
        "clean_ours",
        &base_root,
        &id,
        ours_md,
        "2026-01-01T00:01:00.000Z",
        2,
    );
    let (_, theirs) = make_variant(
        tmp.path(),
        "clean_theirs",
        &base_root,
        &id,
        theirs_md,
        "2026-01-01T00:02:00.000Z",
        2,
    );
    let merged = merge_snapshots(Some(&base_snap), &ours, &theirs, &ctx).unwrap();
    let expected = "P1-ours\n\nP2\n\nP3\n\nP4-theirs\n";
    assert_eq!(merged.report.body_merges.len(), 1);
    let body = &merged.report.body_merges[0];
    assert_eq!(body.strategy, BodyMergeStrategy::Clean);
    assert_eq!(body.merged_text, expected);
    assert_eq!(body.item_id, id);
    assert_eq!(body.path, content_rel);
    assert!(merged.report.conflicts.is_empty());
    let entry = &merged.snapshot.assets[&content_rel];
    assert_eq!(entry.sha, sha(expected.as_bytes()));
    assert_eq!(entry.size, expected.len() as u64);
    assert_eq!(
        merged.snapshot.content_files[&content_rel],
        expected.as_bytes()
    );
    let tree_entry = merged
        .snapshot
        .tree
        .entries
        .iter()
        .find(|e| e.path == content_rel)
        .unwrap();
    assert_eq!(tree_entry, entry);
    assert!(merged.report.updated_assets.contains(&content_rel));

    // 4.2 重叠但时间差 ≤ 5 分钟 → 后写胜，无冲突草稿。
    let overlap_ours = "P1-ours\n\nP2\n\nP3\n\nP4\n";
    let overlap_theirs = "P1-theirs\n\nP2\n\nP3\n\nP4\n";
    let (_, ours) = make_variant(
        tmp.path(),
        "fast_ours",
        &base_root,
        &id,
        overlap_ours,
        "2026-01-01T00:01:00.000Z",
        2,
    );
    let (_, theirs) = make_variant(
        tmp.path(),
        "fast_theirs",
        &base_root,
        &id,
        overlap_theirs,
        "2026-01-01T00:03:00.000Z",
        2,
    );
    let merged = merge_snapshots(Some(&base_snap), &ours, &theirs, &ctx).unwrap();
    let body = &merged.report.body_merges[0];
    assert_eq!(body.strategy, BodyMergeStrategy::TheirsLaterWins);
    assert_eq!(body.merged_text, overlap_theirs);
    assert_eq!(body.merged_text.as_bytes(), merged.snapshot.content_files[&content_rel]);
    assert!(merged.report.conflicts.is_empty());
    assert!(!body.block_conflicts.is_empty());

    // 4.3 重叠、时间差 > 5 分钟，但双端各改块数 < 3 → 后写胜。
    let (_, ours) = make_variant(
        tmp.path(),
        "few_ours",
        &base_root,
        &id,
        overlap_ours,
        "2026-01-01T00:01:00.000Z",
        2,
    );
    let (_, theirs) = make_variant(
        tmp.path(),
        "few_theirs",
        &base_root,
        &id,
        overlap_theirs,
        "2026-01-01T00:10:00.000Z",
        2,
    );
    let merged = merge_snapshots(Some(&base_snap), &ours, &theirs, &ctx).unwrap();
    let body = &merged.report.body_merges[0];
    assert_eq!(body.strategy, BodyMergeStrategy::TheirsLaterWins);
    assert_eq!(body.merged_text, overlap_theirs);
    assert_eq!(body.ours_changed_blocks, 1);
    assert_eq!(body.theirs_changed_blocks, 1);
    assert!(merged.report.conflicts.is_empty());

    // 4.4 重叠、时间差 > 5 分钟且双端各改 ≥ 3 块 → 真冲突，主版本保留 ours。
    let conflict_ours = "O1\n\nO2\n\nO3\n\nP4\n";
    let conflict_theirs = "T1\n\nT2\n\nT3\n\nP4\n";
    let (_, ours) = make_variant(
        tmp.path(),
        "true_ours",
        &base_root,
        &id,
        conflict_ours,
        "2026-01-01T00:01:00.000Z",
        2,
    );
    let (_, theirs) = make_variant(
        tmp.path(),
        "true_theirs",
        &base_root,
        &id,
        conflict_theirs,
        "2026-01-01T00:10:00.000Z",
        2,
    );
    let merged = merge_snapshots(Some(&base_snap), &ours, &theirs, &ctx).unwrap();
    let body = &merged.report.body_merges[0];
    assert_eq!(body.strategy, BodyMergeStrategy::ConflictRecorded);
    assert_eq!(body.merged_text, conflict_ours);
    assert!(body.ours_changed_blocks >= 3);
    assert!(body.theirs_changed_blocks >= 3);
    assert_eq!(merged.snapshot.content_files[&content_rel], conflict_ours.as_bytes());
    assert_eq!(merged.report.conflicts.len(), 1);
    let draft = &merged.report.conflicts[0];
    assert!(draft.id.starts_with("cf_"));
    assert_eq!(draft.id.len(), 3 + 26);
    assert_eq!(draft.item_id, id);
    assert_eq!(draft.path, content_rel);
    assert_eq!(draft.created_ms, ctx.now_ms);
    assert_eq!(draft.base_text, base_md);
    assert_eq!(draft.ours_text, conflict_ours);
    assert_eq!(draft.theirs_text, conflict_theirs);
    assert_eq!(draft.ours_updated_at_ms, 1_767_225_660_000);
    assert_eq!(draft.theirs_updated_at_ms, 1_767_226_200_000);
    assert!(!draft.blocks.is_empty());
    assert_ne!(draft.blocks[0].ours, draft.blocks[0].theirs);
    // 主版本保留 ours，不应生成双份文件。
    assert!(!merged
        .snapshot
        .assets
        .keys()
        .any(|path| path.contains("content (2)")));
}

// ---------------------------------------------------------------- 5. 落盘应用

#[test]
fn sync_apply_to_library_writes_deletes_preserves_local_and_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let base_root = tmp.path().join("base");
    let ids;
    {
        let backend = Fullfold::open(&base_root).unwrap();
        let folder = backend.create_folder("原文件夹", None).unwrap();
        let item_a = import_png(&backend, "a.png", [11, 22, 33, 255]);
        let item_c = import_png(&backend, "c.png", [44, 55, 66, 255]);
        drop(backend);
        ids = (item_a, item_c, folder.id);
        let dir_a = item_dir(&base_root, &ids.0);
        fs::write(dir_a.join("files/extra.txt"), b"extra-base").unwrap();
    }
    let base_snap = snapshot(&base_root, false, Vec::new());

    let local_root = tmp.path().join("local");
    let remote_root = tmp.path().join("remote");
    copy_dir_all(&base_root, &local_root);
    copy_dir_all(&base_root, &remote_root);
    let (item_a, item_c, folder_id) = &ids;

    // ---------------- 本机侧：设备本地字段、本地视频、库额外字段 ----------------
    {
        let backend = Fullfold::open(&local_root).unwrap();
        backend
            .patch(
                item_a,
                &Patch {
                    source_path: Some("/Users/alice/local/source.png".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
    }
    add_video_refs(&local_root, item_a, "files/videos/v0.mp4");
    {
        let dir_a = item_dir(&local_root, item_a);
        let path = dir_a.join("item.json");
        let mut value = read_json(&path).unwrap();
        let object = value.as_object_mut().unwrap();
        object.insert("palette".into(), serde_json::json!(["#abcdef"]));
        object.insert("palette_version".into(), serde_json::json!(1));
        object.insert(
            "quiet_doc".into(),
            serde_json::json!({"library": "doc", "path": "local.md"}),
        );
        write_json(&path, &value);
        fs::write(dir_a.join("files/.download.lock"), b"lock").unwrap();
    }
    edit_library(&local_root, |lib| {
        let object = lib.as_object_mut().unwrap();
        object.insert(
            "pending_folder_cleanup".into(),
            serde_json::json!({"fld_pending": {"folders": ["fld_pending"], "items": []}}),
        );
        object.insert("legacy_extra".into(), serde_json::json!("keep-me"));
    });
    fs::write(local_root.join(".fullfold/keepme.txt"), b"meta-keep").unwrap();
    fs::create_dir_all(local_root.join("cache/thumbs")).unwrap();
    fs::write(local_root.join("cache/thumbs/keep.jpg"), b"cache-keep").unwrap();
    let local_snap = snapshot(&local_root, false, Vec::new());
    let video_rel = format!("{}/files/videos/v0.mp4", rel_item_dir(&local_root, item_a));
    assert!(local_snap.excluded_video_paths.contains(&video_rel));

    // ---------------- 远端侧：改条目、加条目、删条目、改资产、改库 ----------------
    let item_b;
    {
        let backend = Fullfold::open(&remote_root).unwrap();
        backend
            .patch(
                item_a,
                &Patch {
                    title: Some("合并后的标题".into()),
                    tags: Some(vec!["merged-tag".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
        item_b = import_png(&backend, "b.png", [77, 88, 99, 255]);
        backend.trash(&[item_c.clone()]).unwrap();
        let folder2 = backend.create_folder("新文件夹", None).unwrap();
        backend.rename_folder(folder_id, "改名文件夹").unwrap();
        drop(backend);
        let dir_a = item_dir(&remote_root, item_a);
        fs::write(dir_a.join("files/added.png"), png_bytes([5, 5, 5, 255])).unwrap();
        fs::remove_file(dir_a.join("files/extra.txt")).unwrap();
        assert_eq!(folder2.name, "新文件夹");
    }
    let remote_snap = snapshot(&remote_root, false, Vec::new());

    let ctx = MergeContext::new(1_800_000_000_000, "dev_local", "dev_remote", vec![]);
    let merged =
        merge_snapshots(Some(&base_snap), &local_snap, &remote_snap, &ctx).unwrap();
    let target = &merged.snapshot;
    assert!(target.items.contains_key(item_a));
    assert!(target.items.contains_key(&item_b));
    assert!(!target.items.contains_key(item_c));
    let target_a = &target.items[item_a];
    assert_eq!(target_a.json["title"], "合并后的标题");

    // 落盘：fetch 从 target.content_files 或 remote 目录取字节。
    let mut fetch = |entry: &TreeEntry, dest: &Path| -> Result<(), SyncError> {
        if let Some(bytes) = target.content_files.get(&entry.path) {
            fs::write(dest, bytes)?;
        } else {
            let source = remote_root.join(&entry.path);
            fs::copy(&source, dest)?;
        }
        Ok(())
    };
    let report = apply_to_library(&local_root, target, &local_snap, &mut fetch).unwrap();
    assert_eq!(report.written_items, 2, "item_a 更新 + item_b 新增");
    assert_eq!(report.removed_items, 1, "item_c 本地目录应删除");
    assert_eq!(report.written_assets, 2, "added.png + item_b 原件");
    assert_eq!(report.deleted_assets, 2, "extra.txt + item_c 原件");
    assert!(report.library_updated);

    // 资产落盘/删除/保留。
    let dir_a_rel = rel_item_dir(&local_root, item_a);
    assert!(local_root.join(&dir_a_rel).join("files/added.png").is_file());
    assert!(!local_root.join(&dir_a_rel).join("files/extra.txt").exists());
    let item_b_dir = item_dir(&local_root, &item_b);
    assert!(item_b_dir.join("files/original.png").is_file());
    let dir_c_rel = local_snap.items[item_c]
        .path
        .strip_suffix("/item.json")
        .unwrap()
        .to_string();
    assert!(!local_root.join(&dir_c_rel).exists());
    // 视频原文件、.fullfold、未知本机文件与缓存绝不删除。
    assert!(local_root.join(&video_rel).is_file(), "排除视频原文件不得删除");
    assert!(local_root.join(".fullfold/keepme.txt").is_file());
    assert!(local_root.join("cache/thumbs/keep.jpg").is_file());
    assert!(local_root.join(&dir_a_rel).join("files/.download.lock").is_file());

    // 条目落盘：共享字段取合并结果，设备本地字段保留本机值。
    let applied_a = read_json(&item_dir(&local_root, item_a).join("item.json")).unwrap();
    assert_eq!(applied_a["title"], "合并后的标题");
    assert_eq!(applied_a["tags"], serde_json::json!(["merged-tag"]));
    assert_eq!(applied_a["source_path"], "/Users/alice/local/source.png");
    assert_eq!(applied_a["quiet_doc"]["library"], "doc");
    assert_eq!(applied_a["palette"], serde_json::json!(["#abcdef"]));
    assert_eq!(applied_a["palette_version"], 1);
    assert_eq!(applied_a["video_file"], "files/videos/v0.mp4");
    assert_eq!(applied_a["videos"][0]["file"], "files/videos/v0.mp4");
    assert_eq!(applied_a["updated_at"], target_a.json["updated_at"]);
    assert_eq!(applied_a["rev"], target_a.json["rev"]);

    // 库元数据：更新共享字段，保留 pending_folder_cleanup 与未知 extra，revision 递增。
    let library_json = read_json(&local_root.join(".fullfold/library.json")).unwrap();
    assert_eq!(library_json["pending_folder_cleanup"]["fld_pending"]["folders"][0], "fld_pending");
    assert_eq!(library_json["legacy_extra"], "keep-me");
    assert_eq!(library_json["folders"].as_array().unwrap().len(), 2);
    let renamed = library_json["folders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == serde_json::json!(folder_id))
        .unwrap();
    assert_eq!(renamed["name"], "改名文件夹");
    assert!(library_json["revision"].as_u64().unwrap() > 0);
    let revision_after_first = library_json["revision"].as_u64().unwrap();

    // 幂等：对同一 target 重复 apply 不产生额外变化（即使传入旧的 local 快照）。
    let before_paths = all_relative_paths(&local_root);
    let mut fetch_again = |entry: &TreeEntry, _dest: &Path| -> Result<(), SyncError> {
        panic!("重复应用不应再下载 {}", entry.path);
    };
    let second = apply_to_library(&local_root, target, &local_snap, &mut fetch_again).unwrap();
    assert_eq!(second, ApplyReport::default());
    assert_eq!(all_relative_paths(&local_root), before_paths);
    let library_again = read_json(&local_root.join(".fullfold/library.json")).unwrap();
    assert_eq!(library_again["revision"].as_u64().unwrap(), revision_after_first);

    // 重新打开 Fullfold 能读取合并后的条目与库元数据。
    let reopened = Fullfold::open(&local_root).unwrap();
    let item = reopened.item(item_a).unwrap();
    assert_eq!(item.title, "合并后的标题");
    assert_eq!(item.tags, vec!["merged-tag".to_string()]);
    assert!(reopened.item(&item_b).is_ok());
    let folders = reopened.folders().unwrap();
    assert!(folders.iter().any(|f| f.name == "新文件夹"));
    assert!(folders.iter().any(|f| f.name == "改名文件夹"));
}

// ---------------------------------------------------------------- 6. 库外状态与首次备份

#[test]
fn sync_state_device_backup_live_outside_library_and_are_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("config");
    let library_root = tmp.path().join("library");
    let (id_a, id_b);
    {
        let backend = Fullfold::open(&library_root).unwrap();
        id_a = import_png(&backend, "one.png", [1, 1, 1, 255]);
        id_b = import_png(&backend, "two.png", [2, 2, 2, 255]);
        backend
            .patch(
                &id_a,
                &Patch {
                    tags: Some(vec!["tag".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
    }

    // 设备身份：幂等、位于 config/sync/device.json。
    let first = DeviceIdentity::load_or_create(&config, "alice-pc").unwrap();
    let second = DeviceIdentity::load_or_create(&config, "other-name").unwrap();
    assert_eq!(first, second);
    assert!(first.id.starts_with("dev_"));
    assert_eq!(first.id.len(), 30);
    assert_eq!(first.name, "alice-pc");
    assert!(config.join("sync/device.json").is_file());

    // 路径与状态读写：未知字段容忍并保留，日志/历史受控。
    let library_id = read_json(&library_root.join(".fullfold/library.json")).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let paths = SyncPaths::for_library(&config, &library_id);
    paths.ensure_dirs().unwrap();
    assert_eq!(paths.state_path(), config.join("sync/libraries").join(&library_id).join("state.json"));
    let raw = serde_json::json!({
        "v": 1,
        "library_id": library_id,
        "sync_videos": true,
        "unknown_future": {"keep": true}
    });
    write_json(&paths.state_path(), &raw);
    let mut state = paths.load_state().unwrap();
    assert!(state.sync_enabled);
    assert!(state.sync_scope.videos);
    assert_eq!(state.extra["unknown_future"]["keep"], serde_json::json!(true));
    for _ in 0..60 {
        state.push_log(SyncLogEntry {
            at_ms: 1,
            summary: "s".into(),
            ..Default::default()
        });
    }
    assert_eq!(state.log.len(), 50);
    state.record_history(
        HistoryEntry {
            commit: "c".into(),
            time_ms: 1_000_000,
            ..Default::default()
        },
        1_000_000,
    );
    paths.save_state(&state).unwrap();
    let reloaded = paths.load_state().unwrap();
    assert_eq!(reloaded.extra["unknown_future"]["keep"], serde_json::json!(true));
    assert_eq!(reloaded.log.len(), 50);
    // 冲突草稿 helper：原子写/列/读/删。
    let mut list = paths.list_conflicts().unwrap();
    assert!(list.is_empty());
    paths
        .write_conflict_json("cf_test", &serde_json::json!({"id": "cf_test"}))
        .unwrap();
    paths.write_conflict_raw("cf_raw", b"{\"id\":\"cf_raw\"}").unwrap();
    list = paths.list_conflicts().unwrap();
    assert_eq!(list.len(), 2);
    assert!(paths.read_conflict("cf_test").unwrap().is_some());
    assert!(paths.delete_conflict("cf_test").unwrap());
    assert!(!paths.delete_conflict("cf_test").unwrap());
    assert_eq!(paths.list_conflicts().unwrap().len(), 1);

    // 首次备份：只在库外写，不复制图片/缓存/索引/密钥，manifest sha 正确且幂等。
    let before = all_relative_paths(&library_root);
    let backup = create_first_backup(&library_root, &paths, 1_700_000_000_000).unwrap();
    assert_eq!(backup.items, 2);
    assert_eq!(backup.created_ms, 1_700_000_000_000);
    assert_eq!(backup.dir, paths.backups_dir().join("first-1700000000000"));
    assert!(backup.dir.is_dir());
    // 备份不向图库目录写任何文件。
    assert_eq!(all_relative_paths(&library_root), before);
    let manifest_path = backup.dir.join("manifest.json");
    let manifest = read_json(&manifest_path).unwrap();
    assert_eq!(manifest["items"], 2);
    let files = manifest["files"].as_object().unwrap();
    let mut covered_sha = 0u64;
    let mut covered_bytes = 0u64;
    let mut item_json_count = 0usize;
    for (rel, info) in files {
        assert!(rel.ends_with("item.json") || rel == ".fullfold/library.json", "不应备份 {rel}");
        assert!(!rel.contains("/files/"), "不应复制图片/视频：{rel}");
        assert!(!rel.contains("index.db"));
        assert!(!rel.ends_with("bridge.json"));
        assert!(!rel.contains("cache"));
        let backed = fs::read(backup.dir.join(rel)).unwrap();
        let expected_sha = info["sha256"].as_str().unwrap();
        assert_eq!(sha(&backed), expected_sha);
        assert_eq!(info["bytes"].as_u64().unwrap(), backed.len() as u64);
        if rel.ends_with("item.json") {
            item_json_count += 1;
        }
        covered_sha += 1;
        covered_bytes += backed.len() as u64;
    }
    assert_eq!(item_json_count, 2);
    assert_eq!(covered_sha as usize, files.len());
    assert_eq!(manifest["bytes"].as_u64().unwrap(), covered_bytes);
    assert_eq!(backup.bytes, covered_bytes);
    assert!(!backup.dir.join("files").exists());
    assert!(backup.dir.join(".fullfold/library.json").is_file());
    assert!(files
        .keys()
        .any(|rel| rel.contains(id_a.as_str()) && rel.ends_with("item.json")));
    assert!(files
        .keys()
        .any(|rel| rel.contains(id_b.as_str()) && rel.ends_with("item.json")));

    // 幂等：已存在完成备份时直接返回现有信息，不新建备份目录也不改库。
    let again = create_first_backup(&library_root, &paths, 1_800_000_000_000).unwrap();
    assert_eq!(again, backup);
    let backups: Vec<_> = fs::read_dir(paths.backups_dir()).unwrap().flatten().collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(all_relative_paths(&library_root), before);
}

// ---------------------------------------------------------------- 7. 盲审阻断回归

fn run_apply_migration_case(preexisting_target_dir: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let base_root = tmp.path().join("base");
    let id;
    {
        let backend = Fullfold::open(&base_root).unwrap();
        id = import_png(&backend, "move.png", [12, 34, 56, 255]);
        drop(backend);
        let dir = item_dir(&base_root, &id);
        fs::write(dir.join("files/keep.txt"), b"keep-local").unwrap();
    }
    let local_root = tmp.path().join("local");
    let remote_root = tmp.path().join("remote");
    copy_dir_all(&base_root, &local_root);
    copy_dir_all(&base_root, &remote_root);

    // 本机侧：设备本地字段与本地视频引用。
    {
        let backend = Fullfold::open(&local_root).unwrap();
        backend
            .patch(
                &id,
                &Patch {
                    source_path: Some("/Users/alice/local/move.png".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(backend);
    }
    add_video_refs(&local_root, &id, "files/videos/v0.mp4");
    {
        let path = item_dir(&local_root, &id).join("item.json");
        let mut value = read_json(&path).unwrap();
        let object = value.as_object_mut().unwrap();
        object.insert("palette".into(), serde_json::json!(["#ff0000"]));
        object.insert("palette_version".into(), serde_json::json!(3));
        object.insert(
            "quiet_doc".into(),
            serde_json::json!({"library": "doc", "path": "move.md"}),
        );
        write_json(&path, &value);
    }
    let old_dir_rel = rel_item_dir(&local_root, &id);
    let local_snap = snapshot(&local_root, false, Vec::new());

    // 远端侧：条目目录移到另一路径 B，改标题并新增资产。
    let new_dir_rel = format!("2024/2024-01/{id}");
    let remote_old = item_dir(&remote_root, &id);
    let remote_new = remote_root.join(&new_dir_rel);
    fs::create_dir_all(remote_new.parent().unwrap()).unwrap();
    fs::rename(&remote_old, &remote_new).unwrap();
    {
        let path = remote_new.join("item.json");
        let mut value = read_json(&path).unwrap();
        let object = value.as_object_mut().unwrap();
        object.insert("title".into(), serde_json::json!("迁移后标题"));
        object.insert("updated_at".into(), serde_json::json!("2026-06-01T00:00:00.000Z"));
        object.insert("rev".into(), serde_json::json!(5));
        write_json(&path, &value);
    }
    fs::write(remote_new.join("files/added.txt"), b"added-remote").unwrap();
    add_video_refs(&remote_root, &id, "files/videos/v0.mp4");
    let target = snapshot(&remote_root, false, Vec::new());
    assert_ne!(old_dir_rel, new_dir_rel);
    assert_eq!(
        local_snap.items[&id].path,
        format!("{old_dir_rel}/item.json")
    );
    assert_eq!(target.items[&id].path, format!("{new_dir_rel}/item.json"));

    let precreated_marker = local_root.join(&new_dir_rel).join("files/pre.txt");
    if preexisting_target_dir {
        // 模拟目标目录已被之前的中断落盘提前创建（只含一个目标外文件）。
        fs::create_dir_all(precreated_marker.parent().unwrap()).unwrap();
        fs::write(&precreated_marker, b"pre-existing").unwrap();
    }

    let mut fetch = |entry: &TreeEntry, dest: &Path| -> Result<(), SyncError> {
        let source = remote_root.join(&entry.path);
        fs::copy(&source, dest)?;
        Ok(())
    };
    let report = apply_to_library(&local_root, &target, &local_snap, &mut fetch).unwrap();
    assert_eq!(report.written_items, 1, "条目应写到目标路径");
    assert_eq!(report.removed_items, 0);
    assert_eq!(report.deleted_assets, 0, "迁移后的本地资产不得被误删");
    assert_eq!(report.written_assets, 1, "只应新增 added.txt");

    // 旧目录清理、无双目录。
    assert!(!local_root.join(&old_dir_rel).exists(), "旧目录必须清理");
    let mut dirs = Vec::new();
    find_item_dirs(&local_root, &mut dirs);
    let matching: Vec<_> = dirs
        .iter()
        .filter(|dir| {
            read_json(&dir.join("item.json"))
                .map(|v| v["id"] == serde_json::json!(id))
                .unwrap_or(false)
        })
        .collect();
    assert_eq!(matching.len(), 1, "不得出现同 id 双目录");

    // 资产齐全。
    let new_dir = local_root.join(&new_dir_rel);
    for rel in [
        "item.json",
        "files/original.png",
        "files/keep.txt",
        "files/videos/v1.jpg",
        "files/videos/v0.mp4",
        "files/added.txt",
    ] {
        assert!(new_dir.join(rel).is_file(), "目标目录缺少 {rel}");
    }
    assert_eq!(
        fs::read(new_dir.join("files/added.txt")).unwrap(),
        b"added-remote"
    );
    if preexisting_target_dir {
        assert!(precreated_marker.is_file(), "目标目录既有文件应保留");
    }

    // 设备本地字段全部保留，共享字段取合并结果。
    let applied = read_json(&new_dir.join("item.json")).unwrap();
    assert_eq!(applied["title"], "迁移后标题");
    assert_eq!(applied["source_path"], "/Users/alice/local/move.png");
    assert_eq!(applied["quiet_doc"]["path"], "move.md");
    assert_eq!(applied["palette"], serde_json::json!(["#ff0000"]));
    assert_eq!(applied["palette_version"], 3);
    assert_eq!(applied["video_file"], "files/videos/v0.mp4");
    assert_eq!(applied["videos"][0]["file"], "files/videos/v0.mp4");
    assert_eq!(applied["updated_at"], target.items[&id].json["updated_at"]);
    assert_eq!(applied["rev"], 5);

    // 重复 apply 幂等（与旧 local 快照一起重放）。
    let mut fetch_again = |entry: &TreeEntry, _dest: &Path| -> Result<(), SyncError> {
        panic!("重复应用不应再下载 {}", entry.path);
    };
    let second = apply_to_library(&local_root, &target, &local_snap, &mut fetch_again).unwrap();
    assert_eq!(second, ApplyReport::default());
    let applied_again = read_json(&new_dir.join("item.json")).unwrap();
    assert_eq!(applied_again, applied);
}

#[test]
fn sync_apply_migrates_item_directory_before_assets_and_preserves_local_fields() {
    run_apply_migration_case(false);
    run_apply_migration_case(true);
}

#[test]
fn sync_apply_writes_shared_library_unknown_extra_and_keeps_snapshots_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let base_root = tmp.path().join("base");
    {
        let backend = Fullfold::open(&base_root).unwrap();
        let _ = import_png(&backend, "extra.png", [8, 9, 10, 255]);
        let _ = backend.create_folder("工作", None).unwrap();
    }
    let base_snap = snapshot(&base_root, false, Vec::new());
    let local_root = tmp.path().join("local");
    let remote_root = tmp.path().join("remote");
    copy_dir_all(&base_root, &local_root);
    copy_dir_all(&base_root, &remote_root);

    edit_library(&local_root, |lib| {
        let object = lib.as_object_mut().unwrap();
        object.insert("local_only".into(), serde_json::json!("keep-local"));
        object.insert(
            "pending_folder_cleanup".into(),
            serde_json::json!({"fld_x": {"folders": ["fld_x"], "items": []}}),
        );
    });
    edit_library(&remote_root, |lib| {
        lib.as_object_mut().unwrap().insert(
            "group_tags".into(),
            serde_json::json!(["g1", "g2"]),
        );
    });
    let local_snap = snapshot(&local_root, false, Vec::new());
    let remote_snap = snapshot(&remote_root, false, Vec::new());
    let ctx = MergeContext::new(1_800_000_000_000, "dev_local", "dev_remote", vec![]);
    let merged =
        merge_snapshots(Some(&base_snap), &local_snap, &remote_snap, &ctx).unwrap();
    assert_eq!(
        merged.snapshot.library.json["library"]["group_tags"],
        serde_json::json!(["g1", "g2"])
    );
    assert_eq!(
        merged.snapshot.library.json["library"]["local_only"],
        serde_json::json!("keep-local")
    );

    // 应用前本地库没有远端未知字段。
    let before = read_json(&local_root.join(".fullfold/library.json")).unwrap();
    assert!(before.get("group_tags").is_none());

    let mut fetch = |entry: &TreeEntry, _dest: &Path| -> Result<(), SyncError> {
        panic!("不应下载资产 {}", entry.path);
    };
    let report =
        apply_to_library(&local_root, &merged.snapshot, &local_snap, &mut fetch).unwrap();
    assert!(report.library_updated);
    assert_eq!(report.written_assets, 0);
    assert_eq!(report.deleted_assets, 0);

    let after = read_json(&local_root.join(".fullfold/library.json")).unwrap();
    assert_eq!(after["group_tags"], serde_json::json!(["g1", "g2"]));
    assert_eq!(after["local_only"], serde_json::json!("keep-local"));
    assert!(
        after.get("pending_folder_cleanup").is_some(),
        "本机专属字段必须保留"
    );
    assert!(after["revision"].as_u64().unwrap() > 0);

    // 重新快照：未知字段仍在，共享库文档字节与目标完全一致。
    let after_first = snapshot(&local_root, false, Vec::new());
    assert_eq!(
        after_first.library.json["library"]["group_tags"],
        serde_json::json!(["g1", "g2"])
    );
    assert_eq!(after_first.library.bytes, merged.snapshot.library.bytes);

    // 第二次 apply 幂等，两次快照字节一致。
    let mut fetch_again = |entry: &TreeEntry, _dest: &Path| -> Result<(), SyncError> {
        panic!("重复应用不应下载资产 {}", entry.path);
    };
    let second =
        apply_to_library(&local_root, &merged.snapshot, &local_snap, &mut fetch_again).unwrap();
    assert_eq!(second, ApplyReport::default());
    let after_second = snapshot(&local_root, false, Vec::new());
    assert_eq!(after_second.library.bytes, after_first.library.bytes);
    assert_eq!(after_second.tree_sha, after_first.tree_sha);
}
