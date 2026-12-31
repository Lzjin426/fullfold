//! 本机 MinIO 真实往返回归（`#[ignore]`，需显式 `--ignored` 与隔离环境变量）。
//!
//! 必需环境变量：`FULLFOLD_S3_E2E_ENDPOINT`（仅回环 http）、
//! `FULLFOLD_S3_E2E_BUCKET`、`FULLFOLD_S3_E2E_ACCESS_KEY`、
//! `FULLFOLD_S3_E2E_SECRET_KEY`；可选 `FULLFOLD_S3_E2E_REGION`（默认 `us-east-1`）。
//! 普通测试只显示 ignored；显式 `--ignored` 但缺参数会明确失败。
//! 只操作本次临时桶内带随机前缀的合成数据，绝不打印凭据、签名或对象内容。

use std::cell::RefCell;
use std::fs;
use std::io::Cursor;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use fullfold_core::sync::s3::{S3Config, S3Storage};
use fullfold_core::sync::{
    BoundedObject, CatalogReader, ConditionalPut, SyncStorage, VersionedBytes,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    Patch,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use ring::hmac;
use sha2::{Digest, Sha256};
use url::Url;

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(10, 10);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 5),
            seed.wrapping_add(y as u8 * 7),
            150,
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
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&key, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 测试夹具：为本轮随机临时桶调用 PutBucket（对象存储后端不提供建桶入口）。
fn create_bucket(endpoint: &str, region: &str, bucket: &str, access: &str, secret: &str) {
    let parsed = Url::parse(endpoint).unwrap();
    let host = match parsed.port() {
        Some(port) => format!("{}:{port}", parsed.host_str().unwrap()),
        None => parsed.host_str().unwrap().to_string(),
    };
    let path = format!("/{bucket}");
    let payload_hash = sha256_hex(b"");
    let amz_date = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let date = amz_date.get(..8).unwrap();
    let headers = format!(
        "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    );
    let signed = "host;x-amz-content-sha256;x-amz-date";
    let canonical =
        format!("PUT\n{path}\n\n{headers}\n{signed}\n{payload_hash}");
    let scope = format!("{date}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical.as_bytes())
    );
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={signature}"
    );
    let url = format!("{}{}", endpoint.trim_end_matches('/'), path);
    let agent = fullfold_core::net::direct_agent_with_timeouts(
        Duration::from_secs(5),
        Duration::from_secs(5),
        0,
    );
    let result = agent
        .request("PUT", &url)
        .set("x-amz-content-sha256", &payload_hash)
        .set("x-amz-date", &amz_date)
        .set("Authorization", &auth)
        .send_bytes(&[]);
    match result {
        Ok(response) => {
            let status = response.status();
            assert!(
                (200..300).contains(&status),
                "创建临时桶返回 HTTP {status}"
            );
        }
        Err(ureq::Error::Status(409, _)) => {}
        Err(ureq::Error::Status(status, _)) => panic!("创建临时桶失败 HTTP {status}"),
        Err(ureq::Error::Transport(error)) => {
            panic!("创建临时桶网络失败：{:?}", error.kind())
        }
    }
}

/// 只读探针：记录目录首屏读取期间的全部调用，禁止任何写入与列举。
struct ReadProbe<'a> {
    inner: &'a S3Storage,
    gets: RefCell<Vec<String>>,
    lists: RefCell<Vec<String>>,
    writes: RefCell<Vec<String>>,
}

impl<'a> ReadProbe<'a> {
    fn new(inner: &'a S3Storage) -> Self {
        Self {
            inner,
            gets: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
            writes: RefCell::new(Vec::new()),
        }
    }
}

impl SyncStorage for ReadProbe<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.gets.borrow_mut().push(key.to_string());
        self.inner.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.gets.borrow_mut().push(key.to_string());
        self.inner.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.writes.borrow_mut().push(format!("put:{key}"));
        self.inner.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.lists.borrow_mut().push(prefix.to_string());
        self.inner.list(prefix)
    }

    fn get_with_version(
        &self,
        key: &str,
    ) -> fullfold_core::Result<Option<VersionedBytes>> {
        self.gets.borrow_mut().push(format!("version:{key}"));
        self.inner.get_with_version(key)
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.writes.borrow_mut().push(format!("cas:{key}"));
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

/// 可在断线与恢复之间切换的本机 TCP 转发器（仅回环，用于真实断线恢复实测）。
struct ToggleProxy {
    addr: SocketAddr,
    enabled: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    connections: Arc<Mutex<Vec<TcpStream>>>,
    handle: Option<JoinHandle<()>>,
}

impl ToggleProxy {
    fn start(upstream: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let enabled = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(Mutex::new(Vec::new()));
        let thread_enabled = enabled.clone();
        let thread_stop = stop.clone();
        let thread_connections = connections.clone();
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((client, _)) => {
                        if !thread_enabled.load(Ordering::SeqCst) {
                            drop(client);
                            continue;
                        }
                        let Ok(server) = TcpStream::connect(upstream) else {
                            drop(client);
                            continue;
                        };
                        let _ = client.set_nonblocking(false);
                        let _ = server.set_nonblocking(false);
                        let _ = client.set_nodelay(true);
                        let _ = server.set_nodelay(true);
                        let client_read = client.try_clone().unwrap();
                        let server_read = server.try_clone().unwrap();
                        let client_write = client.try_clone().unwrap();
                        let server_write = server.try_clone().unwrap();
                        thread_connections
                            .lock()
                            .unwrap()
                            .extend([client, server]);
                        let _ = thread::spawn(move || {
                            let mut from = client_read;
                            let mut to = server_write;
                            let _ = std::io::copy(&mut from, &mut to);
                            let _ = to.shutdown(Shutdown::Both);
                        });
                        let _ = thread::spawn(move || {
                            let mut from = server_read;
                            let mut to = client_write;
                            let _ = std::io::copy(&mut from, &mut to);
                            let _ = to.shutdown(Shutdown::Both);
                        });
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
            enabled,
            stop,
            connections,
            handle: Some(handle),
        }
    }

    fn endpoint(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::SeqCst);
        let mut connections = self.connections.lock().unwrap();
        if on {
            connections.clear();
        } else {
            for stream in connections.drain(..) {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for ToggleProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for stream in self.connections.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn required_env(name: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => value,
        _ => panic!(
            "MinIO S3 e2e 缺少隔离环境变量 {name}；需显式使用 --ignored 并配置独立临时 MinIO 服务"
        ),
    }
}

#[test]
#[ignore = "需要本机独立 MinIO 的隔离配置"]
fn minio_roundtrip_conditional_recovery_and_catalog_readonly() {
    let endpoint = required_env("FULLFOLD_S3_E2E_ENDPOINT");
    let bucket = required_env("FULLFOLD_S3_E2E_BUCKET");
    let access_key = required_env("FULLFOLD_S3_E2E_ACCESS_KEY");
    let secret_key = required_env("FULLFOLD_S3_E2E_SECRET_KEY");
    let region = std::env::var("FULLFOLD_S3_E2E_REGION")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "us-east-1".to_string());
    let parsed = Url::parse(&endpoint).expect("endpoint 为合法 URL");
    let host = parsed.host_str().unwrap_or("");
    assert_eq!(parsed.scheme(), "http");
    assert!(
        matches!(host, "127.0.0.1" | "localhost" | "[::1]"),
        "MinIO e2e 只允许本机回环端点"
    );
    let port = parsed.port().expect("endpoint 必须带高位端口");

    create_bucket(&endpoint, &region, &bucket, &access_key, &secret_key);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let prefix = format!("ff-e2e-{}-{nanos}", std::process::id());
    let config = S3Config::new(
        &endpoint,
        &bucket,
        &region,
        &access_key,
        &secret_key,
    )
    .with_prefix(&prefix);
    let storage = S3Storage::new(config).unwrap();

    // 连接检查只读：列桶 + 读 library.json，不产生任何探针对象。
    storage.test_connection().unwrap();
    assert!(
        storage.list("").unwrap().is_empty(),
        "连接检查不得创建任何对象"
    );

    // 强 ETag 条件创建、冲突不覆盖、过期条件写不覆盖、并发仅一方成功。
    storage.put("probe/plain.txt", b"hello").unwrap();
    assert_eq!(
        storage.get("probe/plain.txt").unwrap().as_deref(),
        Some(b"hello".as_slice())
    );
    let created = storage
        .put_if_version("probe/manifest.json", b"version-1", None)
        .unwrap();
    let ConditionalPut::Written { version: v1 } = created else {
        panic!("首次条件创建应成功");
    };
    assert!(
        v1.starts_with('"') && v1.ends_with('"'),
        "版本戳应为强引号 ETag"
    );
    assert_eq!(
        storage
            .put_if_version("probe/manifest.json", b"conflict-write", None)
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(
        storage.get("probe/manifest.json").unwrap().as_deref(),
        Some(b"version-1".as_slice())
    );
    let ConditionalPut::Written { version: v2 } = storage
        .put_if_version("probe/manifest.json", b"version-2", Some(&v1))
        .unwrap()
    else {
        panic!("持最新 ETag 的条件更新应成功");
    };
    assert_eq!(
        storage
            .put_if_version("probe/manifest.json", b"stale-write", Some(&v1))
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(
        storage.get("probe/manifest.json").unwrap().as_deref(),
        Some(b"version-2".as_slice())
    );
    let barrier = Barrier::new(2);
    let (left, right) = thread::scope(|scope| {
        let left_storage = storage.clone();
        let right_storage = storage.clone();
        let left_version = v2.clone();
        let right_version = v2.clone();
        let barrier = &barrier;
        let left = scope.spawn(move || {
            barrier.wait();
            left_storage
                .put_if_version("probe/manifest.json", b"left", Some(&left_version))
                .unwrap()
        });
        let right = scope.spawn(move || {
            barrier.wait();
            right_storage
                .put_if_version("probe/manifest.json", b"right", Some(&right_version))
                .unwrap()
        });
        (left.join().unwrap(), right.join().unwrap())
    });
    let stored = storage.get("probe/manifest.json").unwrap().unwrap();
    match (left, right) {
        (ConditionalPut::Written { .. }, ConditionalPut::Conflict) => {
            assert_eq!(stored, b"left")
        }
        (ConditionalPut::Conflict, ConditionalPut::Written { .. }) => {
            assert_eq!(stored, b"right")
        }
        other => panic!("并发条件写应一胜一负：{other:?}"),
    }
    assert_eq!(
        storage.list("probe/").unwrap(),
        vec!["probe/manifest.json".to_string(), "probe/plain.txt".to_string()]
    );
    let keys_before_connection_check = storage.list("").unwrap();
    storage.test_connection().unwrap();
    assert_eq!(
        storage.list("").unwrap(),
        keys_before_connection_check,
        "对象已存在时连接检查也不得写入"
    );

    // 两个真实临时 Fullfold 图库：A 带图剪藏上传，空库 B 加入并拉取往返。
    let root = tempfile::tempdir().unwrap();
    let lib_a = Fullfold::open(root.path().join("lib_a")).unwrap();
    let lib_b = Fullfold::open(root.path().join("lib_b")).unwrap();
    assert_ne!(lib_a.info().id, lib_b.info().id);

    let inline_png = png_bytes(7);
    let cover_png = png_bytes(8);
    let markdown = "# MinIO 往返\n\n带图剪藏正文唯一内容。";
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/minio-article".to_string(),
            title: "MinIO 往返剪藏".to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文配图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(data_url(&inline_png)),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(data_url(&cover_png)),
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
            ..Default::default()
        }),
        tags: vec!["minio-e2e".to_string()],
        note: "minio note".to_string(),
        ..Default::default()
    };
    let id = lib_a
        .save_capture(&payload, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    lib_a.sync_enable().unwrap();
    let pushed = lib_a.sync_push(&storage).unwrap();
    assert_eq!(pushed.seq, Some(1));
    assert!(pushed.attachments_uploaded >= 1, "{pushed:?}");

    let joined = lib_b.sync_join(&storage).unwrap();
    assert_eq!(joined.library_id.as_deref(), Some(lib_a.info().id.as_str()));
    let pulled = lib_b.sync_pull(&storage).unwrap();
    assert!(pulled.items_created >= 1, "{pulled:?}");
    let item_a = lib_a.item(&id).unwrap();
    let item_b = lib_b.item(&id).unwrap();
    assert_eq!(item_a.title, "MinIO 往返剪藏");
    assert_eq!(item_b.title, item_a.title);
    let doc_a = lib_a.article(&id).unwrap();
    let doc_b = lib_b.article(&id).unwrap();
    assert!(
        fs::read_to_string(&doc_b.markdown_path)
            .unwrap()
            .contains("带图剪藏正文唯一内容")
    );
    let dir_a = doc_a.markdown_path.parent().unwrap().parent().unwrap();
    let dir_b = doc_b.markdown_path.parent().unwrap().parent().unwrap();
    assert_eq!(item_a.cover, item_b.cover);
    if let Some(cover) = item_a.cover.as_deref() {
        assert!(Path::new(dir_a).join(cover).is_file());
        assert_eq!(
            fs::read(dir_a.join(cover)).unwrap(),
            fs::read(dir_b.join(cover)).unwrap(),
            "封图像素字节应往返一致"
        );
    }
    assert_eq!(
        item_a
            .inline_images
            .iter()
            .map(|image| image.path.as_str())
            .collect::<Vec<_>>(),
        item_b
            .inline_images
            .iter()
            .map(|image| image.path.as_str())
            .collect::<Vec<_>>()
    );
    assert!(!item_a.inline_images.is_empty(), "正文配图应随剪藏落盘");
    for inline in &item_a.inline_images {
        assert!(Path::new(dir_a).join(&inline.path).is_file());
        assert_eq!(
            fs::read(dir_a.join(&inline.path)).unwrap(),
            fs::read(dir_b.join(&inline.path)).unwrap(),
            "正文配图字节应往返一致"
        );
    }

    // 反向改名：B 改名推送回 A。
    lib_b
        .patch(
            &id,
            &Patch {
                title: Some("乙端反向改名".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(lib_b.sync_push(&storage).unwrap().changes, 1);
    assert!(lib_a.sync_pull(&storage).unwrap().items_updated >= 1);
    assert_eq!(lib_a.item(&id).unwrap().title, "乙端反向改名");

    // 断线恢复：经可切换回环转发器断开连接，推送失败但保留待发；恢复后继续成功。
    let upstream = (host.trim_matches(['[', ']']), port)
        .to_socket_addrs()
        .unwrap()
        .next()
        .unwrap();
    let proxy = ToggleProxy::start(upstream);
    let proxy_storage = S3Storage::new(
        S3Config::new(proxy.endpoint(), &bucket, &region, &access_key, &secret_key)
            .with_prefix(&prefix),
    )
    .unwrap();
    proxy_storage.test_connection().unwrap();
    proxy.set_enabled(false);
    lib_b
        .patch(
            &id,
            &Patch {
                title: Some("断线恢复后的标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let network_error = lib_b.sync_push(&proxy_storage).unwrap_err().to_string();
    assert!(network_error.contains("网络"), "{network_error}");
    assert!(lib_b.sync_status().unwrap().pending_changes >= 1);
    lib_a.sync_pull(&storage).unwrap();
    assert_eq!(lib_a.item(&id).unwrap().title, "乙端反向改名");
    proxy.set_enabled(true);
    let resumed = lib_b.sync_push(&proxy_storage).unwrap();
    assert_eq!(resumed.changes, 1);
    assert!(lib_a.sync_pull(&storage).unwrap().items_updated >= 1);
    assert_eq!(lib_a.item(&id).unwrap().title, "断线恢复后的标题");

    // 目录首屏只读：只 GET 清单/页/预览，零写入、零列举、零对象变化。
    let keys_before_catalog = storage.list("").unwrap();
    let probe = ReadProbe::new(&storage);
    let cache = root.path().join("catalog-cache");
    let reader = CatalogReader::new(&probe, lib_a.info().id.as_str(), &cache);
    let slice = reader.open_recent().unwrap();
    let entry = slice
        .items
        .iter()
        .find(|item| item.entry.id == id)
        .expect("目录首屏应包含已同步条目");
    let body = reader.read_body(&entry.entry).unwrap();
    assert!(String::from_utf8_lossy(&body).contains("带图剪藏正文唯一内容"));
    assert!(
        probe.writes.borrow().is_empty(),
        "目录读取不得写入：{:?}",
        probe.writes.borrow()
    );
    assert!(
        probe.lists.borrow().is_empty(),
        "目录首屏不得全量列举：{:?}",
        probe.lists.borrow()
    );
    assert!(!probe.gets.borrow().is_empty());
    assert_eq!(storage.list("").unwrap(), keys_before_catalog);
}
