//! T3 轻量只读目录、独立小预览与按需校验读取回归。
//!
//! 全部在隔离临时图库、临时缓存与本地目录模拟远端内执行；探针记录实际读写键与字节。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread;

use fullfold_core::sync::{
    BoundedObject, CatalogReader, ConditionalPut, LocalDirStorage, SyncStorage, VersionedBytes,
};
use fullfold_core::video::VideoClippingRequest;
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, CoreError,
    Fullfold, ImportSource, Patch,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes(seed: u8, size: u32) -> Vec<u8> {
    let mut image = RgbaImage::new(size, size);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 5),
            seed.wrapping_add(y as u8 * 7),
            160,
            255,
        ]);
    }
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64_encode(bytes))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn import_png(library: &Fullfold, name: &str, bytes: Vec<u8>) -> String {
    library
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone()
}

fn article_payload() -> CapturePayload {
    let inline_png = png_bytes(200, 12);
    let cover_png = png_bytes(201, 12);
    let markdown = "# 轻量读取文章\n\n目录正文独有内容，按需校验读取。";
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/t3-article".to_string(),
            title: "目录文章".to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/t3-inline.png".to_string(),
                alt: "配图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(data_url(&inline_png)),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/t3-cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(data_url(&cover_png)),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: "<!doctype html><html><body><p>正文</p></body></html>".to_string(),
            text: "目录正文独有内容".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..Default::default()
        }),
        tags: vec!["t3".to_string()],
        note: "t3 note".to_string(),
        ..Default::default()
    }
}

struct ProbeStorage<'a> {
    inner: &'a LocalDirStorage,
    gets: RefCell<Vec<(String, usize)>>,
    puts: RefCell<Vec<(String, usize)>>,
    lists: RefCell<Vec<String>>,
}

impl<'a> ProbeStorage<'a> {
    fn new(inner: &'a LocalDirStorage) -> Self {
        Self {
            inner,
            gets: RefCell::new(Vec::new()),
            puts: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
        }
    }
    fn clear(&self) {
        self.gets.borrow_mut().clear();
        self.puts.borrow_mut().clear();
        self.lists.borrow_mut().clear();
    }
    fn get_prefix(&self, prefix: &str) -> Vec<(String, usize)> {
        self.gets
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()
    }
    fn put_prefix(&self, prefix: &str) -> Vec<(String, usize)> {
        self.puts
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()
    }
    fn get_bytes(&self) -> usize {
        self.gets.borrow().iter().map(|(_, bytes)| bytes).sum()
    }
}

impl SyncStorage for ProbeStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        let value = self.inner.get(key)?;
        self.gets
            .borrow_mut()
            .push((key.to_string(), value.as_ref().map(Vec::len).unwrap_or(0)));
        Ok(value)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        let value = self.inner.get_bounded(key, max_bytes)?;
        let read = match &value {
            BoundedObject::Found(bytes) => bytes.len(),
            BoundedObject::TooLarge { bytes_read }
            | BoundedObject::Deferred { bytes_read } => *bytes_read as usize,
            BoundedObject::Missing => 0,
        };
        self.gets.borrow_mut().push((key.to_string(), read));
        Ok(value)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.puts.borrow_mut().push((key.to_string(), bytes.len()));
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.lists.borrow_mut().push(prefix.to_string());
        self.inner.list(prefix)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        let outcome = self.inner.put_if_version(key, bytes, expected_version)?;
        if matches!(outcome, ConditionalPut::Written { .. }) {
            self.puts.borrow_mut().push((key.to_string(), bytes.len()));
        }
        Ok(outcome)
    }
}

struct FailManifestOnce<'a> {
    inner: &'a LocalDirStorage,
    failed: Cell<bool>,
}

impl SyncStorage for FailManifestOnce<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        if key == "catalog/manifest.json" && !self.failed.replace(true) {
            return Err(CoreError::Io(std::io::Error::other(
                "injected catalog manifest publish failure",
            )));
        }
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        if key == "catalog/manifest.json" && !self.failed.replace(true) {
            return Err(CoreError::Io(std::io::Error::other(
                "injected catalog manifest publish failure",
            )));
        }
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

struct NoConditionalStorage<'a> {
    inner: &'a LocalDirStorage,
    puts: RefCell<Vec<String>>,
}

impl SyncStorage for NoConditionalStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.puts.borrow_mut().push(key.to_string());
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
}

fn catalog_live_bytes(remote: &LocalDirStorage) -> usize {
    let manifest = remote.get("catalog/manifest.json").unwrap().unwrap();
    let value: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    let mut total = manifest.len();
    for page in value["pages"].as_array().unwrap() {
        total += page["bytes"].as_u64().unwrap() as usize;
    }
    total
}

fn cache_owned_dir(cache_root: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(cache_root).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        if path.is_dir() && path.join(".owner").is_file() {
            return Some(path);
        }
    }
    None
}

fn open_sorted(slice: &fullfold_core::sync::CatalogSlice) -> bool {
    slice.items.windows(2).all(|pair| {
        pair[0].entry.added_at_ms > pair[1].entry.added_at_ms
            || (pair[0].entry.added_at_ms == pair[1].entry.added_at_ms
                && pair[0].entry.id > pair[1].entry.id)
    })
}

#[test]
fn read_only_recent_catalog_reads_only_needed_pages_previews_and_verifies_on_demand_objects() {
    let root = tempfile::tempdir().unwrap();
    let lib = root.path().join("lib");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib, "install-t3-reader").unwrap();
    library.sync_enable().unwrap();
    let mut image_bytes = BTreeMap::new();
    for index in 0..65u8 {
        let bytes = png_bytes(index, 8);
        let id = import_png(&library, &format!("img-{index}.png"), bytes.clone());
        image_bytes.insert(id, bytes);
    }
    let article_id = library
        .save_capture(&article_payload(), &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let video_id = library
        .save_video_clipping(&VideoClippingRequest {
            page_url: "https://example.test/no-poster-video".to_string(),
            media_url: None,
            title: "空预览视频".to_string(),
            poster: None,
            platform: Some("generic".to_string()),
            captured_at: None,
            duration_ms: Some(3000),
            expected_bytes: Some(1000),
            tags: Vec::new(),
            folders: Vec::new(),
            private_url: None,
        })
        .unwrap()
        .id;
    let counts = library.counts().unwrap();
    let pending = library.sync_status().unwrap().pending_changes;
    assert_eq!(counts.all, 67, "active={} pending={pending}", counts.all);
    assert_eq!(pending, 67);
    assert_eq!(library.sync_push(&remote).unwrap().changes, 67);
    let library_id = library.info().id;

    let cache = root.path().join("reader-cache");
    let probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&probe, &library_id, &cache);
    let recent = reader.open_recent().unwrap();
    assert_eq!(recent.items.len(), 30);
    assert!(recent.next_cursor.is_some());
    assert!(open_sorted(&recent));
    assert!(probe.puts.borrow().is_empty());
    assert!(probe.lists.borrow().is_empty());
    assert_eq!(
        probe.get_prefix("attachments/").len(),
        0,
        "首次打开不得抓原件"
    );
    assert_eq!(probe.get_prefix("batches/").len(), 0, "不得重放历史批次");
    assert_eq!(probe.get_prefix("devices/").len(), 0, "不得注册/读取写设备");
    assert_eq!(probe.get_prefix("catalog/members/").len(), 0);
    let manifest_gets = probe.get_prefix("catalog/manifest.json");
    assert_eq!(manifest_gets.len(), 1);
    let remote_manifest = remote.get("catalog/manifest.json").unwrap().unwrap();
    let manifest_value: serde_json::Value = serde_json::from_slice(&remote_manifest).unwrap();
    let first_page_key = manifest_value["pages"][0]["key"]
        .as_str()
        .unwrap()
        .to_string();
    let first_page_len = manifest_value["pages"][0]["bytes"].as_u64().unwrap() as usize;
    let page_gets = probe.get_prefix("catalog/pages/");
    assert_eq!(page_gets.len(), 1);
    assert_eq!(page_gets[0], (first_page_key.clone(), first_page_len));
    let previews_needed = recent
        .items
        .iter()
        .filter(|item| item.entry.preview.is_some())
        .count();
    assert!(
        previews_needed >= 28,
        "仅空预览视频可缺预览：{previews_needed}"
    );
    let mut expected_gets = vec![
        ("catalog/manifest.json".to_string(), remote_manifest.len()),
        (first_page_key.clone(), first_page_len),
    ];
    for item in &recent.items {
        if let Some(preview) = &item.entry.preview {
            let remote_preview = remote.get(&preview.key).unwrap().unwrap();
            assert_eq!(remote_preview.len() as u64, preview.bytes);
            assert_eq!(sha256_hex(&remote_preview), preview.sha256);
            expected_gets.push((preview.key.clone(), remote_preview.len()));
        }
    }
    assert_eq!(
        *probe.gets.borrow(),
        expected_gets,
        "首次打开只应读清单+最近一页+对应预览，并记录逐键真实字节"
    );

    let video_item = recent
        .items
        .iter()
        .find(|item| item.entry.id == video_id)
        .expect("空预览视频应在最近 30 条内");
    assert!(video_item.entry.preview.is_none());
    assert!(video_item.preview.is_none());
    let article_item = recent
        .items
        .iter()
        .find(|item| item.entry.id == article_id)
        .expect("文章应在最近 30 条内");
    assert!(article_item.entry.preview.is_some());
    assert!(article_item.entry.body.is_some());
    assert!(!article_item.entry.media.is_empty());

    // 按需读取文章正文：首次读远端附件并校验，第二次命中本机缓存，不读更多远端。
    probe.clear();
    let body = reader.read_body(&article_item.entry).unwrap();
    let body_text = String::from_utf8(body.clone()).unwrap();
    assert!(body_text.contains("目录正文独有内容"), "{body_text}");
    assert_eq!(probe.get_prefix("attachments/").len(), 1);
    assert_eq!(probe.get_prefix("batches/").len(), 0);
    assert!(probe.puts.borrow().is_empty());
    probe.clear();
    assert_eq!(reader.read_body(&article_item.entry).unwrap(), body);
    assert!(probe.gets.borrow().is_empty(), "缓存命中不应再请求远端");

    // 本机缓存被写坏：不调用 clear_cache，读取自动忽略坏缓存并重新取回远端校验后的内容。
    let cached_body_path = cache_owned_dir(&cache)
        .unwrap()
        .join("objects")
        .join(&article_item.entry.body.as_ref().unwrap().sha256);
    fs::write(&cached_body_path, b"corrupted-cache-body").unwrap();
    probe.clear();
    assert_eq!(reader.read_body(&article_item.entry).unwrap(), body);
    assert_eq!(
        probe.get_prefix("attachments/").len(),
        1,
        "坏缓存必须自动重取远端附件"
    );
    probe.clear();
    assert_eq!(reader.read_body(&article_item.entry).unwrap(), body);
    assert!(probe.gets.borrow().is_empty(), "自愈后缓存应重新命中");

    // 按需读取图片原件，校验 SHA/长度；本机缓存清理不传播远端删除。
    let image_item = recent
        .items
        .iter()
        .find(|item| image_bytes.contains_key(&item.entry.id))
        .expect("最近 30 条内应有图片");
    let original = &image_item.entry.media[0];
    probe.clear();
    let media = reader.read_media(original).unwrap();
    assert_eq!(media, *image_bytes.get(&image_item.entry.id).unwrap());
    assert_eq!(sha256_hex(&media), original.sha256);
    assert_eq!(probe.get_prefix("attachments/").len(), 1);
    let attachments_before = remote.list("attachments/").unwrap();
    probe.clear();
    reader.clear_cache().unwrap();
    assert!(cache.is_dir(), "清理不得删除调用方缓存根目录");
    assert_eq!(
        fs::read_dir(&cache).unwrap().count(),
        0,
        "自有缓存内容应清空"
    );
    assert!(probe.gets.borrow().is_empty());
    assert!(probe.puts.borrow().is_empty());
    assert!(probe.lists.borrow().is_empty());
    assert_eq!(remote.list("attachments/").unwrap(), attachments_before);
    probe.clear();
    assert_eq!(reader.read_media(original).unwrap(), media);
    assert_eq!(
        probe.get_prefix("attachments/").len(),
        1,
        "清缓存后按需重新取回"
    );
    assert!(probe.puts.borrow().is_empty());

    // 目录页缓存损坏自愈：不调用 clear_cache，只重取坏页。
    reader.open_recent().unwrap();
    let page_filename = first_page_key.rsplit('/').next().unwrap();
    let cached_page_path = cache_owned_dir(&cache)
        .unwrap()
        .join("pages")
        .join(page_filename);
    fs::write(&cached_page_path, b"corrupted-page-cache").unwrap();
    let heal_probe = ProbeStorage::new(&remote);
    let healer = CatalogReader::new(&heal_probe, &library_id, &cache);
    let healed = healer.open_recent().unwrap();
    assert_eq!(healed.items.len(), 30);
    assert_eq!(heal_probe.get_prefix("catalog/pages/").len(), 1);
    assert_eq!(heal_probe.get_prefix("catalog/previews/").len(), 0);

    // 远端正文被篡改：清缓存后按需读取必须报校验失败；恢复远端后无需清缓存即可重读成功。
    let body_key = article_item.entry.body.as_ref().unwrap().key.clone();
    let body_path = remote.root().join(&body_key);
    let body_backup = fs::read(&body_path).unwrap();
    reader.clear_cache().unwrap();
    fs::write(&body_path, b"tampered-body-bytes").unwrap();
    let err = reader
        .read_body(&article_item.entry)
        .unwrap_err()
        .to_string();
    assert!(err.contains("校验失败"), "{err}");
    fs::write(&body_path, &body_backup).unwrap();
    assert_eq!(reader.read_body(&article_item.entry).unwrap(), body);

    // 分页：新开只读访问器与缓存，按 20 条翻完全部 67 条，顺序稳定无重复。
    let cache_paged = root.path().join("reader-paged");
    let paged_probe = ProbeStorage::new(&remote);
    let paged = CatalogReader::new(&paged_probe, &library_id, &cache_paged);
    let mut all_ids = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..8 {
        let page = paged.open_page(cursor.as_deref(), 20).unwrap();
        if page.items.is_empty() {
            break;
        }
        assert!(page.items.len() <= 20);
        for item in &page.items {
            assert!(item.entry.preview.is_some() || item.entry.id == video_id);
        }
        all_ids.extend(page.items.into_iter().map(|item| item.entry.id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(all_ids.len(), 67);
    let mut unique = all_ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 67);
    assert!(paged_probe.puts.borrow().is_empty());
    assert!(paged_probe.lists.borrow().is_empty());
    assert_eq!(paged_probe.get_prefix("attachments/").len(), 0);
    assert_eq!(paged_probe.get_prefix("batches/").len(), 0);
    assert_eq!(
        paged_probe.get_prefix("catalog/pages/").len(),
        3,
        "67 条分 3 页且每页只读一次"
    );
    assert_eq!(
        paged_probe.get_prefix("catalog/manifest.json").len(),
        4,
        "4 次 open_page 各读一次清单"
    );
    assert!(paged_probe.get_bytes() > 0);
}

/// 确定性并发探针：两个写端都先从旧清单完成读取，再放行各自的条件提交。
struct InterleaveStorage<'a> {
    inner: &'a LocalDirStorage,
    barrier: Arc<Barrier>,
    hold_manifest_read: AtomicBool,
}

impl<'a> InterleaveStorage<'a> {
    fn new(inner: &'a LocalDirStorage, barrier: Arc<Barrier>) -> Self {
        Self {
            inner,
            barrier,
            hold_manifest_read: AtomicBool::new(true),
        }
    }
}

impl SyncStorage for InterleaveStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn get_with_version(&self, key: &str) -> fullfold_core::Result<Option<VersionedBytes>> {
        let value = self.inner.get_with_version(key)?;
        if key == "catalog/manifest.json" && self.hold_manifest_read.swap(false, Ordering::SeqCst) {
            // 两个写端都持有旧清单版本后才一起继续，随后条件提交真正交错。
            self.barrier.wait();
        }
        Ok(value)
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

fn open_two_writer_library(root: &Path) -> (Fullfold, Fullfold, LocalDirStorage, String) {
    let lib_a = root.join("lib_a");
    let lib_b = root.join("lib_b");
    let remote = LocalDirStorage::new(root.join("remote"));
    let a = Fullfold::open_with_sync_install_id(&lib_a, "install-t3-writer-a").unwrap();
    fs::create_dir_all(lib_b.join(".fullfold")).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        lib_b.join(".fullfold").join("library.json"),
    )
    .unwrap();
    let b = Fullfold::open_with_sync_install_id(&lib_b, "install-t3-writer-b").unwrap();
    a.sync_enable().unwrap();
    b.sync_enable().unwrap();
    for index in 0..35u8 {
        import_png(&a, &format!("writers-{index}.png"), png_bytes(index, 8));
    }
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let library_id = a.info().id;
    (a, b, remote, library_id)
}

fn all_catalog_entries(
    remote: &LocalDirStorage,
    library_id: &str,
    cache: &Path,
) -> BTreeMap<String, fullfold_core::sync::CatalogEntry> {
    let reader = CatalogReader::new(remote, library_id, cache);
    let slice = reader.open_page(None, 100).unwrap();
    slice
        .items
        .into_iter()
        .map(|item| (item.entry.id.clone(), item.entry))
        .collect()
}

fn run_interleaved_publish(same_page: bool) -> BTreeMap<String, fullfold_core::sync::CatalogEntry> {
    let root = tempfile::tempdir().unwrap();
    let (a, b, remote, library_id) = open_two_writer_library(root.path());
    let seed_reader = CatalogReader::new(&remote, &library_id, &root.path().join("seed-cache"));
    let first_page = seed_reader.open_recent().unwrap();
    let page0_ids: Vec<String> = first_page
        .items
        .iter()
        .map(|item| item.entry.id.clone())
        .collect();
    let page1_ids: Vec<String> = if same_page {
        Vec::new()
    } else {
        let rest = seed_reader
            .open_page(first_page.next_cursor.as_deref(), 30)
            .unwrap();
        rest.items
            .iter()
            .map(|item| item.entry.id.clone())
            .collect()
    };
    let id_a = page0_ids[0].clone();
    let id_b = if same_page {
        page0_ids[1].clone()
    } else {
        page1_ids[0].clone()
    };
    a.patch(
        &id_a,
        &Patch {
            title: Some("并发甲改".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    b.patch(
        &id_b,
        &Patch {
            title: Some("并发乙改".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let storage_a = InterleaveStorage::new(&remote, barrier.clone());
    let storage_b = InterleaveStorage::new(&remote, barrier.clone());
    let (push_a, push_b) = thread::scope(|scope| {
        let handle_a = scope.spawn(|| a.sync_push(&storage_a));
        let handle_b = scope.spawn(|| b.sync_push(&storage_b));
        (
            handle_a.join().unwrap().unwrap(),
            handle_b.join().unwrap().unwrap(),
        )
    });
    assert_eq!(push_a.changes, 1);
    assert_eq!(push_b.changes, 1);
    let entries = all_catalog_entries(&remote, &library_id, &root.path().join("verify-cache"));
    assert_eq!(entries.len(), 35, "并发发布后不得丢失或重复条目");
    assert_eq!(entries[&id_a].title, "并发甲改");
    assert_eq!(entries[&id_b].title, "并发乙改");
    entries
}

#[test]
fn interleaved_concurrent_publishers_same_page_both_changes_survive() {
    let _ = run_interleaved_publish(true);
}

#[test]
fn interleaved_concurrent_publishers_different_pages_both_changes_survive() {
    let _ = run_interleaved_publish(false);
}

fn catalog_fixture(
    root: &Path,
) -> (
    LocalDirStorage,
    String,
    fullfold_core::sync::CatalogEntry,
    Vec<u8>,
) {
    let lib = root.join("lib");
    let remote = LocalDirStorage::new(root.join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib, "install-cache-safety").unwrap();
    library.sync_enable().unwrap();
    library
        .save_capture(&article_payload(), &mut |_| {})
        .unwrap();
    library.sync_push(&remote).unwrap();
    let library_id = library.info().id;
    let seed_cache = root.join("seed-cache");
    let reader = CatalogReader::new(&remote, &library_id, &seed_cache);
    let entry = reader
        .open_recent()
        .unwrap()
        .items
        .into_iter()
        .next()
        .unwrap()
        .entry;
    let body = reader.read_body(&entry).unwrap();
    (remote, library_id, entry, body)
}

#[test]
fn cache_clear_touches_only_owned_files_and_file_or_link_layouts_never_followed() {
    let root = tempfile::tempdir().unwrap();
    let (remote, library_id, article, body) = catalog_fixture(root.path());

    // 混合目录：清理只清自有缓存，根内无关文件/目录与旧布局占位全部保留，零远端操作。
    let cache = root.path().join("mixed-cache");
    fs::create_dir_all(cache.join("keep-dir")).unwrap();
    fs::create_dir_all(cache.join("pages")).unwrap();
    fs::write(cache.join("keep.txt"), b"unrelated-file").unwrap();
    fs::write(
        cache.join("keep-dir").join("nested.txt"),
        b"unrelated-nested",
    )
    .unwrap();
    fs::write(cache.join("pages").join("old-layout.txt"), b"unrelated-old").unwrap();
    let probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&probe, &library_id, &cache);
    assert_eq!(reader.open_recent().unwrap().items.len(), 1);
    assert_eq!(reader.read_body(&article).unwrap(), body);
    let own = cache_owned_dir(&cache).expect("读取后应创建自有缓存目录");
    assert!(own.join("pages").is_dir() && own.join("objects").is_dir());
    probe.clear();
    reader.clear_cache().unwrap();
    assert!(probe.gets.borrow().is_empty());
    assert!(probe.puts.borrow().is_empty());
    assert!(probe.lists.borrow().is_empty());
    assert!(cache_owned_dir(&cache).is_none(), "自有缓存内容应清空");
    assert_eq!(fs::read(cache.join("keep.txt")).unwrap(), b"unrelated-file");
    assert_eq!(
        fs::read(cache.join("keep-dir").join("nested.txt")).unwrap(),
        b"unrelated-nested"
    );
    assert_eq!(
        fs::read(cache.join("pages").join("old-layout.txt")).unwrap(),
        b"unrelated-old"
    );

    // 缓存根误传为普通文件：不得删除/写入/覆盖该文件，也不得向远端写入。
    let mistaken = root.path().join("mistaken-cache-file");
    fs::write(&mistaken, b"not-a-cache-directory").unwrap();
    let file_probe = ProbeStorage::new(&remote);
    let file_reader = CatalogReader::new(&file_probe, &library_id, &mistaken);
    assert!(file_reader.open_recent().is_err());
    assert!(file_reader.clear_cache().is_err());
    assert_eq!(fs::read(&mistaken).unwrap(), b"not-a-cache-directory");
    assert!(file_probe.puts.borrow().is_empty());
    assert!(file_probe.lists.borrow().is_empty());
    assert!(file_probe.get_prefix("attachments/").is_empty());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        // 缓存根是外部目录链接：读写/清理拒绝且外部目标完全不变。
        let ext_root = root.path().join("external-root-target");
        fs::create_dir_all(&ext_root).unwrap();
        fs::write(ext_root.join("sentinel.txt"), b"root-target").unwrap();
        let link_root = root.path().join("linked-cache-root");
        symlink(&ext_root, &link_root).unwrap();
        let probe = ProbeStorage::new(&remote);
        let reader = CatalogReader::new(&probe, &library_id, &link_root);
        assert!(reader.open_recent().is_err());
        assert!(reader.clear_cache().is_err());
        assert!(
            fs::symlink_metadata(&link_root)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read(ext_root.join("sentinel.txt")).unwrap(),
            b"root-target"
        );
        assert_eq!(fs::read_dir(&ext_root).unwrap().count(), 1);
        assert!(probe.puts.borrow().is_empty() && probe.lists.borrow().is_empty());

        // 中间目录 pages 链接：不读取/不删除链接目标，清理拒绝且保留链接与目标。
        let cache = root.path().join("pages-link-cache");
        let reader = CatalogReader::new(&remote, &library_id, &cache);
        reader.open_recent().unwrap();
        let own = cache_owned_dir(&cache).unwrap();
        fs::remove_dir_all(own.join("pages")).unwrap();
        let ext_pages = root.path().join("external-pages-target");
        fs::create_dir_all(&ext_pages).unwrap();
        fs::write(ext_pages.join("sentinel-pages"), b"pages-target").unwrap();
        symlink(&ext_pages, own.join("pages")).unwrap();
        let probe = ProbeStorage::new(&remote);
        let linked = CatalogReader::new(&probe, &library_id, &cache);
        assert!(linked.open_recent().is_err());
        assert!(linked.clear_cache().is_err());
        assert_eq!(
            fs::read(ext_pages.join("sentinel-pages")).unwrap(),
            b"pages-target"
        );
        assert_eq!(fs::read_dir(&ext_pages).unwrap().count(), 1);
        assert!(
            fs::symlink_metadata(own.join("pages"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(probe.puts.borrow().is_empty() && probe.lists.borrow().is_empty());

        // 中间目录 objects 链接：按需读取拒绝，链接目标文件不变，清理拒绝。
        let cache = root.path().join("objects-link-cache");
        let reader = CatalogReader::new(&remote, &library_id, &cache);
        reader.open_recent().unwrap();
        let body_reloaded = reader.read_body(&article).unwrap();
        assert_eq!(body_reloaded, body);
        let own = cache_owned_dir(&cache).unwrap();
        fs::remove_dir_all(own.join("objects")).unwrap();
        let ext_objects = root.path().join("external-objects-target");
        fs::create_dir_all(&ext_objects).unwrap();
        let body_sha = article.body.as_ref().unwrap().sha256.as_str();
        fs::write(ext_objects.join(body_sha), b"external-object-payload").unwrap();
        symlink(&ext_objects, own.join("objects")).unwrap();
        let probe = ProbeStorage::new(&remote);
        let linked = CatalogReader::new(&probe, &library_id, &cache);
        assert!(linked.read_body(&article).is_err());
        assert!(linked.clear_cache().is_err());
        assert_eq!(
            fs::read(ext_objects.join(body_sha)).unwrap(),
            b"external-object-payload"
        );
        assert!(
            fs::symlink_metadata(own.join("objects"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(probe.puts.borrow().is_empty() && probe.lists.borrow().is_empty());

        // 末端缓存文件是链接：不读取链接目标，清理拒绝且目标/其他自有缓存均不被删。
        let cache = root.path().join("leaf-link-cache");
        let reader = CatalogReader::new(&remote, &library_id, &cache);
        reader.open_recent().unwrap();
        assert_eq!(reader.read_body(&article).unwrap(), body);
        let own = cache_owned_dir(&cache).unwrap();
        let leaf = own.join("objects").join(body_sha);
        fs::remove_file(&leaf).unwrap();
        let ext_leaf = root.path().join("external-leaf-target");
        fs::write(&ext_leaf, &body).unwrap();
        symlink(&ext_leaf, &leaf).unwrap();
        let before_clear: Vec<PathBuf> = fs::read_dir(own.join("pages"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        let probe = ProbeStorage::new(&remote);
        let linked = CatalogReader::new(&probe, &library_id, &cache);
        assert!(linked.read_body(&article).is_err());
        assert!(linked.clear_cache().is_err());
        assert_eq!(fs::read(&ext_leaf).unwrap(), body);
        assert!(
            fs::symlink_metadata(&leaf)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let after_clear: Vec<PathBuf> = fs::read_dir(own.join("pages"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(before_clear, after_clear, "异常链接存在时清理不得部分删除");
        assert!(probe.puts.borrow().is_empty() && probe.lists.borrow().is_empty());
        assert!(probe.gets.borrow().is_empty(), "末端链接不得回退跟读");

        // 目录页末端链接同理拒绝且目标不变。
        let cache = root.path().join("page-leaf-link-cache");
        let reader = CatalogReader::new(&remote, &library_id, &cache);
        reader.open_recent().unwrap();
        let own = cache_owned_dir(&cache).unwrap();
        let page_leaf = fs::read_dir(own.join("pages"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let page_bytes = fs::read(&page_leaf).unwrap();
        fs::remove_file(&page_leaf).unwrap();
        let ext_page = root.path().join("external-page-leaf");
        fs::write(&ext_page, &page_bytes).unwrap();
        symlink(&ext_page, &page_leaf).unwrap();
        let probe = ProbeStorage::new(&remote);
        let linked = CatalogReader::new(&probe, &library_id, &cache);
        assert!(linked.open_recent().is_err());
        assert!(linked.clear_cache().is_err());
        assert_eq!(fs::read(&ext_page).unwrap(), page_bytes);
        assert!(
            fs::symlink_metadata(&page_leaf)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(probe.puts.borrow().is_empty() && probe.lists.borrow().is_empty());
    }
}

#[test]
fn incremental_rename_rewrites_only_one_page_and_reader_refreshes_cache_incrementally() {
    let root = tempfile::tempdir().unwrap();
    let lib = root.path().join("lib");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib, "install-t3-incremental").unwrap();
    library.sync_enable().unwrap();
    for index in 0..40u8 {
        import_png(&library, &format!("inc-{index}.png"), png_bytes(index, 8));
    }
    library.sync_push(&remote).unwrap();
    let library_id = library.info().id;
    let page_count = remote.list("catalog/pages/").unwrap().len();
    assert_eq!(page_count, 2);

    let cache = root.path().join("cache");
    let initial_probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&initial_probe, &library_id, &cache);
    let initial = reader.open_recent().unwrap();
    assert_eq!(initial.items.len(), 30);
    let target = initial.items[5].entry.id.clone();
    let old_title = initial.items[5].entry.title.clone();

    library
        .patch(
            &target,
            &Patch {
                title: Some("增量改名后的标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let write_probe = ProbeStorage::new(&remote);
    library.sync_push(&write_probe).unwrap();
    let page_puts = write_probe.put_prefix("catalog/pages/");
    let manifest_puts = write_probe.put_prefix("catalog/manifest.json");
    assert_eq!(
        page_puts.len(),
        1,
        "改名只重写所在单页：{:?}",
        write_probe.puts.borrow()
    );
    assert_eq!(manifest_puts.len(), 1);
    assert!(page_puts[0].1 > 0 && manifest_puts[0].1 > 0);
    assert_eq!(write_probe.get_prefix("catalog/manifest.json").len(), 1);
    assert_eq!(write_probe.get_prefix("catalog/members/").len(), 1);
    let read_pages = write_probe.get_prefix("catalog/pages/");
    assert_eq!(read_pages.len(), 1, "增量更新只读取目标条目所在单页");
    assert!(read_pages[0].1 > 0);
    assert!(write_probe.get_prefix("catalog/previews/").is_empty());
    assert!(write_probe.put_prefix("catalog/previews/").is_empty());
    assert!(write_probe.put_prefix("catalog/members/").is_empty());
    assert!(write_probe.put_prefix("attachments/").is_empty());
    let written_catalog_bytes = page_puts[0].1 + manifest_puts[0].1;
    let total_catalog_bytes = catalog_live_bytes(&remote);
    assert!(
        written_catalog_bytes < total_catalog_bytes,
        "改名不得重写整库目录：写入 {written_catalog_bytes} / 全目录 {total_catalog_bytes}"
    );

    let refresh_probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&refresh_probe, &library_id, &cache);
    let refreshed = reader.open_recent().unwrap();
    assert_eq!(refresh_probe.get_prefix("catalog/manifest.json").len(), 1);
    assert_eq!(refresh_probe.get_prefix("catalog/pages/").len(), 1);
    assert_eq!(
        refresh_probe.get_prefix("catalog/previews/").len(),
        0,
        "预览复用缓存"
    );
    assert_eq!(refresh_probe.get_prefix("attachments/").len(), 0);
    assert!(refresh_probe.puts.borrow().is_empty());
    let renamed = refreshed
        .items
        .iter()
        .find(|item| item.entry.id == target)
        .expect("改名条目仍在最近 30 条");
    assert_eq!(renamed.entry.title, "增量改名后的标题");
    assert!(
        refreshed
            .items
            .iter()
            .all(|item| item.entry.title != old_title || item.entry.id != target)
    );

    // 删除/回收最近页条目：目录标记墓碑，只读端过滤后从下一页补足 30 条。
    library.trash(std::slice::from_ref(&target)).unwrap();
    let delete_probe = ProbeStorage::new(&remote);
    library.sync_push(&delete_probe).unwrap();
    assert_eq!(delete_probe.put_prefix("catalog/pages/").len(), 1);
    let refresh_probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&refresh_probe, &library_id, &cache);
    let after_delete = reader.open_recent().unwrap();
    assert_eq!(
        after_delete.items.len(),
        30,
        "删除项过滤后需跨页补足最近 30 条"
    );
    assert!(
        !after_delete
            .items
            .iter()
            .any(|item| item.entry.id == target)
    );
    assert!(after_delete.next_cursor.is_some());
    assert_eq!(refresh_probe.get_prefix("attachments/").len(), 0);
    assert!(refresh_probe.puts.borrow().is_empty());
    assert!(refresh_probe.get_prefix("catalog/manifest.json").len() >= 1);
}

#[test]
fn new_entry_update_reads_only_needed_pages_and_rename_stays_targeted() {
    let root = tempfile::tempdir().unwrap();
    let lib = root.path().join("lib");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib, "install-t3-locate").unwrap();
    library.sync_enable().unwrap();
    for index in 0..35u8 {
        import_png(
            &library,
            &format!("locate-{index}.png"),
            png_bytes(index, 8),
        );
    }
    library.sync_push(&remote).unwrap();
    let library_id = library.info().id;
    assert_eq!(remote.list("catalog/pages/").unwrap().len(), 2);

    // 多页样本正常新增：没有成员指针，只按排序边界落页，不逐页全扫。
    let new_id = import_png(&library, "locate-new-latest.png", png_bytes(80, 8));
    let probe = ProbeStorage::new(&remote);
    let pushed = library.sync_push(&probe).unwrap();
    assert_eq!(pushed.changes, 1);
    assert_eq!(probe.get_prefix("catalog/manifest.json").len(), 1);
    assert_eq!(
        probe.get_prefix("catalog/pages/").len(),
        1,
        "新增不得逐页读取整份目录：{:?}",
        probe.gets.borrow()
    );
    assert_eq!(
        probe.get_prefix("catalog/members/").len(),
        1,
        "仅按新条目 ID 查一次成员指针"
    );
    assert!(probe.get_prefix("catalog/previews/").is_empty());
    assert_eq!(probe.get_prefix("catalog/pages/").len(), 1);
    assert_eq!(probe.put_prefix("catalog/pages/").len(), 1);
    assert_eq!(probe.put_prefix("catalog/manifest.json").len(), 1);
    assert_eq!(probe.put_prefix("catalog/members/").len(), 1);
    assert_eq!(probe.put_prefix("catalog/previews/").len(), 1);
    let entries = all_catalog_entries(&remote, &library_id, &root.path().join("verify-new-cache"));
    assert_eq!(entries.len(), 36);
    assert!(entries.contains_key(&new_id));

    // 改名沿成员指针定向定位：仍只读 1 页，不重写预览/成员。
    let old_id = entries.keys().find(|id| *id != &new_id).cloned().unwrap();
    library
        .patch(
            &old_id,
            &Patch {
                title: Some("定向改名单页".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let rename_probe = ProbeStorage::new(&remote);
    library.sync_push(&rename_probe).unwrap();
    assert_eq!(rename_probe.get_prefix("catalog/manifest.json").len(), 1);
    assert_eq!(rename_probe.get_prefix("catalog/members/").len(), 1);
    assert_eq!(
        rename_probe.get_prefix("catalog/pages/").len(),
        1,
        "改名应只读目标所在页：{:?}",
        rename_probe.gets.borrow()
    );
    assert!(rename_probe.put_prefix("catalog/previews/").is_empty());
    assert!(rename_probe.put_prefix("catalog/members/").is_empty());
    let refreshed = all_catalog_entries(
        &remote,
        &library_id,
        &root.path().join("verify-rename-cache"),
    );
    assert_eq!(refreshed.len(), 36);
    assert_eq!(refreshed[&old_id].title, "定向改名单页");
}

#[test]
fn concurrent_device_edits_and_interrupted_publish_keep_catalog_consistent() {
    let root = tempfile::tempdir().unwrap();
    let lib_a = root.path().join("lib_a");
    let lib_b = root.path().join("lib_b");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open_with_sync_install_id(&lib_a, "install-t3-a").unwrap();
    fs::create_dir_all(lib_b.join(".fullfold")).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        lib_b.join(".fullfold").join("library.json"),
    )
    .unwrap();
    let b = Fullfold::open_with_sync_install_id(&lib_b, "install-t3-b").unwrap();
    a.sync_enable().unwrap();
    b.sync_enable().unwrap();
    for index in 0..35u8 {
        import_png(&a, &format!("pair-{index}.png"), png_bytes(index, 8));
    }
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let library_id = a.info().id;

    let cache = root.path().join("cache");
    let probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&probe, &library_id, &cache);
    let initial = reader.open_recent().unwrap();
    let id1 = initial.items[0].entry.id.clone();
    let id2 = initial.items[1].entry.id.clone();
    assert_eq!(initial.items[1].entry.kind, "image");

    // 跨设备离线改同页两个不同条目：A 先推，B 未拉 A 直接推，目录仍保留两者修改。
    a.patch(
        &id1,
        &Patch {
            title: Some("跨设备甲改".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    b.patch(
        &id2,
        &Patch {
            title: Some("跨设备乙改".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    a.sync_push(&remote).unwrap();
    b.sync_push(&remote).unwrap();
    let check_cache = root.path().join("check-cache");
    let check_probe = ProbeStorage::new(&remote);
    let check = CatalogReader::new(&check_probe, &library_id, &check_cache);
    let merged = check.open_recent().unwrap();
    let title_of = |id: &str| {
        merged
            .items
            .iter()
            .find(|item| item.entry.id == id)
            .unwrap()
            .entry
            .title
            .clone()
    };
    assert_eq!(title_of(&id1), "跨设备甲改");
    assert_eq!(title_of(&id2), "跨设备乙改");

    // 发布中断：批次已提交但目录清单写入失败时，旧清单仍完整，只读端看不到未提交新标题。
    a.patch(
        &id1,
        &Patch {
            title: Some("中断批次标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let failing = FailManifestOnce {
        inner: &remote,
        failed: Cell::new(false),
    };
    assert!(a.sync_push(&failing).is_err());
    let inflight_before_reopen = a.sync_status().unwrap().inflight_seq;
    assert!(inflight_before_reopen.is_some());
    let during_cache = root.path().join("during-cache");
    let during_probe = ProbeStorage::new(&remote);
    let during = CatalogReader::new(&during_probe, &library_id, &during_cache);
    let during_slice = during.open_recent().unwrap();
    assert_eq!(
        during_slice
            .items
            .iter()
            .find(|item| item.entry.id == id1)
            .unwrap()
            .entry
            .title,
        "跨设备甲改",
        "清单未提交前不得出现新标题"
    );
    assert!(
        during_slice
            .items
            .iter()
            .all(|item| item.entry.title != "中断批次标题")
    );

    // 关掉并重开图库后，进行中批次仍可续传（中断恢复不丢失、不新建目录批次）。
    drop(a);
    let a = Fullfold::open_with_sync_install_id(&lib_a, "install-t3-a").unwrap();
    assert_eq!(
        a.sync_status().unwrap().inflight_seq,
        inflight_before_reopen
    );
    let batches_before_retry = remote.list("batches/").unwrap().len();

    // 中断期间同一条目又编辑出新稿：重试旧批次不得把新稿或旧批次草稿误投到目录。
    a.patch(
        &id1,
        &Patch {
            title: Some("尚未提交的新稿".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(
        remote.list("batches/").unwrap().len(),
        batches_before_retry,
        "重开续传同一进行中批次，不得新建批次"
    );
    let after_retry_cache = root.path().join("retry-cache");
    let after_retry_probe = ProbeStorage::new(&remote);
    let after_retry = CatalogReader::new(&after_retry_probe, &library_id, &after_retry_cache);
    let after_retry_slice = after_retry.open_recent().unwrap();
    assert_eq!(
        after_retry_slice
            .items
            .iter()
            .find(|item| item.entry.id == id1)
            .unwrap()
            .entry
            .title,
        "跨设备甲改",
        "本地有未提交新稿时目录保持已提交旧值"
    );
    a.sync_push(&remote).unwrap();
    let final_cache = root.path().join("final-cache");
    let final_probe = ProbeStorage::new(&remote);
    let final_reader = CatalogReader::new(&final_probe, &library_id, &final_cache);
    let final_slice = final_reader.open_recent().unwrap();
    assert_eq!(
        final_slice
            .items
            .iter()
            .find(|item| item.entry.id == id1)
            .unwrap()
            .entry
            .title,
        "尚未提交的新稿"
    );
    b.sync_pull(&remote).unwrap();
    assert_eq!(b.item(&id1).unwrap().title, "尚未提交的新稿");
}

struct RebuildPublishGate {
    read_barrier: Barrier,
    publish_barrier: Barrier,
    rebuild_at_read: Mutex<bool>,
    rebuild_at_read_cv: Condvar,
}

impl RebuildPublishGate {
    fn new() -> Self {
        Self {
            read_barrier: Barrier::new(2),
            publish_barrier: Barrier::new(2),
            rebuild_at_read: Mutex::new(false),
            rebuild_at_read_cv: Condvar::new(),
        }
    }

    fn mark_rebuild_at_read(&self) {
        let mut ready = self.rebuild_at_read.lock().unwrap();
        *ready = true;
        self.rebuild_at_read_cv.notify_all();
    }

    fn wait_rebuild_at_read(&self) {
        let mut ready = self.rebuild_at_read.lock().unwrap();
        while !*ready {
            ready = self.rebuild_at_read_cv.wait(ready).unwrap();
        }
    }
}

struct RebuildRaceStorage<'a> {
    inner: &'a LocalDirStorage,
    gate: &'a RebuildPublishGate,
    gated_read: AtomicBool,
    gated_put: AtomicBool,
}

impl SyncStorage for RebuildRaceStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn get_with_version(&self, key: &str) -> fullfold_core::Result<Option<VersionedBytes>> {
        let value = self.inner.get_with_version(key)?;
        if key == "catalog/manifest.json" && self.gated_read.swap(false, Ordering::SeqCst) {
            self.gate.mark_rebuild_at_read();
            self.gate.read_barrier.wait();
        }
        Ok(value)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        if key == "catalog/manifest.json" && self.gated_put.swap(false, Ordering::SeqCst) {
            // 等发布端先提交，再尝试用旧版本清单覆盖。
            self.gate.publish_barrier.wait();
        }
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

struct PublishRaceStorage<'a> {
    inner: &'a LocalDirStorage,
    gate: &'a RebuildPublishGate,
    gated_read: AtomicBool,
}

impl SyncStorage for PublishRaceStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn get_with_version(&self, key: &str) -> fullfold_core::Result<Option<VersionedBytes>> {
        let value = self.inner.get_with_version(key)?;
        if key == "catalog/manifest.json" && self.gated_read.swap(false, Ordering::SeqCst) {
            self.gate.read_barrier.wait();
        }
        Ok(value)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        let outcome = self.inner.put_if_version(key, bytes, expected_version)?;
        if key == "catalog/manifest.json" && matches!(outcome, ConditionalPut::Written { .. }) {
            self.gate.publish_barrier.wait();
        }
        Ok(outcome)
    }
}

#[test]
fn lagging_rebuild_is_rejected_when_concurrent_publish_commits_first() {
    let root = tempfile::tempdir().unwrap();
    let (a, b, remote, library_id) = open_two_writer_library(root.path());
    let seed_reader = CatalogReader::new(&remote, &library_id, &root.path().join("seed-cache"));
    let initial = seed_reader.open_recent().unwrap();
    let target_id = initial.items[0].entry.id.clone();
    let draft_id = initial.items[1].entry.id.clone();
    let draft_old_title = initial.items[1].entry.title.clone();
    a.patch(
        &target_id,
        &Patch {
            title: Some("发布者甲改".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    // 重建端另有未提交草稿：目录必须继续保留该条远端旧值，不能把草稿上屏。
    b.patch(
        &draft_id,
        &Patch {
            title: Some("未提交草稿".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let gate = RebuildPublishGate::new();
    let rebuild_storage = RebuildRaceStorage {
        inner: &remote,
        gate: &gate,
        gated_read: AtomicBool::new(true),
        gated_put: AtomicBool::new(true),
    };
    let publish_storage = PublishRaceStorage {
        inner: &remote,
        gate: &gate,
        gated_read: AtomicBool::new(true),
    };
    let (rebuild_result, push_result) = thread::scope(|scope| {
        let rebuild_handle = scope.spawn(|| b.sync_rebuild_catalog(&rebuild_storage));
        gate.wait_rebuild_at_read();
        let publish_handle = scope.spawn(|| a.sync_push(&publish_storage));
        (
            rebuild_handle.join().unwrap(),
            publish_handle.join().unwrap().unwrap(),
        )
    });
    assert_eq!(push_result.changes, 1);
    let err = rebuild_result
        .expect_err("发布先提交后，持有旧清单的滞后重建必须明确失败")
        .to_string();
    assert!(
        err.contains("同步完整") || err.contains("尚未拉取") || err.contains("不一致"),
        "{err}"
    );
    let entries = all_catalog_entries(&remote, &library_id, &root.path().join("verify-cache"));
    assert_eq!(
        entries.len(),
        35,
        "拒绝滞后重建后不得丢失其他设备已发布内容"
    );
    assert_eq!(entries[&target_id].title, "发布者甲改");
    assert_eq!(entries[&draft_id].title, draft_old_title);
    assert!(
        entries.values().all(|entry| entry.title != "未提交草稿"),
        "重建不得暴露草稿"
    );

    // 补齐拉取并同步完整后，重建恢复正常且保留全部已发布内容。
    b.sync_pull(&remote).unwrap();
    let report = b.sync_rebuild_catalog(&remote).unwrap();
    assert_eq!(report.entries, 35);
    let rebuilt = all_catalog_entries(
        &remote,
        &library_id,
        &root.path().join("verify-after-pull-cache"),
    );
    assert_eq!(rebuilt.len(), 35);
    assert_eq!(rebuilt[&target_id].title, "发布者甲改");
    assert_eq!(rebuilt[&draft_id].title, draft_old_title);
    assert!(
        rebuilt.values().all(|entry| entry.title != "未提交草稿"),
        "重建成功也不得暴露未提交草稿"
    );
}

struct RebuildFirstGate {
    read_barrier: Barrier,
    commit_barrier: Barrier,
    rebuild_at_read: Mutex<bool>,
    rebuild_at_read_cv: Condvar,
}

impl RebuildFirstGate {
    fn new() -> Self {
        Self {
            read_barrier: Barrier::new(2),
            commit_barrier: Barrier::new(2),
            rebuild_at_read: Mutex::new(false),
            rebuild_at_read_cv: Condvar::new(),
        }
    }

    fn mark_rebuild_at_read(&self) {
        let mut ready = self.rebuild_at_read.lock().unwrap();
        *ready = true;
        self.rebuild_at_read_cv.notify_all();
    }

    fn wait_rebuild_at_read(&self) {
        let mut ready = self.rebuild_at_read.lock().unwrap();
        while !*ready {
            ready = self.rebuild_at_read_cv.wait(ready).unwrap();
        }
    }
}

struct RebuildFirstStorage<'a> {
    inner: &'a LocalDirStorage,
    gate: &'a RebuildFirstGate,
    gated_read: AtomicBool,
    gated_put: AtomicBool,
}

impl SyncStorage for RebuildFirstStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn get_with_version(&self, key: &str) -> fullfold_core::Result<Option<VersionedBytes>> {
        let value = self.inner.get_with_version(key)?;
        if key == "catalog/manifest.json" && self.gated_read.swap(false, Ordering::SeqCst) {
            self.gate.mark_rebuild_at_read();
            self.gate.read_barrier.wait();
        }
        Ok(value)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        let outcome = self.inner.put_if_version(key, bytes, expected_version)?;
        if key == "catalog/manifest.json"
            && matches!(outcome, ConditionalPut::Written { .. })
            && self.gated_put.swap(false, Ordering::SeqCst)
        {
            // 让重建先提交清单，再放行并发的增量发布做冲突重试。
            self.gate.commit_barrier.wait();
        }
        Ok(outcome)
    }
}

struct RebuildFirstPublisherStorage<'a> {
    inner: &'a LocalDirStorage,
    gate: &'a RebuildFirstGate,
    gated_read: AtomicBool,
    gated_put: AtomicBool,
}

impl SyncStorage for RebuildFirstPublisherStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.inner.list(prefix)
    }
    fn get_with_version(&self, key: &str) -> fullfold_core::Result<Option<VersionedBytes>> {
        let value = self.inner.get_with_version(key)?;
        if key == "catalog/manifest.json" && self.gated_read.swap(false, Ordering::SeqCst) {
            self.gate.read_barrier.wait();
        }
        Ok(value)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        if key == "catalog/manifest.json" && self.gated_put.swap(false, Ordering::SeqCst) {
            self.gate.commit_barrier.wait();
        }
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

#[test]
fn rebuild_committing_first_then_incremental_publish_rebases_without_loss() {
    let root = tempfile::tempdir().unwrap();
    let (a, b, remote, library_id) = open_two_writer_library(root.path());
    let seed_reader = CatalogReader::new(&remote, &library_id, &root.path().join("seed-cache"));
    let initial = seed_reader.open_recent().unwrap();
    let target_id = initial.items[0].entry.id.clone();
    a.patch(
        &target_id,
        &Patch {
            title: Some("发布者后提交".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let gate = RebuildFirstGate::new();
    let rebuild_storage = RebuildFirstStorage {
        inner: &remote,
        gate: &gate,
        gated_read: AtomicBool::new(true),
        gated_put: AtomicBool::new(true),
    };
    let publish_storage = RebuildFirstPublisherStorage {
        inner: &remote,
        gate: &gate,
        gated_read: AtomicBool::new(true),
        gated_put: AtomicBool::new(true),
    };
    let (report, push_result) = thread::scope(|scope| {
        let rebuild_handle = scope.spawn(|| b.sync_rebuild_catalog(&rebuild_storage));
        gate.wait_rebuild_at_read();
        let publish_handle = scope.spawn(|| a.sync_push(&publish_storage));
        (
            rebuild_handle.join().unwrap().unwrap(),
            publish_handle.join().unwrap().unwrap(),
        )
    });
    assert_eq!(report.entries, 35);
    assert_eq!(push_result.changes, 1);
    let entries = all_catalog_entries(
        &remote,
        &library_id,
        &root.path().join("verify-reverse-cache"),
    );
    assert_eq!(entries.len(), 35);
    assert_eq!(entries[&target_id].title, "发布者后提交");
}

#[test]
fn legacyless_catalog_rebuild_refuses_unpulled_remote_batches() {
    let root = tempfile::tempdir().unwrap();
    let (a, b, remote, library_id) = open_two_writer_library(root.path());
    let seed_reader = CatalogReader::new(&remote, &library_id, &root.path().join("seed-cache"));
    let initial = seed_reader.open_recent().unwrap();
    let target_id = initial.items[0].entry.id.clone();
    a.patch(
        &target_id,
        &Patch {
            title: Some("旧库已提交新标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    a.sync_push(&remote).unwrap();
    fs::remove_dir_all(remote.root().join("catalog")).unwrap();
    let err = b.sync_rebuild_catalog(&remote).unwrap_err().to_string();
    assert!(
        err.contains("同步完整") || err.contains("尚未拉取"),
        "{err}"
    );
    assert!(
        remote.get("catalog/manifest.json").unwrap().is_none(),
        "拒绝时必须保持无新清单，不能重建出缺条目目录"
    );
    b.sync_pull(&remote).unwrap();
    let report = b.sync_rebuild_catalog(&remote).unwrap();
    assert_eq!(report.entries, 35);
    let rebuilt = all_catalog_entries(&remote, &library_id, &root.path().join("verify-cache"));
    assert_eq!(rebuilt.len(), 35);
    assert_eq!(rebuilt[&target_id].title, "旧库已提交新标题");
}

#[test]
fn unsupported_conditional_publish_fails_explicitly_without_fallback_then_resumes() {
    let root = tempfile::tempdir().unwrap();
    let lib = root.path().join("lib");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib, "install-t3-nocas").unwrap();
    library.sync_enable().unwrap();
    import_png(&library, "nocas.png", png_bytes(7, 8));
    let no_cas = NoConditionalStorage {
        inner: &remote,
        puts: RefCell::new(Vec::new()),
    };
    let err = library.sync_push(&no_cas).unwrap_err().to_string();
    assert!(
        err.contains("不支持"),
        "不支持条件提交时必须明确报错：{err}"
    );
    assert!(
        no_cas.puts.borrow().is_empty(),
        "不得静默退回无条件 put（含库头与清单）：{:?}",
        no_cas.puts.borrow()
    );
    assert!(remote.get("catalog/manifest.json").unwrap().is_none());
    assert!(
        remote.get("library.json").unwrap().is_none(),
        "库头初始化同样必须通过条件创建，不能退回无条件写"
    );
    let status = library.sync_status().unwrap();
    assert_eq!(status.pending_changes, 1);
    assert_eq!(status.inflight_seq, None);

    // 换回支持条件提交的存储后可正常创建库头、批次与目录。
    let resumed = library.sync_push(&remote).unwrap();
    assert_eq!(resumed.changes, 1);
    let entries = all_catalog_entries(&remote, &library.info().id, &root.path().join("cache"));
    assert_eq!(entries.len(), 1);
    assert_eq!(library.sync_status().unwrap().inflight_seq, None);
}

#[test]
fn legacy_remote_without_catalog_prompts_and_rebuild_resumes_incremental_updates() {
    let root = tempfile::tempdir().unwrap();
    let lib = root.path().join("lib");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let library = Fullfold::open_with_sync_install_id(&lib, "install-t3-legacy").unwrap();
    library.sync_enable().unwrap();
    for index in 0..3u8 {
        import_png(
            &library,
            &format!("legacy-{index}.png"),
            png_bytes(index, 8),
        );
    }
    library.sync_push(&remote).unwrap();
    let library_id = library.info().id;

    // 模拟旧版远端：只有批次/附件，没有轻量目录。
    fs::remove_dir_all(remote.root().join("catalog")).unwrap();
    let cache = root.path().join("legacy-cache");
    let probe = ProbeStorage::new(&remote);
    let reader = CatalogReader::new(&probe, &library_id, &cache);
    let err = reader.open_recent().unwrap_err().to_string();
    assert!(
        err.contains("轻量目录") && (err.contains("旧版") || err.contains("重建")),
        "{err}"
    );
    assert!(probe.puts.borrow().is_empty());
    assert_eq!(probe.get_prefix("attachments/").len(), 0);

    let report = library.sync_rebuild_catalog(&remote).unwrap();
    assert_eq!(report.entries, 3);
    assert_eq!(report.pages, 1);
    let rebuilt_cache = root.path().join("rebuilt-cache");
    let rebuilt_probe = ProbeStorage::new(&remote);
    let rebuilt = CatalogReader::new(&rebuilt_probe, &library_id, &rebuilt_cache);
    let slice = rebuilt.open_recent().unwrap();
    assert_eq!(slice.items.len(), 3);

    // 有未提交新条目时重建目录不得提前暴露它；提交后再增量接上。
    let pending_id = import_png(&library, "pending.png", png_bytes(99, 8));
    let report_pending = library.sync_rebuild_catalog(&remote).unwrap();
    assert_eq!(report_pending.entries, 3, "未提交本机条目不得进入共享目录");
    let check_cache = root.path().join("pending-cache");
    let pending_probe = ProbeStorage::new(&remote);
    let check = CatalogReader::new(&pending_probe, &library_id, &check_cache);
    let before_push = check.open_recent().unwrap();
    assert_eq!(before_push.items.len(), 3);
    assert!(
        !before_push
            .items
            .iter()
            .any(|item| item.entry.id == pending_id)
    );
    library.sync_push(&remote).unwrap();
    let after_cache = root.path().join("after-push-cache");
    let after_probe = ProbeStorage::new(&remote);
    let after = CatalogReader::new(&after_probe, &library_id, &after_cache);
    let after_push = after.open_recent().unwrap();
    assert_eq!(after_push.items.len(), 4);
    assert!(
        after_push
            .items
            .iter()
            .any(|item| item.entry.id == pending_id)
    );

    // 空图库重建空清单，只读返回空页。
    let empty_lib = root.path().join("empty-lib");
    let empty_remote = LocalDirStorage::new(root.path().join("empty-remote"));
    let empty = Fullfold::open_with_sync_install_id(&empty_lib, "install-t3-empty").unwrap();
    empty.sync_enable().unwrap();
    let empty_report = empty.sync_rebuild_catalog(&empty_remote).unwrap();
    assert_eq!(empty_report.entries, 0);
    assert_eq!(empty_report.pages, 0);
    let empty_cache = root.path().join("empty-cache");
    let empty_probe = ProbeStorage::new(&empty_remote);
    let empty_reader = CatalogReader::new(&empty_probe, empty.info().id, &empty_cache);
    let empty_slice = empty_reader.open_recent().unwrap();
    assert!(empty_slice.items.is_empty());
    assert!(empty_slice.next_cursor.is_none());
    assert_eq!(
        empty_probe.gets.borrow().len(),
        1,
        "空目录只读清单，不读页/预览"
    );
    assert!(empty_probe.puts.borrow().is_empty());
}
