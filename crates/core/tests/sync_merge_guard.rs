//! 合并上传守卫与中断续传回归：窗口期同 ID 新增/清空、不重复、普通协议幂等。

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::sync::{
    BoundedObject, ConditionalPut, LocalDirStorage, RemoteBatch, SyncStorage, VersionedBytes,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    CloudSyncAction, Filter, Fullfold, Patch, Sort,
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
        note: "guard".to_string(),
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


fn edit_b_copied_item(to_root: &Path, rel_dir: &Path, title: &str, body: &str) {
    let dir = to_root.join(rel_dir);
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
    value["title"] = serde_json::Value::String(title.to_string());
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    fs::write(dir.join("files/content.md"), body.as_bytes()).unwrap();
}

fn item_rel(from: &Fullfold, id: &str) -> PathBuf {
    item_dir(from, id)
        .strip_prefix(&from.info().root)
        .unwrap()
        .to_path_buf()
}

fn find_item_id(lib: &Fullfold, title: &str) -> String {
    lib.query(&Filter::default(), Sort::AddedDesc, 0, 200)
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.title == title)
        .unwrap_or_else(|| panic!("missing item title {title}"))
        .id
}

fn batch_item_ids(remote: &LocalDirStorage, device_id: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for key in remote.list("batches/").unwrap() {
        if !key.starts_with(&format!("batches/{device_id}/")) {
            continue;
        }
        let bytes = remote.get(&key).unwrap().unwrap();
        let batch: RemoteBatch = serde_json::from_slice(&bytes).unwrap();
        for change in batch.changes {
            ids.push(change.item_id);
        }
    }
    ids.sort();
    ids
}

#[test]
fn merge_upload_guard_rekeys_local_item_when_remote_adds_same_id() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a_root = root.path().join("a");
    let a = Fullfold::open_named(&a_root, Some("甲")).unwrap();
    let base_id = create_article(&a, "# 甲基线\n\n正文", "甲基线", 1, "https://example.test/base");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    // 另一台已加入甲云端图库的设备先离线创建同 ID 条目（尚未推送）。
    let a2 = Fullfold::open_named(root.path().join("a2"), Some("甲设备2")).unwrap();
    a2.sync_join(&remote).unwrap();
    let remote_item = create_article(
        &a2,
        "# 另一设备正文\n\n来自设备2",
        "另一设备新条目",
        2,
        "https://example.test/remote-new",
    );
    let rel = item_rel(&a2, &remote_item);

    // B 拥有相同 ID 的本机活跃版本，但此时云端尚不存在该 ID。
    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    copy_tree(&item_dir(&a2, &remote_item), &b_root.join(&rel));
    edit_b_copied_item(&b_root, &rel, "本机版本", "# B 本机版本\n\n本地正文");

    let cancel = AtomicBool::new(false);
    let dest_root = root.path().join("merged");
    let preview = b
        .cloud_sync_merge_preview_with_storage(&remote, &dest_root, "合并", &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(preview.direct_new, 1, "{preview:?}");
    assert_eq!(preview.upload_items, 1);
    b.cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {}).unwrap();
    let dest = Fullfold::open(&dest_root).unwrap();
    let dest_device = dest.sync_status().unwrap().device_id.unwrap();
    assert_eq!(dest.item(&remote_item).unwrap().title, "本机版本");

    // 设备 2 在窗口期把同 ID 新条目推到云端。
    run_sync(&a2, &remote);

    // 合并库上传前守卫应把本机待上传条目另存新 ID，同时保留云端新条目。
    run_sync(&dest, &remote);
    let remote_new_id = find_item_id(&dest, "另一设备新条目");
    let local_new_id = find_item_id(&dest, "本机版本");
    assert_eq!(remote_new_id, remote_item, "云端新条目保留原 ID");
    assert_ne!(local_new_id, remote_item, "本机版本另存新 ID");
    assert_eq!(dest.cloud_sync_status().unwrap().pending_changes, 0);
    let dest_batches = batch_item_ids(&remote, &dest_device);
    assert!(dest_batches.contains(&local_new_id), "{dest_batches:?}");
    assert!(!dest_batches.contains(&remote_item), "合并库不得覆盖远端同 ID: {dest_batches:?}");

    // 原设备同步后两边都在，条目未丢失、未重复。
    run_sync(&a, &remote);
    assert_eq!(a.item(&base_id).unwrap().title, "甲基线");
    assert_eq!(a.item(&remote_item).unwrap().title, "另一设备新条目");
    assert_eq!(a.item(&local_new_id).unwrap().title, "本机版本");
    assert_eq!(
        a.query(&Filter::default(), Sort::AddedDesc, 0, 200)
            .unwrap()
            .total,
        3
    );
}

#[test]
fn merge_upload_guard_rekeys_local_item_when_remote_updates_same_id_in_window() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a_root = root.path().join("a");
    let a = Fullfold::open_named(&a_root, Some("甲")).unwrap();
    let _ = create_article(&a, "# 甲基线\n\n正文", "甲基线", 1, "https://example.test/base");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    let a2 = Fullfold::open_named(root.path().join("a2"), Some("甲设备2")).unwrap();
    a2.sync_join(&remote).unwrap();
    let remote_item = create_article(
        &a2,
        "# 云端初版\n\n初版正文",
        "云端初版",
        2,
        "https://example.test/update-window",
    );
    let rel = item_rel(&a2, &remote_item);

    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    copy_tree(&item_dir(&a2, &remote_item), &b_root.join(&rel));
    edit_b_copied_item(&b_root, &rel, "本机版本", "# B 本机版本\n\n本地正文");

    let cancel = AtomicBool::new(false);
    let dest_root = root.path().join("merged");
    let preview = b
        .cloud_sync_merge_preview_with_storage(&remote, &dest_root, "合并", &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(preview.direct_new, 1, "{preview:?}");
    b.cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {}).unwrap();
    let dest = Fullfold::open(&dest_root).unwrap();
    let dest_device = dest.sync_status().unwrap().device_id.unwrap();

    // 上传窗口期：另一设备先 Create 同 ID，再对该 ID 连续 Update。
    run_sync(&a2, &remote);
    a2.patch(
        &remote_item,
        &Patch {
            title: Some("云端窗口更新".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    run_sync(&a2, &remote);

    // 合并库守卫应把本机待上传 Create 另存新 ID，拉取后保留云端 Update 的内容。
    run_sync(&dest, &remote);
    assert_eq!(
        dest.item(&remote_item).unwrap().title,
        "云端窗口更新",
        "云端 Update 不得被本机待上传版本覆盖"
    );
    let local_new_id = find_item_id(&dest, "本机版本");
    assert_ne!(local_new_id, remote_item);
    assert_eq!(dest.cloud_sync_status().unwrap().pending_changes, 0);
    let dest_batches = batch_item_ids(&remote, &dest_device);
    assert!(dest_batches.contains(&local_new_id), "{dest_batches:?}");
    assert!(!dest_batches.contains(&remote_item), "{dest_batches:?}");

    run_sync(&a, &remote);
    assert_eq!(a.item(&remote_item).unwrap().title, "云端窗口更新");
    assert_eq!(a.item(&local_new_id).unwrap().title, "本机版本");
}

#[test]
fn merge_upload_guard_rekeys_local_item_when_remote_creates_then_purges_same_id() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a_root = root.path().join("a");
    let a = Fullfold::open_named(&a_root, Some("甲")).unwrap();
    create_article(&a, "# 甲基线\n\n正文", "甲基线", 1, "https://example.test/base");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    let a2 = Fullfold::open_named(root.path().join("a2"), Some("甲设备2")).unwrap();
    a2.sync_join(&remote).unwrap();
    let remote_item = create_article(
        &a2,
        "# 云端短暂条目\n\n稍后清空",
        "云端短暂条目",
        2,
        "https://example.test/temp",
    );
    let rel = item_rel(&a2, &remote_item);

    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    copy_tree(&item_dir(&a2, &remote_item), &b_root.join(&rel));
    edit_b_copied_item(&b_root, &rel, "本机保留版本", "# B 保留版本\n\n不被清空");

    let cancel = AtomicBool::new(false);
    let dest_root = root.path().join("merged");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest_root, "合并", &cancel, &mut |_| {})
        .unwrap();
    b.cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {}).unwrap();
    let dest = Fullfold::open(&dest_root).unwrap();
    let dest_device = dest.sync_status().unwrap().device_id.unwrap();

    // 窗口期：另一设备创建再清空同 ID，云端历史留下 Create + Purge。
    run_sync(&a2, &remote);
    a2.trash(std::slice::from_ref(&remote_item)).unwrap();
    a2.empty_trash().unwrap();
    run_sync(&a2, &remote);
    assert!(a2.item(&remote_item).is_err());

    // 合并库上传前守卫必须为先 Create 后 Purge 的同 ID 另存新 ID，不能复活已清空 ID。
    run_sync(&dest, &remote);
    assert!(dest.item(&remote_item).is_err(), "历史清空 ID 不复活");
    let local_new_id = find_item_id(&dest, "本机保留版本");
    assert_ne!(local_new_id, remote_item);
    assert_eq!(dest.query(&Filter::default(), Sort::AddedDesc, 0, 200).unwrap().total, 2);
    assert_eq!(dest.cloud_sync_status().unwrap().pending_changes, 0);
    let dest_batches = batch_item_ids(&remote, &dest_device);
    assert!(dest_batches.contains(&local_new_id), "{dest_batches:?}");
    assert!(!dest_batches.contains(&remote_item), "{dest_batches:?}");

    run_sync(&a, &remote);
    assert!(a.item(&remote_item).is_err());
    assert_eq!(a.item(&local_new_id).unwrap().title, "本机保留版本");
    assert_eq!(a.query(&Filter::default(), Sort::AddedDesc, 0, 200).unwrap().total, 2);
}

struct FailOnceStorage {
    inner: LocalDirStorage,
    fail_batch_publish: AtomicBool,
}

impl SyncStorage for FailOnceStorage {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }

    fn get_bounded(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        if key.starts_with("batches/")
            && !self.fail_batch_publish.swap(true, Ordering::SeqCst)
        {
            return Err(fullfold_core::CoreError::Io(std::io::Error::other(
                "synthetic batch publish failure",
            )));
        }
        self.inner.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }

    fn get_with_version(
        &self,
        key: &str,
    ) -> fullfold_core::Result<Option<VersionedBytes>> {
        self.inner.get_with_version(key)
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

#[test]
fn merge_upload_interrupted_batch_resumes_same_library_without_duplicates() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a_root = root.path().join("a");
    let a = Fullfold::open_named(&a_root, Some("甲")).unwrap();
    create_article(&a, "# 甲基线\n\n正文", "甲基线", 1, "https://example.test/base");
    a.sync_enable().unwrap();
    run_sync(&a, &remote);

    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    let b_item = create_article(&b, "# 乙上传\n\n正文", "乙上传条目", 2, "https://example.test/b");
    let cancel = AtomicBool::new(false);
    let dest_root = root.path().join("merged");
    b.cloud_sync_merge_preview_with_storage(&remote, &dest_root, "合并", &cancel, &mut |_| {})
        .unwrap();
    b.cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {}).unwrap();
    let dest = Fullfold::open(&dest_root).unwrap();
    let dest_device = dest.sync_status().unwrap().device_id.unwrap();
    let status_before = dest.sync_status().unwrap();
    assert_eq!(status_before.pending_changes, 1);

    let fail_storage = FailOnceStorage {
        inner: LocalDirStorage::new(root.path().join("remote")),
        fail_batch_publish: AtomicBool::new(false),
    };
    let err = dest
        .cloud_sync_run_with_storage(
            &fail_storage,
            CloudSyncAction::SyncNow,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
    assert!(err.to_string().contains("synthetic"), "{err}");
    assert!(dest.sync_status().unwrap().inflight_seq.is_some());

    // 重新打开同一合并图库继续同步：幂等续传同一批次，不重复创建条目。
    drop(dest);
    let dest = Fullfold::open(&dest_root).unwrap();
    run_sync(&dest, &remote);
    assert_eq!(dest.cloud_sync_status().unwrap().pending_changes, 0);
    assert_eq!(dest.cloud_sync_status().unwrap().inflight_seq, None);
    let batches = batch_item_ids(&remote, &dest_device);
    assert_eq!(batches, vec![b_item.clone()], "只应有一个包含导入条目的批次");
    // 再次同步不新增批次或重复条目。
    run_sync(&dest, &remote);
    assert_eq!(batch_item_ids(&remote, &dest_device), batches);
    assert_eq!(dest.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().total, 2);

    run_sync(&a, &remote);
    assert_eq!(a.item(&b_item).unwrap().title, "乙上传条目");
    assert_eq!(a.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap().total, 2);
}
