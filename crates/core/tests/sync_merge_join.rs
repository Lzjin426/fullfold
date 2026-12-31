//! 合并 M1 隔离回归：本地目录远端、临时图库，不接触真实云或用户数据。

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fullfold_core::sync::{LocalDirStorage, SyncStorage};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, CloudSyncMergeProgress, Filter, Fullfold, Patch, ScopeFilter,
    Sort,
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

fn run_sync(lib: &Fullfold, remote: &LocalDirStorage) {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run_with_storage(remote, CloudSyncAction::SyncNow, &cancel, &mut |_| {})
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

fn copy_item_tree(src: &Path, dst: &Path) {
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

fn copy_item_to(from: &Fullfold, to_root: &Path, id: &str) -> PathBuf {
    let src = item_dir(from, id);
    let rel = src.strip_prefix(&from.info().root).unwrap();
    let dst = to_root.join(rel);
    copy_item_tree(&src, &dst);
    dst
}

fn article_text(lib: &Fullfold, id: &str) -> String {
    let doc = lib.article(&id.to_string()).unwrap();
    fs::read_to_string(doc.markdown_path).unwrap()
}

fn reopen_and_write_body_at(lib_root: &Path, id: &str, title: &str, body: &str) {
    let lib = Fullfold::open(lib_root).unwrap();
    let dir = item_dir(&lib, id);
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
    value["title"] = serde_json::Value::String(title.to_string());
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    fs::write(dir.join("files/content.md"), body.as_bytes()).unwrap();
}

#[test]
fn merge_preview_apply_and_upload_preserves_both_sides_and_pairs_content() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a_root = root.path().join("lib_a");
    let b_root = root.path().join("lib_b");
    let a = Fullfold::open_named(&a_root, Some("设计资料")).unwrap();
    let _ = a.create_folder("共享", None).unwrap();
    let _ = a.create_tag("shared", ScopeFilter::Clips).unwrap();
    let _ = a.create_tag("a-only", ScopeFilter::Clips).unwrap();

    let a_only = a
        .save_capture(&article_payload("# A 独有\n\n甲库正文", "A 独有", 1, "https://example.test/a"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let identical = a
        .save_capture(&article_payload("# 相同\n\n同一条目", "完全一致", 2, "https://example.test/same"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let conflict = a
        .save_capture(&article_payload("# 云端版本\n\n云端正文与图", "云端标题", 3, "https://example.test/conflict"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let purged = a
        .save_capture(&article_payload("# 云端已清空\n\n原图", "已清空条目", 4, "https://example.test/purged"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let purged_rel = item_dir(&a, &purged)
        .strip_prefix(&a.info().root)
        .unwrap()
        .to_path_buf();
    let purged_backup = root.path().join("purged_backup");
    copy_item_tree(&item_dir(&a, &purged), &purged_backup);

    a.sync_enable().unwrap();
    run_sync(&a, &remote);
    // 云端清空 purged 条目（生成 v2 Purge 历史），推送到远端。
    a.trash(std::slice::from_ref(&purged)).unwrap();
    a.empty_trash().unwrap();
    run_sync(&a, &remote);
    assert!(a.item(&purged).is_err());
    let mut remote_before_merge: Vec<String> = remote.list("").unwrap();
    remote_before_merge.sort();

    // B：独立非空图库。放入 B 独有条目、完全相同副本、同 ID 改标题/正文副本、历史清空副本、回收站条目。
    let b = Fullfold::open_named(&b_root, Some("灵感收藏")).unwrap();
    let folder_shared_b = b.create_folder("共享", None).unwrap().id;
    let folder_new_b = b.create_folder("新文件夹", None).unwrap().id;
    let _ = b.create_tag("shared", ScopeFilter::Clips).unwrap();
    let _ = b.create_tag("b-only", ScopeFilter::Clips).unwrap();
    let b_unique = b
        .save_capture(&article_payload("# 本机独有\n\n乙库正文", "本机独有", 5, "https://example.test/b"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    b.patch(
        &b_unique,
        &Patch {
            folders: Some(vec![folder_shared_b, folder_new_b]),
            ..Default::default()
        },
    )
    .unwrap();
    let b_trash = b
        .save_capture(&article_payload("# 乙回收站\n\n不应合并", "乙回收站", 6, "https://example.test/b-trash"), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    drop(b);

    copy_item_to(&a, &b_root, &identical);
    let conflict_dir = copy_item_to(&a, &b_root, &conflict);
    {
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(conflict_dir.join("item.json")).unwrap()).unwrap();
        value["title"] = serde_json::Value::String("本机标题（改）".to_string());
        fs::write(conflict_dir.join("item.json"), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        fs::write(
            conflict_dir.join("files/content.md"),
            "# 本机版本\n\n乙库修改后的正文".as_bytes(),
        )
        .unwrap();
    }
    copy_item_tree(&purged_backup, &b_root.join(&purged_rel));

    let b = Fullfold::open(&b_root).unwrap();
    let b_unique_dir = item_dir(&b, &b_unique);
    fs::create_dir_all(b_unique_dir.join("files")).unwrap();
    fs::write(b_unique_dir.join("files/local-video.mp4"), b"fake-video-original").unwrap();
    b.trash(std::slice::from_ref(&b_trash)).unwrap();
    let b_before = snapshot_tree(&b_root);

    let dest_root = root.path().join("merged");
    let cancel = AtomicBool::new(false);
    let mut progress = Vec::new();
    let preview = b
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_root,
            "设计资料（合并）",
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert_eq!(preview.cloud_active_items, 3, "{preview:?}");
    assert_eq!(preview.cloud_trashed_items, 0, "{preview:?}");
    assert_eq!(preview.source_active_items, 4, "{preview:?}");
    assert_eq!(preview.source_trashed_items, 1, "{preview:?}");
    assert_eq!(preview.direct_new, 1, "{preview:?}");
    assert_eq!(preview.same_id_conflict_rekey, 1, "{preview:?}");
    assert_eq!(preview.cloud_purged_rekey, 1, "{preview:?}");
    assert_eq!(preview.identical_skipped, 1, "{preview:?}");
    assert_eq!(preview.source_trash_skipped, 1, "{preview:?}");
    assert_eq!(preview.folders_reused, 1, "{preview:?}");
    assert_eq!(preview.folders_created, 1, "{preview:?}");
    assert_eq!(preview.upload_items, 3, "{preview:?}");
    assert!(preview.upload_bytes > 0, "{preview:?}");
    assert!(preview.upload_batches >= 1, "{preview:?}");
    assert!(progress.iter().any(|p| matches!(p, CloudSyncMergeProgress::DownloadingCloud { .. })));
    let mut after_preview_remote: Vec<String> = remote.list("").unwrap();
    after_preview_remote.sort();
    assert_eq!(after_preview_remote, remote_before_merge, "预览不得写云端");
    assert_tree_eq(&b_root, &b_before, "预览不得改原图库");
    let dest = Fullfold::open(&dest_root).unwrap();
    let dest_count = dest.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().total;
    assert_eq!(dest_count, 3, "预览只下载 A，不导入 B");

    let mut apply_progress = Vec::new();
    let result = b
        .cloud_sync_merge_apply(&dest_root, &cancel, &mut |p| apply_progress.push(p))
        .unwrap();
    assert_eq!(result.imported_items, 3);
    assert_eq!(result.skipped_identical, 1);
    assert_eq!(result.same_id_conflict_rekey, 1);
    assert_eq!(result.purged_rekey, 1);
    assert_eq!(result.source_trash_skipped, 1);
    assert!(apply_progress.iter().any(|p| matches!(p, CloudSyncMergeProgress::Prepared)));
    let dest = Fullfold::open(&dest_root).unwrap();
    let count = dest.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().total;
    assert_eq!(count, 6, "A 3 + 导入 3");
    assert_eq!(dest.item(&a_only).unwrap().title, "A 独有");
    assert!(dest.item(&purged).is_err(), "历史清空 ID 不复活");
    assert!(dest.item(&b_trash).is_err(), "本机回收站不并入");
    let mut conflict_new = None;
    let mut purged_new = None;
    for item in dest.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().items {
        if item.title == "本机标题（改）" {
            conflict_new = Some(item.id.clone());
        }
        if item.title == "已清空条目" {
            purged_new = Some(item.id.clone());
        }
    }
    let conflict_new = conflict_new.expect("同 ID 冲突另存新条目");
    let purged_new = purged_new.expect("历史清空另存新条目");
    assert_ne!(conflict_new, conflict, "必须使用新 ID");
    assert_ne!(purged_new, purged, "必须使用新 ID");
    assert_eq!(article_text(&dest, &conflict_new), "# 本机版本\n\n乙库修改后的正文");
    assert_eq!(article_text(&dest, &purged_new), "# 云端已清空\n\n原图");
    let conflict_dir = item_dir(&dest, &conflict_new);
    let b_source_dir = item_dir(&b, &conflict);
    assert_eq!(
        fs::read(conflict_dir.join("files/content.md")).unwrap(),
        fs::read(b_source_dir.join("files/content.md")).unwrap()
    );
    assert!(!conflict_dir.join("files/local-video.mp4").exists(), "视频原件不复制");
    let dest_lib_json: serde_json::Value =
        serde_json::from_slice(&fs::read(dest_root.join(".fullfold/library.json")).unwrap()).unwrap();
    let folder_names: Vec<String> = dest_lib_json["folders"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(folder_names.iter().filter(|n| n.as_str() == "共享").count(), 1);
    assert!(folder_names.iter().any(|n| n == "新文件夹"));
    let pending = dest.cloud_sync_pending_items(50).unwrap();
    assert_eq!(pending.total, 4, "{pending:?}");
    assert!(pending.entries.iter().all(|e| e.kind != fullfold_core::CloudSyncPendingKind::Unknown));
    let mut remote_before_upload: Vec<String> = remote.list("").unwrap();
    remote_before_upload.sort();
    assert_eq!(remote_before_upload, remote_before_merge, "本机准备仍不得写云端");
    assert_tree_eq(&b_root, &b_before, "原图库保持完整不动");

    // 第二次选择后才上传：普通 v2 批次推送到 A 云端，原设备拉取到全部新增。
    run_sync(&dest, &remote);
    assert_eq!(dest.cloud_sync_status().unwrap().pending_changes, 0);
    let mut after_upload: Vec<String> = remote.list("").unwrap();
    after_upload.sort();
    assert_ne!(after_upload, remote_before_upload);
    let a_reopen = Fullfold::open(&a_root).unwrap();
    run_sync(&a_reopen, &remote);
    assert!(a_reopen.item(&conflict_new).is_ok());
    assert!(a_reopen.item(&purged_new).is_ok());
    assert_eq!(a_reopen.item(&a_only).unwrap().title, "A 独有");
    let post_count = a_reopen.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().total;
    assert_eq!(post_count, 6);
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
    if after == before {
        return;
    }
    let before_map: std::collections::BTreeMap<_, _> = before.iter().cloned().collect();
    let after_map: std::collections::BTreeMap<_, _> = after.iter().cloned().collect();
    let mut diffs = Vec::new();
    for (k, v) in &after_map {
        match before_map.get(k) {
            None => diffs.push(format!("新增 {k}")),
            Some(b) if b != v => diffs.push(format!("改变 {k}")),
            _ => {}
        }
    }
    for k in before_map.keys() {
        if !after_map.contains_key(k) {
            diffs.push(format!("删除 {k}"));
        }
    }
    panic!("{label}: {diffs:?}");
}
