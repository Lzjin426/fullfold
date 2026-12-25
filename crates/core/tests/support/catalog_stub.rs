//! Catalog 发布测试共享的 loopback stub 与图库辅助（由测试目标经 #[path] 引入）。
//!
//! 全部图库与配置目录都在临时目录，远端为本机 `127.0.0.1` loopback stub，
//! 不访问外网、不读写真实图库。

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fullfold_core::sync::*;
use fullfold_core::{Backend, Fullfold, ImportSource};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use serde_json::{json, Value};

// ---------------------------------------------------------------- 图库辅助

fn png_bytes(color: [u8; 3]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(64 * 48 * 3).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 64, 48, ExtendedColorType::Rgb8)
        .expect("编码 PNG");
    bytes
}

fn import_png(backend: &Fullfold, name: &str, color: [u8; 3]) -> String {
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

pub fn setup_library(root: &Path) -> Vec<String> {
    let backend = Fullfold::open(root).unwrap();
    let first = import_png(&backend, "one.png", [200, 30, 30]);
    let second = import_png(&backend, "two.png", [30, 200, 30]);
    vec![first, second]
}

pub fn engine(root: &Path, config: &Path) -> SyncEngine {
    let engine = SyncEngine::open(root, config, "Alice 的电脑").unwrap();
    if !engine.paths().state_path().is_file() {
        engine.start_sync_scope(SyncScope::default()).unwrap();
    }
    engine
}

// ---------------------------------------------------------------- loopback stub

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Worker,
    S3,
    WebDav,
}

#[derive(Clone)]
pub struct StubConfig {
    pub mode: Mode,
    pub catalog_supported: bool,
    pub always_conflict_catalog_put: bool,
    /// Worker 是否提供 `GET /v1/library`（旧 Worker 无该路由 → 404 not_found）。
    pub library_route_supported: bool,
    /// Worker 服务端签发的 `library_id`（与桌面本地 `library_id` 不同）。
    pub server_library_id: String,
}

struct StubState {
    config: StubConfig,
    files: BTreeMap<String, Vec<u8>>,
    head_body: Option<Vec<u8>>,
    head_token: Option<String>,
    catalog: Option<(Vec<u8>, String)>,
    requests: Vec<(String, String)>,
    catalog_put_calls: usize,
    catalog_put_fail_remaining: usize,
    fail_object_put_sha: Option<String>,
    next_token: u64,
}

type Resp = (u16, Vec<(String, String)>, Vec<u8>);

pub struct Stub {
    addr: String,
    state: Arc<Mutex<StubState>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

fn json_resp(status: u16, value: Value) -> Resp {
    (
        status,
        vec![(
            "Content-Type".to_string(),
            "application/json; charset=utf-8".to_string(),
        )],
        serde_json::to_vec(&value).expect("序列化 stub 响应"),
    )
}

fn err_resp(status: u16, code: &str) -> Resp {
    json_resp(status, json!({"error": {"code": code, "message": code}}))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_chunk(stream: &mut TcpStream, temp: &mut [u8]) -> Result<usize, ()> {
    loop {
        match stream.read(temp) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(1));
                return Err(());
            }
            Err(_) => return Err(()),
        }
    }
}

fn write_all(stream: &mut TcpStream, data: &[u8]) {
    let mut written = 0;
    while written < data.len() {
        match stream.write(&data[written..]) {
            Ok(0) => return,
            Ok(count) => written += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
}

impl Stub {
    pub fn start(mode: Mode) -> Self {
        Self::start_with(StubConfig {
            mode,
            catalog_supported: true,
            always_conflict_catalog_put: false,
            library_route_supported: true,
            server_library_id: "lib_worker_server_issued_01".to_string(),
        })
    }

    pub fn start_with(config: StubConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let state = Arc::new(Mutex::new(StubState {
            config,
            files: BTreeMap::new(),
            head_body: None,
            head_token: None,
            catalog: None,
            requests: Vec::new(),
            catalog_put_calls: 0,
            catalog_put_fail_remaining: 0,
            fail_object_put_sha: None,
            next_token: 0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let join = {
            let state = state.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let state = state.clone();
                            thread::spawn(move || handle_connection(stream, &state));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(_) => break,
                    }
                }
            })
        };
        Self {
            addr,
            state,
            stop,
            join: Some(join),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn worker_remote(&self) -> SelfHostedRemote {
        SelfHostedRemote::new(SelfHostConfig {
            url: self.base_url(),
            connection_key: "qk_example_test_key_0123456789".to_string(),
        })
        .unwrap()
    }

    pub fn s3_remote(&self) -> S3Remote {
        S3Remote::new(
            S3Config::new(self.base_url(), "bucket", "alice-access", "alice-secret")
                .with_prefix("fullfold")
                .with_path_style(true),
        )
        .unwrap()
    }

    pub fn webdav_remote(&self) -> WebDavRemote {
        WebDavRemote::new(
            WebDavConfig::new(format!("{}/dav", self.base_url()), "alice", "app-password")
                .with_directory("/Fullfold")
                .with_min_request_interval_ms(0),
        )
        .unwrap()
    }

    pub fn object(&self, relative: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().files.get(relative).cloned()
    }

    pub fn catalog_bytes(&self) -> Option<Vec<u8>> {
        let state = self.state.lock().unwrap();
        match state.config.mode {
            Mode::Worker => state.catalog.as_ref().map(|(bytes, _)| bytes.clone()),
            _ => state.files.get("catalog/manifest.json").cloned(),
        }
    }

    /// 该 stub 预期收到的 catalog `library_id`：Worker 为服务端签发 id，S3/WebDAV 为本地 id。
    pub fn catalog_library_id(&self, local_library_id: &str) -> String {
        let state = self.state.lock().unwrap();
        if state.config.mode == Mode::Worker {
            state.config.server_library_id.clone()
        } else {
            local_library_id.to_string()
        }
    }

    /// 模拟远端被清空：删除 catalog 清单与全部 `o/` 对象（保留 head 与连接状态）。
    pub fn clear_remote_catalog_and_objects(&self) {
        let mut state = self.state.lock().unwrap();
        match state.config.mode {
            Mode::Worker => state.catalog = None,
            _ => {
                state.files.remove("catalog/manifest.json");
            }
        }
        state.files.retain(|key, _| !key.starts_with("o/"));
    }

    pub fn catalog_etag(&self) -> Option<String> {
        let state = self.state.lock().unwrap();
        match state.config.mode {
            Mode::Worker => state.catalog.as_ref().map(|(_, etag)| etag.clone()),
            _ => state
                .files
                .get("catalog/manifest.json")
                .map(|bytes| sha256_hex(bytes)),
        }
    }

    pub fn seed_catalog(&self, library_id: &str, generated_at_ms: i64) {
        let manifest = CatalogManifest {
            v: CATALOG_VERSION,
            library_id: library_id.to_string(),
            item_count: 0,
            generated_at_ms,
            shards: Vec::new(),
        };
        let bytes = canonical_manifest_json(&manifest).into_bytes();
        let etag = sha256_hex(&bytes);
        let mut state = self.state.lock().unwrap();
        match state.config.mode {
            Mode::Worker => state.catalog = Some((bytes, etag)),
            _ => {
                state.files.insert("catalog/manifest.json".into(), bytes);
            }
        }
    }

    pub fn fail_catalog_put_times(&self, count: usize) {
        self.state.lock().unwrap().catalog_put_fail_remaining = count;
    }

    pub fn fail_object_put_once(&self, sha: &str) {
        self.state.lock().unwrap().fail_object_put_sha = Some(sha.to_string());
    }

    pub fn catalog_put_calls(&self) -> usize {
        self.state.lock().unwrap().catalog_put_calls
    }

    pub fn put_counts_for_sha(&self, sha: &str) -> usize {
        let suffix = format!("/o/{sha}");
        self.state
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|(method, path)| method == "PUT" && path.ends_with(&suffix))
            .count()
    }

    pub fn total_object_puts(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|(method, path)| method == "PUT" && path.contains("/o/"))
            .count()
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.addr);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<StubState>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut temp = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buffer, b"\r\n\r\n") {
            break pos;
        }
        match read_chunk(&mut stream, &mut temp) {
            Ok(0) | Err(()) => return,
            Ok(read) => buffer.extend_from_slice(&temp[..read]),
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return;
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        match read_chunk(&mut stream, &mut temp) {
            Ok(0) | Err(()) => break,
            Ok(read) => body.extend_from_slice(&temp[..read]),
        }
    }
    body.truncate(content_length);

    let path = target.split('?').next().unwrap_or(&target).to_string();
    let (status, extra_headers, response_body) = {
        let mut guard = state.lock().unwrap();
        guard.requests.push((method.clone(), path.clone()));
        build_response(&mut guard, &method, &path, &headers, &body)
    };
    let mut out = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        reason(status),
        response_body.len()
    );
    for (name, value) in extra_headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    write_all(&mut stream, out.as_bytes());
    write_all(&mut stream, &response_body);
    let _ = stream.flush();
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        207 => "Multi-Status",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        412 => "Precondition Failed",
        422 => "Unprocessable Entity",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

fn fresh_token(state: &mut StubState) -> String {
    state.next_token += 1;
    format!("token-{}", state.next_token)
}

fn strip_quotes(value: &str) -> String {
    value.trim().trim_matches('"').to_string()
}

fn build_response(
    state: &mut StubState,
    method: &str,
    path: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> Resp {
    let mode = state.config.mode;
    if mode != Mode::Worker {
        if method == "MKCOL" {
            return (201, vec![], vec![]);
        }
        if method == "PROPFIND" {
            return (
                207,
                vec![("Content-Type".into(), "application/xml".into())],
                b"<d:multistatus xmlns:d=\"DAV:\"/>".to_vec(),
            );
        }
    }
    match mode {
        Mode::Worker => worker_response(state, method, path, body),
        Mode::S3 => {
            let prefix = "/bucket/fullfold/";
            match path.strip_prefix(prefix) {
                Some(key) => object_routes(state, method, key, headers, body),
                None => err_resp(404, "not_found"),
            }
        }
        Mode::WebDav => {
            let prefix = "/dav/Fullfold/";
            match path.strip_prefix(prefix) {
                Some(key) => object_routes(state, method, key, headers, body),
                None => err_resp(404, "not_found"),
            }
        }
    }
}

fn worker_response(state: &mut StubState, method: &str, path: &str, body: &[u8]) -> Resp {
    if path == "/v1/head" {
        return match method {
            "GET" => match &state.head_body {
                Some(head) => {
                    let value: Value = serde_json::from_slice(head).unwrap_or(Value::Null);
                    json_resp(
                        200,
                        json!({"head": value, "etag": state.head_token.clone()}),
                    )
                }
                None => err_resp(404, "no_head"),
            },
            "PUT" => {
                let Ok(value) = serde_json::from_slice::<Value>(body) else {
                    return err_resp(400, "invalid_request");
                };
                let expected = match value.get("expected_etag") {
                    Some(Value::String(text)) => Some(text.clone()),
                    Some(Value::Null) | None => None,
                    _ => return err_resp(400, "invalid_request"),
                };
                if expected != state.head_token {
                    let current = state
                        .head_body
                        .as_ref()
                        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
                        .unwrap_or(Value::Null);
                    return json_resp(
                        409,
                        json!({
                            "error": {"code": "conflict", "message": "conflict"},
                            "current": current,
                            "etag": state.head_token,
                        }),
                    );
                }
                let Some(head) = value.get("head").cloned() else {
                    return err_resp(400, "invalid_head");
                };
                let token = fresh_token(state);
                state.head_body = Some(serde_json::to_vec(&head).unwrap());
                state.head_token = Some(token.clone());
                json_resp(200, json!({"etag": token}))
            }
            _ => err_resp(405, "method_not_allowed"),
        };
    }
    if path == "/v1/library" {
        if method != "GET" {
            return err_resp(405, "method_not_allowed");
        }
        if !state.config.library_route_supported {
            return err_resp(404, "not_found");
        }
        return json_resp(200, json!({"library_id": state.config.server_library_id}));
    }
    if path == "/v1/catalog" {
        if !state.config.catalog_supported {
            return err_resp(404, "not_found");
        }
        return match method {
            "GET" => match &state.catalog {
                Some((bytes, etag)) => {
                    let manifest = String::from_utf8_lossy(bytes);
                    let payload = format!("{{\"manifest\":{manifest},\"etag\":\"{etag}\"}}");
                    (
                        200,
                        vec![("Content-Type".into(), "application/json".into())],
                        payload.into_bytes(),
                    )
                }
                None => err_resp(404, "no_catalog"),
            },
            "PUT" => catalog_put(state, body),
            _ => err_resp(405, "method_not_allowed"),
        };
    }
    if let Some(key) = path.strip_prefix("/v1/objects/") {
        return object_routes(state, method, key, &BTreeMap::new(), body);
    }
    err_resp(404, "not_found")
}

fn catalog_conflict_resp(state: &StubState) -> Resp {
    match &state.catalog {
        Some((bytes, etag)) => {
            let manifest = String::from_utf8_lossy(bytes);
            let payload = format!(
                "{{\"error\":{{\"code\":\"conflict\",\"message\":\"conflict\"}},\"current\":{manifest},\"etag\":\"{etag}\"}}"
            );
            (
                409,
                vec![("Content-Type".into(), "application/json".into())],
                payload.into_bytes(),
            )
        }
        None => json_resp(
            409,
            json!({
                "error": {"code": "conflict", "message": "conflict"},
                "current": null,
                "etag": null,
            }),
        ),
    }
}

fn catalog_put(state: &mut StubState, body: &[u8]) -> Resp {
    state.catalog_put_calls += 1;
    if state.catalog_put_fail_remaining > 0 {
        state.catalog_put_fail_remaining -= 1;
        return err_resp(500, "storage_error");
    }
    if state.config.always_conflict_catalog_put {
        return catalog_conflict_resp(state);
    }
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return err_resp(400, "invalid_request");
    };
    let expected = match value.get("expected_etag") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Null) => None,
        _ => return err_resp(400, "invalid_request"),
    };
    let Some(manifest_value) = value.get("manifest").cloned() else {
        return err_resp(400, "invalid_request");
    };
    let Ok(manifest) = serde_json::from_value::<CatalogManifest>(manifest_value) else {
        return err_resp(422, "invalid_catalog");
    };
    if validate_catalog_manifest(&manifest, None).is_err() {
        return err_resp(422, "invalid_catalog");
    }
    let current_etag = state.catalog.as_ref().map(|(_, etag)| etag.clone());
    if expected != current_etag {
        return catalog_conflict_resp(state);
    }
    let bytes = canonical_manifest_json(&manifest).into_bytes();
    let etag = sha256_hex(&bytes);
    state.catalog = Some((bytes, etag.clone()));
    json_resp(200, json!({"etag": etag}))
}

fn object_routes(
    state: &mut StubState,
    method: &str,
    key: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> Resp {
    if key == "head.json" {
        return match method {
            "GET" | "HEAD" => match (&state.head_body, &state.head_token) {
                (Some(head), Some(token)) => (
                    200,
                    vec![("ETag".into(), format!("\"{token}\""))],
                    head.clone(),
                ),
                _ => (404, vec![], vec![]),
            },
            "PUT" => {
                if let Some(none_match) = headers.get("if-none-match") {
                    if none_match.trim() == "*" && state.head_body.is_some() {
                        return (412, vec![], vec![]);
                    }
                }
                if let Some(if_match) = headers.get("if-match") {
                    let current = state.head_token.clone().unwrap_or_default();
                    if strip_quotes(if_match) != current {
                        return (412, vec![], vec![]);
                    }
                }
                let token = fresh_token(state);
                state.head_body = Some(body.to_vec());
                state.head_token = Some(token.clone());
                (
                    200,
                    vec![("ETag".into(), format!("\"{token}\""))],
                    vec![],
                )
            }
            _ => (405, vec![], vec![]),
        };
    }
    if key == "catalog/manifest.json" {
        return match method {
            "GET" | "HEAD" => match state.files.get(key) {
                Some(bytes) => (
                    200,
                    vec![("Content-Type".into(), "application/json".into())],
                    bytes.clone(),
                ),
                None => (404, vec![], vec![]),
            },
            "PUT" => {
                state.catalog_put_calls += 1;
                if state.catalog_put_fail_remaining > 0 {
                    state.catalog_put_fail_remaining -= 1;
                    return err_resp(500, "storage_error");
                }
                state.files.insert(key.to_string(), body.to_vec());
                (200, vec![], vec![])
            }
            _ => (405, vec![], vec![]),
        };
    }
    let Some(sha) = key.strip_prefix("o/").filter(|sha| is_valid_sha256_hex(sha)) else {
        if !key.contains('/') {
            return err_resp(400, "invalid_object_key");
        }
        // 非 o/ 对象（t/m/i/c 等）同样按内容键存储，便于引擎往返。
        return match method {
            "GET" => match state.files.get(key) {
                Some(bytes) => (200, vec![], bytes.clone()),
                None => err_resp(404, "not_found"),
            },
            "PUT" => {
                state.files.insert(key.to_string(), body.to_vec());
                json_resp(201, json!({"ok": true, "etag": key}))
            }
            "DELETE" => {
                state.files.remove(key);
                json_resp(200, json!({"ok": true}))
            }
            "HEAD" => {
                if state.files.contains_key(key) {
                    (200, vec![], vec![])
                } else {
                    (404, vec![], vec![])
                }
            }
            _ => err_resp(405, "method_not_allowed"),
        };
    };
    match method {
        "HEAD" => {
            if state.files.contains_key(key) {
                (200, vec![("ETag".into(), format!("\"{sha}\""))], vec![])
            } else {
                (404, vec![], vec![])
            }
        }
        "GET" => match state.files.get(key) {
            Some(bytes) => (200, vec![], bytes.clone()),
            None => err_resp(404, "not_found"),
        },
        "PUT" => {
            if state.fail_object_put_sha.as_deref() == Some(sha) {
                state.fail_object_put_sha = None;
                return err_resp(500, "storage_error");
            }
            if sha256_hex(body) != sha {
                return err_resp(422, "invalid_object");
            }
            state.files.insert(key.to_string(), body.to_vec());
            json_resp(201, json!({"ok": true, "etag": sha}))
        }
        "DELETE" => {
            state.files.remove(key);
            json_resp(200, json!({"ok": true}))
        }
        _ => err_resp(405, "method_not_allowed"),
    }
}

pub fn assert_published(stub: &Stub, root: &Path, library_id: &str, generated_at_ms: i64) {
    let built = build_catalog(root, library_id, generated_at_ms).expect("构建期望 catalog");
    let canonical = canonical_manifest_json(&built.manifest).into_bytes();
    let published = stub.catalog_bytes().expect("远端必须有 manifest");
    assert_eq!(published, canonical, "manifest 必须逐字节等于规范字节");
    assert_eq!(
        stub.catalog_etag().as_deref(),
        Some(sha256_hex(&canonical).as_str()),
        "etag 必须等于 sha256(规范 manifest 字节)"
    );
    let parsed = parse_catalog_manifest(&published, Some(library_id)).expect("manifest 可解析");
    assert_eq!(parsed.item_count, 2);
    assert!(!built.previews.is_empty(), "图片条目应生成预览");
    for (sha, bytes) in &built.previews {
        let stored = stub.object(&format!("o/{sha}")).expect("预览对象必须存在");
        assert_eq!(&stored, bytes, "预览字节必须一致");
        assert_eq!(sha256_hex(&stored), *sha);
    }
    let mut items = 0i64;
    for reference in &parsed.shards {
        let stored = stub
            .object(&format!("o/{}", reference.sha256))
            .expect("分片对象必须存在");
        assert_eq!(stored.len() as i64, reference.bytes);
        assert_eq!(sha256_hex(&stored), reference.sha256);
        let shard = parse_catalog_shard(&stored, Some(library_id)).expect("分片可解析");
        items += shard.items.len() as i64;
    }
    assert_eq!(items, parsed.item_count);
}
