//! 轻量目录 purge-only 批次计数、旧清单校正与清空后空页清理回归。
//!
//! 全部使用临时图库、本地目录远端与本机回环 S3 stub，不访问真实云或用户库。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fullfold_core::sync::{
    CatalogEntry, CatalogReader, ChangeBody, LocalDirStorage, RemoteBatch, SyncStorage,
};
use fullfold_core::{
    Backend, CloudSyncDirectoryState, CloudSyncProvider, CloudSyncTarget, Fullfold, ImportSource,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use url::Url;

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
}

struct StubResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl StubResponse {
    fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

struct DirServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DirServer {
    fn start(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        if let Some(request) = read_request(&mut stream) {
                            let response = handle_request(&root, &request);
                            let _ = write_response(&mut stream, &response);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    fn endpoint(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for DirServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > 1024 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    Some(RecordedRequest { method, target })
}

fn write_response(stream: &mut TcpStream, response: &StubResponse) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} Stub\r\nConnection: close\r\n", response.status);
    head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn list_xml(keys: &[String]) -> Vec<u8> {
    let mut body = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><IsTruncated>false</IsTruncated>"#,
    );
    for key in keys {
        body.push_str("<Contents><Key>");
        body.push_str(&escape_xml(key));
        body.push_str("</Key></Contents>");
    }
    body.push_str("</ListBucketResult>");
    body.into_bytes()
}

fn walk_files(root: &Path) -> Vec<String> {
    fn visit(base: &Path, current: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(current) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(base, &path, out);
            } else if let Ok(rel) = path.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    visit(root, root, &mut out);
    out.sort();
    out
}

fn handle_request(root: &Path, request: &RecordedRequest) -> StubResponse {
    if request.method != "GET" {
        return StubResponse::new(405).body(b"<Error><Code>MethodNotAllowed</Code></Error>".to_vec());
    }
    let parsed = Url::parse(&format!("http://localhost{}", request.target)).expect("url");
    let path = parsed.path();
    if path == "/example-bucket" || path == "/example-bucket/" {
        let query: BTreeMap<String, String> = parsed.query_pairs().into_owned().collect();
        if query.get("list-type").map(String::as_str) != Some("2") {
            return StubResponse::new(400).body(b"<Error><Code>InvalidRequest</Code></Error>".to_vec());
        }
        let prefix = query.get("prefix").map(String::as_str).unwrap_or("");
        let keys: Vec<String> = walk_files(root)
            .into_iter()
            .map(|rel| format!("sync/{rel}"))
            .filter(|key| key.starts_with(prefix))
            .collect();
        return StubResponse::new(200).body(list_xml(&keys));
    }
    if let Some(rest) = path.strip_prefix("/example-bucket/sync/") {
        if let Ok(bytes) = fs::read(root.join(rest)) {
            return StubResponse::new(200)
                .header("ETag", "\"stub-etag\"")
                .body(bytes);
        }
    }
    StubResponse::new(404).body(b"<Error><Code>NoSuchKey</Code></Error>".to_vec())
}

fn s3_target(server: &DirServer) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: server.endpoint(),
        bucket: "example-bucket".to_string(),
        region: "auto".to_string(),
        prefix: "sync".to_string(),
        path_style: Some(true),
        username: "example-access".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    }
}

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(8, 8);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8),
            seed.wrapping_add(y as u8 * 3),
            120,
            255,
        ]);
    }
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn import_image(lib: &Fullfold, seed: u8) -> String {
    lib.import(
        vec![ImportSource::Bytes {
            bytes: png_bytes(seed),
            filename: format!("purge-catalog-{seed}.png"),
        }],
        &mut |_| {},
    )
    .unwrap()
    .imported_ids[0]
        .clone()
}

fn latest_batch(remote: &LocalDirStorage, device_id: &str) -> RemoteBatch {
    let progress: serde_json::Value = serde_json::from_slice(
        &remote
            .get(&format!("devices/{device_id}/progress.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let seq = progress["latest_seq"].as_u64().unwrap();
    serde_json::from_slice(
        &remote
            .get(&format!("batches/{device_id}/{seq}.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap()
}

fn manifest_totals(remote: &LocalDirStorage) -> (usize, usize, usize) {
    let manifest: serde_json::Value = serde_json::from_slice(
        &remote.get("catalog/manifest.json").unwrap().unwrap(),
    )
    .unwrap();
    let pages = manifest["pages"].as_array().unwrap();
    let mut total = 0usize;
    let mut live = 0usize;
    for page in pages {
        total += page["count"].as_u64().unwrap() as usize;
        live += page["live_count"].as_u64().unwrap() as usize;
    }
    (pages.len(), live, total - live)
}

fn raw_catalog_entries(remote: &LocalDirStorage) -> Vec<CatalogEntry> {
    let manifest: serde_json::Value = serde_json::from_slice(
        &remote.get("catalog/manifest.json").unwrap().unwrap(),
    )
    .unwrap();
    let mut entries = Vec::new();
    for page in manifest["pages"].as_array().unwrap() {
        let key = page["key"].as_str().expect("full catalog page key");
        let bytes = remote.get(key).unwrap().unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        for entry in value["entries"].as_array().unwrap() {
            entries.push(serde_json::from_value(entry.clone()).unwrap());
        }
    }
    entries
}

fn snapshot_dir(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for rel in walk_files(root) {
        out.insert(rel.clone(), fs::read(root.join(&rel)).unwrap());
    }
    out
}

fn restore_dir(root: &Path, snapshot: &BTreeMap<String, Vec<u8>>) {
    if root.exists() {
        fs::remove_dir_all(root).unwrap();
    }
    for (rel, bytes) in snapshot {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }
}


#[test]
fn purge_only_batch_updates_catalog_and_stale_catalog_is_reconciled() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let server = DirServer::start(remote.root().to_path_buf());
    let target = s3_target(&server);

    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    a.sync_enable().unwrap();
    let mut ids = Vec::new();
    for seed in 0..4u8 {
        ids.push(import_image(&a, seed));
    }
    assert_eq!(a.sync_push(&remote).unwrap().changes, 4);
    assert_eq!(manifest_totals(&remote), (1, 4, 0));
    let library_before = remote.get("library.json").unwrap().unwrap();
    let attachments_before = remote.list("attachments/").unwrap();
    let previews_before = remote.list("catalog/previews/").unwrap();
    // 模拟旧版本：保存仅含 Create 的旧目录（4 条 active，尚未感知后续清空）。
    let stale_catalog = snapshot_dir(&remote.root().join("catalog"));

    let target_id = ids[2].clone();
    a.trash(std::slice::from_ref(&target_id)).unwrap();
    let cleared = a.empty_trash().unwrap();
    assert!(cleared.contains(&target_id), "{cleared:?}");
    let pushed = a.sync_push(&remote).unwrap();
    assert_eq!(pushed.changes, 1, "清空应形成仅 Purge 的单条批次");
    let device_id = a.sync_status().unwrap().device_id.unwrap();
    let batch = latest_batch(&remote, &device_id);
    assert_eq!(batch.changes.len(), 1);
    assert!(matches!(
        &batch.changes[0].body,
        ChangeBody::Purge { item_ids, .. } if item_ids == &vec![target_id.clone()]
    ));

    // purge 后库头与附件/预览对象不被改写或删除。
    assert_eq!(remote.get("library.json").unwrap().unwrap(), library_before);
    assert_eq!(remote.list("attachments/").unwrap(), attachments_before);
    assert_eq!(remote.list("catalog/previews/").unwrap(), previews_before);

    // 新写入：manifest 与页内容均移除清空条目，live/trashed 计数正确。
    assert_eq!(manifest_totals(&remote), (1, 3, 0));
    let entries = raw_catalog_entries(&remote);
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|entry| !entry.deleted));
    assert!(entries.iter().all(|entry| entry.id != target_id));
    let reader = CatalogReader::new(&remote, &a.info().id, root.path().join("reader-cache"));
    assert_eq!(reader.open_recent().unwrap().items.len(), 3);

    // 另一设备检查目标：与实际全历史收敛一致 active=3/trashed=0。
    let b = Fullfold::open_named(root.path().join("b"), Some("乙")).unwrap();
    let _ = import_image(&b, 30);
    let inspect = b.cloud_sync_inspect(&target).unwrap();
    assert_eq!(inspect.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(inspect.library_id.as_deref(), Some(a.info().id.as_str()));
    assert_eq!(inspect.active_items, Some(3));
    assert_eq!(inspect.trashed_items, Some(0));
    let dest_new = root.path().join("merged-new");
    let cancel = AtomicBool::new(false);
    let preview = b
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_new,
            "合并-新",
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(preview.cloud_active_items, 3);
    assert_eq!(preview.cloud_trashed_items, 0);
    assert_eq!(inspect.active_items, Some(preview.cloud_active_items));

    // manifest 元信息计数过期但页内容正确：读取页内容仍给出真实计数。
    let fixed_catalog = snapshot_dir(&remote.root().join("catalog"));
    let manifest_path = remote.root().join("catalog/manifest.json");
    let mut manifest_value: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    for page in manifest_value["pages"].as_array_mut().unwrap() {
        page["count"] = serde_json::json!(4);
        page["live_count"] = serde_json::json!(4);
    }
    fs::write(&manifest_path, serde_json::to_vec(&manifest_value).unwrap()).unwrap();
    let stale_meta = b.cloud_sync_inspect(&target).unwrap();
    assert_eq!(stale_meta.active_items, Some(3), "{stale_meta:?}");
    assert_eq!(stale_meta.trashed_items, Some(0), "{stale_meta:?}");
    restore_dir(&remote.root().join("catalog"), &fixed_catalog);

    // 旧版 purge-only 批次污染库：目录仍保留 4 条 active 的旧页与旧清单，
    // 但远端批次历史已有 Purge；检查应按真实清空历史校正并与预览一致。
    restore_dir(&remote.root().join("catalog"), &stale_catalog);
    assert_eq!(raw_catalog_entries(&remote).len(), 4);
    let stale_inspect = b.cloud_sync_inspect(&target).unwrap();
    assert_eq!(stale_inspect.active_items, Some(3), "{stale_inspect:?}");
    assert_eq!(stale_inspect.trashed_items, Some(0), "{stale_inspect:?}");
    let dest_old = root.path().join("merged-old");
    let stale_preview = b
        .cloud_sync_merge_preview_with_storage(
            &remote,
            &dest_old,
            "合并-旧",
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(stale_preview.cloud_active_items, 3);
    assert_eq!(stale_preview.cloud_trashed_items, 0);
    assert_eq!(
        stale_inspect.active_items,
        Some(stale_preview.cloud_active_items)
    );
    assert_eq!(
        stale_inspect.trashed_items,
        Some(stale_preview.cloud_trashed_items)
    );

    // 重建目录可清理旧页中残留的已清空条目。
    let rebuilt = a.sync_rebuild_catalog(&remote).unwrap();
    assert_eq!(rebuilt.entries, 3);
    assert_eq!(manifest_totals(&remote), (1, 3, 0));
}

#[test]
fn purge_all_removes_empty_catalog_page_and_keeps_attachments() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let server = DirServer::start(remote.root().to_path_buf());
    let target = s3_target(&server);

    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    a.sync_enable().unwrap();
    let only = import_image(&a, 1);
    assert_eq!(a.sync_push(&remote).unwrap().changes, 1);
    assert_eq!(manifest_totals(&remote), (1, 1, 0));
    let library_before = remote.get("library.json").unwrap().unwrap();
    let attachments_before = remote.list("attachments/").unwrap();

    a.trash(std::slice::from_ref(&only)).unwrap();
    assert!(a.empty_trash().unwrap().contains(&only));
    assert_eq!(a.sync_push(&remote).unwrap().changes, 1);
    assert_eq!(manifest_totals(&remote), (0, 0, 0));
    assert!(raw_catalog_entries(&remote).is_empty());
    assert_eq!(remote.get("library.json").unwrap().unwrap(), library_before);
    assert_eq!(remote.list("attachments/").unwrap(), attachments_before);
    let reader = CatalogReader::new(&remote, &a.info().id, root.path().join("reader-cache"));
    assert!(reader.open_recent().unwrap().items.is_empty());

    let b = Fullfold::open_named(root.path().join("b"), Some("乙")).unwrap();
    let _ = import_image(&b, 31);
    let inspect = b.cloud_sync_inspect(&target).unwrap();
    assert_eq!(inspect.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(inspect.active_items, Some(0));
    assert_eq!(inspect.trashed_items, Some(0));
    let dest = root.path().join("merged-empty");
    let cancel = AtomicBool::new(false);
    let preview = b
        .cloud_sync_merge_preview_with_storage(&remote, &dest, "合并-空", &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(preview.cloud_active_items, 0);
    assert_eq!(preview.cloud_trashed_items, 0);
}

#[test]
fn mixed_library_and_purge_batch_still_updates_catalog() {
    let root = tempfile::tempdir().unwrap();
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open_named(root.path().join("a"), Some("甲")).unwrap();
    a.sync_enable().unwrap();
    let first = import_image(&a, 4);
    let second = import_image(&a, 5);
    assert_eq!(a.sync_push(&remote).unwrap().changes, 2);
    assert_eq!(manifest_totals(&remote), (1, 2, 0));

    a.create_folder("新文件夹", None).unwrap();
    a.trash(std::slice::from_ref(&first)).unwrap();
    assert!(a.empty_trash().unwrap().contains(&first));
    let pushed = a.sync_push(&remote).unwrap();
    assert!(pushed.changes >= 2, "批次应同时包含 Library 与 Purge");
    let device_id = a.sync_status().unwrap().device_id.unwrap();
    let batch = latest_batch(&remote, &device_id);
    assert!(batch
        .changes
        .iter()
        .any(|change| matches!(change.body, ChangeBody::Library { .. })));
    assert!(batch.changes.iter().any(|change| matches!(
        &change.body,
        ChangeBody::Purge { item_ids, .. } if item_ids == &vec![first.clone()]
    )));
    let entries = raw_catalog_entries(&remote);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, second);
    assert!(!entries[0].deleted);
    assert_eq!(manifest_totals(&remote), (1, 1, 0));
}
