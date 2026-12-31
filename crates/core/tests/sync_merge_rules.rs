//! 合并规则矩阵回归：同 ID 分叉/历史 Purge/回收站/文件夹路径/标签样式/本地字段剥离/幂等回滚。

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fullfold_core::sync::{LocalDirStorage, SyncStorage};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, CloudSyncMergeProgress, Filter, Fullfold, Patch, ScopeFilter, Sort,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(6, 6);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([seed.wrapping_add(x as u8), y as u8 * 17, 90, 255]);
    }
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = ((chunk[0] as u32) << 16)
            | ((chunk.get(1).copied().unwrap_or(0) as u32) << 8)
            | chunk.get(2).copied().unwrap_or(0) as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn article_payload(markdown: &str, title: &str, seed: u8, url: &str) -> CapturePayload {
    let inline = png_bytes(seed);
    let cover = png_bytes(seed.wrapping_add(1));
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", b64(&inline))),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", b64(&cover))),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<!doctype html><html><body><p>{markdown}</p></body></html>"),
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        tags: vec!["shared".to_string()],
        note: "merge".to_string(),
        ..Default::default()
    }
}

fn create_article(lib: &Fullfold, markdown: &str, title: &str, seed: u8, url: &str) -> String {
    lib.save_capture(&article_payload(markdown, title, seed, url), &mut |_| {})
        .unwrap()
        .items[0]
        .clone()
}

fn run_sync(lib: &Fullfold, remote: &LocalDirStorage) {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run_with_storage(
        remote,
        CloudSyncAction::SyncNow,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
}

fn item_dir(lib: &Fullfold, id: &str) -> PathBuf {
    let doc = lib.article(&id.to_string()).unwrap();
    let mut dir = doc.markdown_path.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().unwrap().to_path_buf();
    }
    dir
}

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in walkdir::WalkDir::new(src) {
        let entry = entry.unwrap();
        let rel = entry.path().strip_prefix(src).unwrap();
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).unwrap();
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn backup_item(lib: &Fullfold, id: &str, backup_root: &Path) -> PathBuf {
    let src = item_dir(lib, id);
    let rel = src.strip_prefix(&lib.info().root).unwrap().to_path_buf();
    copy_tree(&src, &backup_root.join(&rel));
    rel
}

fn copy_backup_to_library(backup_root: &Path, rel: &Path, dst_root: &Path) {
    copy_tree(&backup_root.join(rel), &dst_root.join(rel));
}

fn snapshot_tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(root).unwrap().to_string_lossy().to_string();
            if rel == ".fullfold/index.db"
                || rel == ".fullfold/index.db-wal"
                || rel == ".fullfold/index.db-shm"
            {
                continue;
            }
            out.push((rel, fs::read(entry.path()).unwrap()));
        }
    }
    out
}

fn assert_tree_eq(root: &Path, before: &[(String, Vec<u8>)], label: &str) {
    let after = snapshot_tree(root);
    assert_eq!(after, before, "{label}");
}

fn edit_json(path: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn active_titles(lib: &Fullfold) -> Vec<String> {
    let mut titles: Vec<String> = lib
        .query(&Filter::default(), Sort::AddedDesc, 0, 200)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.title)
        .collect();
    titles.sort();
    titles
}

#[test]
fn merge_rules_rekey_folders_tags_local_fields_and_purge_history() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a_root = root.path().join("a");
    let b_root = root.path().join("b");
    let backups = root.path().join("backups");

    // ---------- A 云端图库 ----------
    let a = Fullfold::open_named(&a_root, Some("甲云端")).unwrap();
    let a_shared = a.create_folder("共享", None).unwrap().id;
    a.set_folder_color(&a_shared, Some("#112233")).unwrap();
    for tag in ["shared", "newer_a", "newer_b", "tie"] {
        a.create_tag(tag, ScopeFilter::Clips).unwrap();
    }
    a.set_tag_style("newer_a", ScopeFilter::Clips, None, Some("#111111")).unwrap();
    a.set_tag_style("newer_b", ScopeFilter::Clips, None, Some("#222222")).unwrap();
    a.set_tag_style("tie", ScopeFilter::Clips, None, Some("#333333")).unwrap();

    let a_only = create_article(&a, "# A 独有\n\n甲库正文", "A 独有", 1, "https://example.test/a-only");
    let identical = create_article(&a, "# 相同\n\n同一条目", "完全相同", 2, "https://example.test/same");
    let conflict = create_article(&a, "# 云端版\n\n云端正文", "云端标题", 3, "https://example.test/conflict");
    let purged = create_article(&a, "# 已清空原稿\n\n历史条目", "已清空原稿", 4, "https://example.test/purged");
    let a_trashed = create_article(&a, "# 云端回收站旧稿\n\n正文", "云端回收站旧稿", 5, "https://example.test/a-trash");
    a.patch(
        &a_only,
        &Patch {
            folders: Some(vec![a_shared.clone()]),
            ..Default::default()
        },
    )
    .unwrap();
    a.patch(
        &identical,
        &Patch {
            folders: Some(vec![a_shared.clone()]),
            ..Default::default()
        },
    )
    .unwrap();

    let identical_rel = backup_item(&a, &identical, &backups);
    let conflict_rel = backup_item(&a, &conflict, &backups);
    let purged_rel = backup_item(&a, &purged, &backups);
    let a_trashed_rel = backup_item(&a, &a_trashed, &backups);

    a.sync_enable().unwrap();
    run_sync(&a, &remote);
    // 云端历史 Purge purged；a_trashed 留在云端回收站。
    a.trash(std::slice::from_ref(&purged)).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![purged.clone()]);
    run_sync(&a, &remote);
    a.trash(std::slice::from_ref(&a_trashed)).unwrap();
    run_sync(&a, &remote);
    assert!(a.item(&purged).is_err());
    assert!(a.trash_snapshot().unwrap().contains_key(&a_trashed));
    let a_library_json: serde_json::Value =
        serde_json::from_slice(&fs::read(a_root.join(".fullfold/library.json")).unwrap()).unwrap();
    let a_style_time = |key: &str| -> i64 {
        a_library_json["tag_styles"][key]["updated_at"].as_i64().unwrap()
    };
    let t_newer_a = a_style_time("newer_a");
    let t_newer_b = a_style_time("newer_b");
    let t_tie = a_style_time("tie");

    // ---------- B 本机图库 ----------
    let b = Fullfold::open_named(&b_root, Some("乙本机")).unwrap();
    let b_shared = b.create_folder("共享", None).unwrap().id;
    b.set_folder_color(&b_shared, Some("#445566")).unwrap();
    let b_clips_shared = b
        .create_folder_in("共享", None, ScopeFilter::Clips)
        .unwrap()
        .id;
    let b_parent = b.create_folder("新父", None).unwrap().id;
    let b_child = b.create_folder("子目录", Some(&b_parent)).unwrap().id;
    for tag in ["shared", "b-only", "newer_a", "newer_b", "tie"] {
        b.create_tag(tag, ScopeFilter::Clips).unwrap();
    }
    b.set_tag_style("newer_a", ScopeFilter::Clips, None, Some("#aaaaaa")).unwrap();
    b.set_tag_style("newer_b", ScopeFilter::Clips, None, Some("#bbbbbb")).unwrap();
    b.set_tag_style("b-only", ScopeFilter::Clips, None, Some("#cccccc")).unwrap();
    b.set_tag_style("tie", ScopeFilter::Clips, None, Some("#333333")).unwrap();

    let b_unique = create_article(
        &b,
        "# 本机独有\n\n乙库正文",
        "本机独有",
        6,
        "https://example.test/a-only",
    );
    b.patch(
        &b_unique,
        &Patch {
            folders: Some(vec![
                b_shared.clone(),
                b_clips_shared.clone(),
                b_parent.clone(),
                b_child.clone(),
            ]),
            tags: Some(vec!["shared".to_string(), "b-only".to_string()]),
            ..Default::default()
        },
    )
    .unwrap();
    let b_trash = create_article(&b, "# 乙回收站\n\n不并入", "乙回收站", 7, "https://example.test/b-trash");
    drop(b);

    // 把 A 的副本放入 B：完全相同、同 ID 冲突、历史 Purge 同 ID、云端回收站同 ID。
    copy_backup_to_library(&backups, &identical_rel, &b_root);
    copy_backup_to_library(&backups, &conflict_rel, &b_root);
    copy_backup_to_library(&backups, &purged_rel, &b_root);
    copy_backup_to_library(&backups, &a_trashed_rel, &b_root);
    // 相同条目在 B 使用同路径但不同 ID 的文件夹，映射后仍应视为完全一致跳过。
    edit_json(&b_root.join(&identical_rel).join("item.json"), |value| {
        value["folders"] = serde_json::json!([b_shared.clone()]);
    });
    let conflict_path = b_root.join(&conflict_rel);
    let conflict_item_json = conflict_path.join("item.json");
    let b_cover = {
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(&conflict_item_json).unwrap()).unwrap();
        value["cover"].as_str().unwrap().to_string()
    };
    edit_json(&conflict_item_json, |value| {
        value["title"] = serde_json::Value::String("本机标题（改）".to_string());
        value["source_path"] = serde_json::Value::String("/Users/alice/private/conflict.md".to_string());
        value["video_file"] = serde_json::Value::String("files/videos/v1.mp4".to_string());
    });
    fs::write(conflict_path.join("files/content.md"), "# 本机版\n\n乙库修改后的正文").unwrap();
    fs::write(conflict_path.join(&b_cover), b"local-cover-bytes-changed").unwrap();
    fs::create_dir_all(conflict_path.join("files/videos")).unwrap();
    fs::write(conflict_path.join("files/videos/v1.mp4"), b"video-original").unwrap();

    let unique_dir = {
        let tmp = Fullfold::open(&b_root).unwrap();
        let dir = item_dir(&tmp, &b_unique);
        drop(tmp);
        dir
    };
    edit_json(&unique_dir.join("item.json"), |value| {
        value["source_path"] = serde_json::Value::String("/Users/alice/secret/source.png".to_string());
        value["quiet_doc"] = serde_json::json!({
            "library": "quiet",
            "library_path": "/Users/alice/Quiet",
            "path": "/Users/alice/Quiet/doc.md"
        });
        value["video_file"] = serde_json::Value::String("files/local-video.mp4".to_string());
        value["live_photo_video"] = serde_json::Value::String("files/live.mov".to_string());
        value["videos"] = serde_json::json!([{
            "id": "v1",
            "page_url": "https://example.test/video",
            "file": "files/videos/v1.mp4",
            "bytes": 12345
        }]);
    });
    fs::create_dir_all(unique_dir.join("files/videos")).unwrap();
    fs::write(unique_dir.join("files/local-video.mp4"), b"local-video-bytes").unwrap();
    fs::write(unique_dir.join("files/live.mov"), b"live-bytes").unwrap();
    fs::write(unique_dir.join("files/videos/v1.mp4"), b"video-bytes").unwrap();

    // 覆盖 B 的标签样式时间，验证较新者胜、旧者保留云端、同时间墓碑优先。
    edit_json(&b_root.join(".fullfold/library.json"), |value| {
        value["tag_styles"]["newer_a"]["updated_at"] = serde_json::json!(t_newer_a + 100);
        value["tag_styles"]["newer_b"]["updated_at"] = serde_json::json!(t_newer_b - 100);
        value["tag_styles"]["b-only"]["updated_at"] = serde_json::json!(t_tie + 50);
        value["tag_styles"]["tie"]["updated_at"] = serde_json::json!(t_tie);
        value["tag_styles"]["tie"]["deleted_at"] = serde_json::json!(t_tie);
        value["tag_styles"]["tie"]["color"] = serde_json::Value::Null;
    });

    let b2 = Fullfold::open(&b_root).unwrap();
    b2.trash(std::slice::from_ref(&b_trash)).unwrap();
    let b_before = snapshot_tree(&b_root);
    let remote_before: Vec<String> = {
        let mut keys = remote.list("").unwrap();
        keys.sort();
        keys
    };

    let dest_root = root.path().join("merged");
    let cancel = AtomicBool::new(false);
    let preview = b2
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_root,
            "甲云端（合并）",
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(preview.cloud_active_items, 3, "{preview:?}");
    assert_eq!(preview.cloud_trashed_items, 1, "{preview:?}");
    assert_eq!(preview.source_active_items, 5, "{preview:?}");
    assert_eq!(preview.source_trashed_items, 1, "{preview:?}");
    assert_eq!(preview.direct_new, 1, "{preview:?}");
    assert_eq!(preview.same_id_conflict_rekey, 2, "{preview:?}");
    assert_eq!(preview.cloud_purged_rekey, 1, "{preview:?}");
    assert_eq!(preview.identical_skipped, 1, "{preview:?}");
    assert_eq!(preview.source_trash_skipped, 1, "{preview:?}");
    assert_eq!(preview.folders_reused, 1, "{preview:?}");
    assert_eq!(preview.folders_created, 3, "{preview:?}");
    assert_eq!(preview.tags_added, 1, "{preview:?}");
    assert_eq!(preview.tag_styles_changed, 3, "{preview:?}");
    assert_eq!(preview.suspected_duplicate_groups, 1, "{preview:?}");
    assert_eq!(preview.upload_items, 4, "{preview:?}");
    assert!(preview.upload_bytes > 0, "{preview:?}");
    assert!(preview.upload_batches >= 1, "{preview:?}");
    assert_eq!(preview.oversized_items, 0, "{preview:?}");
    let mut remote_after_preview = remote.list("").unwrap();
    remote_after_preview.sort();
    assert_eq!(remote_after_preview, remote_before, "预览不得写云端");
    assert_tree_eq(&b_root, &b_before, "预览不得改原图库");

    let result = b2
        .cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(result.imported_items, 4);
    assert_eq!(result.same_id_conflict_rekey, 2);
    assert_eq!(result.purged_rekey, 1);
    assert_eq!(result.skipped_identical, 1);
    assert_eq!(result.source_trash_skipped, 1);
    assert_eq!(result.source_library_name, "乙本机");
    assert_eq!(result.merge_library_name, "甲云端（合并）");
    assert_eq!(result.preview, preview);
    assert_tree_eq(&b_root, &b_before, "导入不得改原图库");
    let mut remote_after_apply = remote.list("").unwrap();
    remote_after_apply.sort();
    assert_eq!(remote_after_apply, remote_before, "合并准备不得写云端");

    let dest = Fullfold::open(&dest_root).unwrap();
    assert_eq!(dest.info().name, "甲云端（合并）");
    assert_eq!(
        dest.query(&Filter::default(), Sort::AddedDesc, 0, 200)
            .unwrap()
            .total,
        7,
        "A 活跃 3 + 导入 4"
    );
    assert_eq!(dest.item(&a_only).unwrap().title, "A 独有");
    assert_eq!(dest.item(&identical).unwrap().title, "完全相同");
    assert_eq!(dest.item(&conflict).unwrap().title, "云端标题");
    assert!(dest.item(&purged).is_err(), "历史 Purge ID 不复活");
    assert!(dest.item(&b_trash).is_err(), "B 回收站不并入");
    // 云端回收站原条目仍在回收站，B 活跃版本另存新 ID。
    assert!(dest.trash_snapshot().unwrap().contains_key(&a_trashed));
    let entries = dest
        .query(&Filter::default(), Sort::AddedDesc, 0, 200)
        .unwrap()
        .items;
    let conflict_new = entries
        .iter()
        .find(|item| item.title == "本机标题（改）")
        .expect("同 ID 冲突另存")
        .id
        .clone();
    assert_ne!(conflict_new, conflict);
    let purged_new = entries
        .iter()
        .find(|item| item.title == "已清空原稿")
        .expect("历史 Purge ID 另存")
        .id
        .clone();
    assert_ne!(purged_new, purged);
    let trash_new = entries
        .iter()
        .find(|item| item.title == "云端回收站旧稿")
        .expect("云端回收站同 ID 另存")
        .id
        .clone();
    assert_ne!(trash_new, a_trashed);

    // 正文与附件配对（新 ID 条目使用 B 版本的正文/封面字节，不指向旧附件）。
    let conflict_dir = item_dir(&dest, &conflict_new);
    let b_conflict_dir = b_root.join(&conflict_rel);
    assert_eq!(
        fs::read(conflict_dir.join("files/content.md")).unwrap(),
        fs::read(b_conflict_dir.join("files/content.md")).unwrap()
    );
    assert_eq!(
        fs::read(conflict_dir.join(&b_cover)).unwrap(),
        fs::read(b_conflict_dir.join(&b_cover)).unwrap()
    );
    let destroyed_old = conflict_dir.join("item.json").is_file();
    assert!(destroyed_old);
    // 本地字段不泄漏、视频原件不复制。
    for (item_id, dir) in [
        (&conflict_new, &conflict_dir),
        (&b_unique, &item_dir(&dest, &b_unique)),
    ] {
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
        assert_eq!(value["id"].as_str(), Some(item_id.as_str()));
        assert!(value["source_path"].is_null() || value.get("source_path").is_none());
        assert!(value["quiet_doc"].is_null() || value.get("quiet_doc").is_none());
        assert!(value["video_file"].is_null() || value.get("video_file").is_none());
        assert!(value["live_photo_video"].is_null() || value.get("live_photo_video").is_none());
        if let Some(videos) = value["videos"].as_array() {
            for video in videos {
                assert!(video["file"].is_null() || video.get("file").is_none());
                assert_eq!(video["bytes"].as_u64().unwrap_or(0), 0);
            }
        }
    }
    assert!(!item_dir(&dest, &b_unique).join("files/local-video.mp4").exists());
    assert!(!item_dir(&dest, &b_unique).join("files/live.mov").exists());
    assert!(!item_dir(&dest, &b_unique).join("files/videos/v1.mp4").exists());

    // 文件夹按路径+范围映射：同路径保留云端属性，新路径新建且父子映射正确。
    let library_json: serde_json::Value =
        serde_json::from_slice(&fs::read(dest_root.join(".fullfold/library.json")).unwrap()).unwrap();
    let folders = library_json["folders"].as_array().unwrap();
    assert_eq!(folders.len(), 4, "A 已有 1 + 新建 3: {folders:?}");
    let gallery_shared: Vec<&serde_json::Value> = folders
        .iter()
        .filter(|f| f["name"] == "共享" && f["scope"] == "gallery")
        .collect();
    assert_eq!(gallery_shared.len(), 1);
    assert_eq!(gallery_shared[0]["id"], serde_json::json!(a_shared));
    assert_eq!(gallery_shared[0]["color"], serde_json::json!("#112233"));
    let clips_shared = folders
        .iter()
        .find(|f| f["name"] == "共享" && f["scope"] == "clips")
        .unwrap();
    assert_ne!(clips_shared["id"], serde_json::json!(a_shared));
    assert_ne!(clips_shared["id"], serde_json::json!(b_clips_shared));
    let parent = folders
        .iter()
        .find(|f| f["name"] == "新父")
        .expect("新父文件夹");
    assert_ne!(parent["id"], serde_json::json!(b_parent));
    let child = folders
        .iter()
        .find(|f| f["name"] == "子目录")
        .expect("子目录文件夹");
    assert_ne!(child["id"], serde_json::json!(b_child));
    assert_eq!(child["parent"], parent["id"]);
    let unique_item = dest.item(&b_unique).unwrap();
    assert_eq!(unique_item.folders.len(), 4);
    assert!(unique_item.folders.contains(&parent["id"].as_str().unwrap().to_string()));
    assert!(unique_item.folders.contains(&child["id"].as_str().unwrap().to_string()));

    // 标签并集 + 样式较新者胜 + 时间相同墓碑优先。
    assert_eq!(
        library_json["clip_tags"],
        serde_json::json!(["b-only", "newer_a", "newer_b", "shared", "tie"])
    );
    assert_eq!(library_json["tag_styles"]["newer_a"]["color"], "#AAAAAA");
    assert_eq!(library_json["tag_styles"]["newer_b"]["color"], "#222222");
    assert_eq!(library_json["tag_styles"]["b-only"]["color"], "#CCCCCC");
    assert!(library_json["tag_styles"]["tie"]["deleted_at"].as_i64().is_some());

    // 待上传计数与 ready 元数据保留。
    let pending = dest.cloud_sync_pending_items(50).unwrap();
    assert_eq!(pending.total, 5, "4 条导入 + 1 条图库配置: {pending:?}");
    assert!(dest_root.join(".fullfold/merge/ready.json").is_file());
    assert!(dest_root.join(".fullfold/merge/plan.json").is_file());
    assert!(!dest_root.join(".fullfold/merge/in-progress").exists());
    assert!(!dest_root.join(".fullfold/merge/imported.log").exists());

    // 再次 apply 拒绝且不破坏 ready 状态。
    let again = b2
        .cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(again.to_string().contains("已完成准备"), "{again}");
    assert!(dest_root.join(".fullfold/merge/ready.json").is_file());

    // 上传后原设备收到全部新增，Purge ID 仍不复活。
    run_sync(&dest, &remote);
    assert_eq!(dest.cloud_sync_status().unwrap().pending_changes, 0);
    let a_reopen = Fullfold::open(&a_root).unwrap();
    run_sync(&a_reopen, &remote);
    assert!(a_reopen.item(&conflict_new).is_ok());
    assert!(a_reopen.item(&purged_new).is_ok());
    assert!(a_reopen.item(&trash_new).is_ok());
    assert!(a_reopen.item(&purged).is_err());
    assert_eq!(
        a_reopen
            .query(&Filter::default(), Sort::AddedDesc, 0, 200)
            .unwrap()
            .total,
        7
    );
    let mut titles = active_titles(&a_reopen);
    titles.sort();
    assert!(titles.contains(&"本机标题（改）".to_string()));
}

#[test]
fn merge_preview_rejects_missing_attachment_and_folder_corruption_and_cleans_staging() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    let _ = create_article(&a, "# A\n\n正文", "A 条目", 1, "https://example.test/a");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    // B 缺失封面附件：预览必须失败并清理 staging。
    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    let b_item = create_article(&b, "# B\n\n正文", "B 条目", 2, "https://example.test/b");
    let b_dir = item_dir(&b, &b_item);
    let cover = {
        let value: serde_json::Value =
            serde_json::from_slice(&fs::read(b_dir.join("item.json")).unwrap()).unwrap();
        value["cover"].as_str().unwrap().to_string()
    };
    drop(b);
    fs::remove_file(b_dir.join(&cover)).unwrap();
    let cancel = AtomicBool::new(false);
    let dest = root.path().join("dest-missing");
    let b = Fullfold::open(&b_root).unwrap();
    let err = b
        .cloud_sync_merge_preview_with_storage(&remote, &dest, "合并", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("缺少引用文件"), "{err}");
    assert!(!dest.exists(), "失败预览必须清理新建的 staging");
    let remote_keys_before = remote.list("").unwrap();

    // 损坏条目（item.json 非 JSON）在预览前扫描失败。
    let bad_root = root.path().join("bad");
    let bad = Fullfold::open_named(&bad_root, Some("坏库")).unwrap();
    let bad_item = create_article(&bad, "# bad\n\n正文", "坏条目", 3, "https://example.test/bad");
    let bad_dir = item_dir(&bad, &bad_item);
    drop(bad);
    fs::write(bad_dir.join("item.json"), b"{not json").unwrap();
    let bad = Fullfold::open(&bad_root).unwrap();
    let dest_bad = root.path().join("dest-bad");
    let err = bad
        .cloud_sync_merge_preview_with_storage(&remote, &dest_bad, "合并", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("无法读取"), "{err}");
    assert!(!dest_bad.exists());

    // 空文件夹名在预览阶段明确拒绝。
    let empty_name_root = root.path().join("empty-name");
    let empty_name = Fullfold::open_named(&empty_name_root, Some("空名")).unwrap();
    let _ = create_article(&empty_name, "# x\n\n正文", "空名库", 4, "https://example.test/x");
    drop(empty_name);
    edit_json(&empty_name_root.join(".fullfold/library.json"), |value| {
        value["folders"] = serde_json::json!([{
            "id": "fld_emptyname",
            "name": "   ",
            "scope": "gallery"
        }]);
    });
    let empty_name = Fullfold::open(&empty_name_root).unwrap();
    let dest_empty = root.path().join("dest-empty");
    let err = empty_name
        .cloud_sync_merge_preview_with_storage(&remote, &dest_empty, "合并", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("名称为空"), "{err}");
    assert!(!dest_empty.exists());

    // 源与目标同路径或嵌套必须拒绝。
    let err = b
        .cloud_sync_merge_preview_with_storage(&remote, &b_root, "合并", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("独立位置"), "{err}");
    let nested = b_root.join("nested");
    let err = b
        .cloud_sync_merge_preview_with_storage(&remote, &nested, "合并", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("独立位置"), "{err}");
    let sneaky = b_root.join("..").join("b").join("sub");
    let err = b
        .cloud_sync_merge_preview_with_storage(&remote, &sneaky, "合并", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("独立位置"), "{err}");
    assert_eq!(remote.list("").unwrap(), remote_keys_before, "失败预览不得写云端");
}

#[test]
fn merge_discard_requires_matching_marker_and_never_deletes_other_libraries() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    let _ = create_article(&a, "# A\n\n正文", "A", 1, "https://example.test/a");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);
    let b = Fullfold::open_named(root.path().join("b"), Some("乙")).unwrap();
    let _ = create_article(&b, "# B\n\n正文", "B", 2, "https://example.test/b");
    let cancel = AtomicBool::new(false);

    // 普通目录 / 用户图库没有 merge marker：拒绝且原样保留。
    let user_root = root.path().join("user");
    let user = Fullfold::open_named(&user_root, Some("用户库")).unwrap();
    let _ = create_article(&user, "# U\n\n正文", "用户条目", 3, "https://example.test/u");
    drop(user);
    let user_before = snapshot_tree(&user_root);
    assert!(fullfold_core::sync::merge_join::discard_merge_staging(&user_root).is_err());
    assert_tree_eq(&user_root, &user_before, "无 marker 不得删除用户库");
    let random = root.path().join("random");
    fs::create_dir_all(&random).unwrap();
    fs::write(random.join("keep.txt"), b"keep").unwrap();
    assert!(fullfold_core::sync::merge_join::discard_merge_staging(&random).is_err());
    assert!(random.join("keep.txt").is_file());

    // 伪造/不匹配的 marker 不能删除当前目录。
    let forged = root.path().join("forged");
    copy_tree(&user_root, &forged);
    let plan = serde_json::json!({
        "version": 1,
        "source_library_id": "lib_x",
        "source_library_name": "乙",
        "source_fingerprint": "x",
        "cloud_library_id": "lib_someone_else",
        "cloud_fingerprint": "y",
        "dest_name": "合并",
        "dest_created": true,
        "preview": {
            "source_library_name": "乙",
            "cloud_library_id": "lib_someone_else",
            "cloud_active_items": 0,
            "cloud_trashed_items": 0,
            "source_active_items": 0,
            "source_trashed_items": 0,
            "direct_new": 0,
            "same_id_conflict_rekey": 0,
            "cloud_purged_rekey": 0,
            "identical_skipped": 0,
            "source_trash_skipped": 0,
            "suspected_duplicate_groups": 0,
            "folders_reused": 0,
            "folders_created": 0,
            "tags_added": 0,
            "tag_styles_changed": 0,
            "upload_items": 0,
            "upload_bytes": 0,
            "upload_batches": 0,
            "oversized_items": 0
        }
    });
    fs::create_dir_all(forged.join(".fullfold/merge")).unwrap();
    fs::write(
        forged.join(".fullfold/merge/plan.json"),
        serde_json::to_vec_pretty(&plan).unwrap(),
    )
    .unwrap();
    let forged_before = snapshot_tree(&forged);
    assert!(fullfold_core::sync::merge_join::discard_merge_staging(&forged).is_err());
    assert_tree_eq(&forged, &forged_before, "marker 与库身份不一致不得删除");

    // 真正的预览暂存：丢弃后清理。
    let dest = root.path().join("staging");
    let _ = b
        .cloud_sync_merge_preview_with_storage(&remote, &dest, "合并", &cancel, &mut |_| {})
        .unwrap();
    // 重复预览同一 staging 必须拒绝且不破坏已有暂存。
    let again = b
        .cloud_sync_merge_preview_with_storage(&remote, &dest, "合并2", &cancel, &mut |_| {})
        .unwrap_err();
    assert!(again.to_string().contains("暂存") || again.to_string().contains("空"), "{again}");
    assert!(dest.join(".fullfold/merge/plan.json").is_file());
    fullfold_core::sync::merge_join::discard_merge_staging(&dest).unwrap();
    assert!(!dest.exists());
}

#[test]
fn merge_apply_source_change_cancel_and_interrupted_recovery() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    let _ = create_article(&a, "# A\n\n甲", "A", 1, "https://example.test/a");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    let b_item = create_article(&b, "# B 原稿\n\n乙正文", "B 条目", 2, "https://example.test/b");
    let cancel = AtomicBool::new(false);

    // 1) 预览后源图库变化：apply 拒绝并清理 staging，可重新预览。
    let dest1 = root.path().join("dest1");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest1, "合并1", &cancel, &mut |_| {})
        .unwrap();
    let b_dir = item_dir(&b, &b_item);
    fs::write(b_dir.join("files/content.md"), "# B 新稿\n\n改变了").unwrap();
    let err = b.cloud_sync_merge_apply(&dest1, &cancel, &mut |_| {}).unwrap_err();
    assert!(err.to_string().contains("原图库") && err.to_string().contains("重新预览"), "{err}");
    assert!(b.item(&b_item).is_ok(), "原库条目仍可用");
    assert!(!dest1.exists(), "变化拒绝后清理 staging");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest1, "合并1", &cancel, &mut |_| {})
        .unwrap();
    let result = b.cloud_sync_merge_apply(&dest1, &cancel, &mut |_| {}).unwrap();
    assert_eq!(result.imported_items, 1);

    // 2) 导入中途取消：回滚并清理 staging，保留原库。
    let dest2 = root.path().join("dest2");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest2, "合并2", &cancel, &mut |_| {})
        .unwrap();
    let cancel_mid = AtomicBool::new(false);
    let err = b
        .cloud_sync_merge_apply(&dest2, &cancel_mid, &mut |progress| {
            if matches!(progress, CloudSyncMergeProgress::Importing { .. }) {
                cancel_mid.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        })
        .unwrap_err();
    assert!(err.to_string().contains("取消"), "{err}");
    assert!(!dest2.exists(), "取消后清理 staging");
    assert!(b.item(&b_item).is_ok());

    // 3) 模拟上次进程在导入中崩溃：有 in-progress、备份、journal 与半成品目录。
    let dest3 = root.path().join("dest3");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest3, "合并3", &cancel, &mut |_| {})
        .unwrap();
    let meta = dest3.join(".fullfold");
    let merge = meta.join("merge");
    fs::copy(meta.join("library.json"), merge.join("cloud-library.json")).unwrap();
    fs::copy(meta.join("sync/state.db"), merge.join("cloud-state.db")).unwrap();
    let stale_rel = "stale_cap_partial";
    let stale_dir = dest3.join(stale_rel);
    fs::create_dir_all(&stale_dir).unwrap();
    fs::write(stale_dir.join("junk.txt"), b"partial").unwrap();
    fs::write(merge.join("imported.log"), format!("{stale_rel}\n")).unwrap();
    fs::write(merge.join("in-progress"), b"in-progress").unwrap();
    edit_json(&meta.join("library.json"), |value| {
        value["folders"].as_array_mut().unwrap().push(serde_json::json!({
            "id": "fld_half_apply",
            "name": "半成品文件夹",
            "scope": "gallery"
        }));
    });
    let result = b.cloud_sync_merge_apply(&dest3, &cancel, &mut |_| {}).unwrap();
    assert_eq!(result.imported_items, 1);
    assert!(!stale_dir.exists(), "回滚清理 journal 中半成品目录");
    let dest = Fullfold::open(&dest3).unwrap();
    let folders = dest.folders().unwrap();
    assert!(folders.iter().all(|f| f.name != "半成品文件夹"));
    let count = dest
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap()
        .total;
    assert_eq!(count, 2, "甲 1 + 乙导入 1，不重复");
    assert!(!merge.join("in-progress").exists());
    assert!(!merge.join("imported.log").exists());

    // 4) 预览后取消（开始前已置取消）：清理 staging。
    let dest4 = root.path().join("dest4");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest4, "合并4", &cancel, &mut |_| {})
        .unwrap();
    let pre_canceled = AtomicBool::new(true);
    let err = b
        .cloud_sync_merge_apply(&dest4, &pre_canceled, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("取消"), "{err}");
    assert!(!dest4.exists());
}

#[test]
fn merge_preview_rejects_unresolved_conflict_and_apply_checks_versions_and_dest_change() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote-a"));
    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    let _ = create_article(&a, "# A\n\n甲", "甲条目", 1, "https://example.test/a");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    // 构造 B 自己的同步标题冲突（同一图库两个设备）。
    let b1_root = root.path().join("b1");
    let b2_root = root.path().join("b2");
    let b1 = Fullfold::open_named(&b1_root, Some("乙")).unwrap();
    let b_item = create_article(&b1, "# 初版\n\n正文", "初版", 2, "https://example.test/b");
    b1.sync_enable().unwrap();
    fs::create_dir_all(b2_root.join(".fullfold")).unwrap();
    fs::copy(
        b1_root.join(".fullfold/library.json"),
        b2_root.join(".fullfold/library.json"),
    )
    .unwrap();
    let b2 = Fullfold::open(&b2_root).unwrap();
    b2.sync_enable().unwrap();
    let remote_b = LocalDirStorage::new(root.path().join("remote-b"));
    b1.sync_push(&remote_b).unwrap();
    b2.sync_pull(&remote_b).unwrap();
    b1.patch(
        &b_item,
        &Patch {
            title: Some("甲设备标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    b1.sync_push(&remote_b).unwrap();
    b2.patch(
        &b_item,
        &Patch {
            title: Some("乙设备标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let pull = b2.sync_pull(&remote_b).unwrap();
    assert!(pull.conflicts >= 1);
    let conflicts = b2.cloud_sync_conflicts().unwrap();
    assert!(!conflicts.is_empty(), "应存在未解决标题冲突: {conflicts:?}");

    let cancel = AtomicBool::new(false);
    let dest_conflict = root.path().join("dest-conflict");
    let err = b2
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_conflict,
            "合并",
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
    assert!(err.to_string().contains("未解决的同步冲突"), "{err}");
    assert!(!dest_conflict.exists());

    // 正常 B：预览后云端目标变化（dest 克隆库被外部加入条目）应拒绝重新预览。
    let plain_b = Fullfold::open_named(root.path().join("plain-b"), Some("乙平")).unwrap();
    let _ = create_article(&plain_b, "# B\n\n正文", "乙条目", 3, "https://example.test/b2");
    let dest_cloud = root.path().join("dest-cloud");
    plain_b
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_cloud,
            "合并",
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    // 直接修改暂存克隆库的 library.json 用户可见配置 → 指纹变化。
    edit_json(&dest_cloud.join(".fullfold/library.json"), |value| {
        value["clip_tags"] = serde_json::json!(["tampered"]);
    });
    let err = plain_b
        .cloud_sync_merge_apply(&dest_cloud, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("云端图库在预览后发生变化"), "{err}");
    assert!(!dest_cloud.exists(), "拒绝后清理失效 staging");

    // 计划版本不支持：拒绝且不按旧计划导入。
    let dest_version = root.path().join("dest-version");
    plain_b
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_version,
            "合并",
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    edit_json(&dest_version.join(".fullfold/merge/plan.json"), |value| {
        value["version"] = serde_json::json!(99);
    });
    let err = plain_b
        .cloud_sync_merge_apply(&dest_version, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("版本不受支持"), "{err}");
    edit_json(&dest_version.join(".fullfold/merge/plan.json"), |value| {
        value["version"] = serde_json::json!(1);
    });
    // ready 版本不支持同样拒绝。
    plain_b
        .cloud_sync_merge_apply(&dest_version, &cancel, &mut |_| {})
        .unwrap();
    edit_json(&dest_version.join(".fullfold/merge/ready.json"), |value| {
        value["version"] = serde_json::json!(42);
    });
    let err = plain_b
        .cloud_sync_merge_apply(&dest_version, &cancel, &mut |_| {})
        .unwrap_err();
    assert!(err.to_string().contains("版本不受支持"), "{err}");
    let dest = Fullfold::open(&dest_version).unwrap();
    assert_eq!(dest.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().total, 2);
}
