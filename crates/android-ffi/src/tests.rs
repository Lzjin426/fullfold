use super::*;
use fullfold_core::sync::catalog::{
    canonical_shard_json, CatalogItemKind, CatalogItemStatus, CatalogPreview, CatalogPreviewFormat,
    CatalogShardRef,
};
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const ITEM_0201: &str = "2026/2026-12/cap_01j9samp1e0000000000000201";
const ITEM_0202: &str = "2026/2026-12/cap_01j9samp1e0000000000000202";
const WORKER_TOKEN: &str = "qm_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopq";
const WORKER_TOKEN_ID: &str = "mt_ABCDEFGHIJKLMNOPQRSTUV";
const PAIR_CODE: &str = "qp_0123456789abcdef0123";
const LIB_ID: &str = "lib_alice";

fn item_0201_json() -> &'static [u8] {
    include_bytes!("../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000201/item.json")
}
fn item_0202_json() -> &'static [u8] {
    include_bytes!("../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000202/item.json")
}
fn original_0201_png() -> &'static [u8] {
    include_bytes!(
        "../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000201/files/original.png"
    )
}
fn original_0202_jpg() -> &'static [u8] {
    include_bytes!(
        "../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000202/files/original.jpg"
    )
}
fn library_json() -> &'static [u8] {
    include_bytes!("../../../shared-mock/.fullfold/library.json")
}

fn sample_preview_bytes() -> &'static [u8] {
    b"\x89PNG\r\n\x1a\npreview-fixture-bytes"
}

struct Fixture {
    routes: HashMap<String, Vec<u8>>,
    tree_key: String,
}

fn sha(bytes: &[u8]) -> String {
    fullfold_core::sync::protocol::sha256_hex(bytes)
}

fn build_fixture() -> Fixture {
    let mut routes = HashMap::new();
    let mut put = |rel: &str, bytes: &[u8]| {
        routes.insert(format!("sync/{rel}"), bytes.to_vec());
    };
    put(&format!("o/{}", sha(library_json())), library_json());
    put(&format!("o/{}", sha(item_0201_json())), item_0201_json());
    put(&format!("o/{}", sha(item_0202_json())), item_0202_json());
    put(&format!("o/{}", sha(original_0201_png())), original_0201_png());
    put(&format!("o/{}", sha(original_0202_jpg())), original_0202_jpg());
    let entries = vec![
        TreeEntry {
            path: "meta/library.json".into(),
            sha: sha(library_json()),
            size: library_json().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0201}/files/original.png"),
            sha: sha(original_0201_png()),
            size: original_0201_png().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0201}/item.json"),
            sha: sha(item_0201_json()),
            size: item_0201_json().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0202}/files/original.jpg"),
            sha: sha(original_0202_jpg()),
            size: original_0202_jpg().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0202}/item.json"),
            sha: sha(item_0202_json()),
            size: item_0202_json().len() as u64,
            chunked: false,
        },
    ];
    let tree = Tree::new(entries).expect("合法树");
    let tree_bytes = tree.canonical_bytes();
    let tree_key = tree.sha();
    routes.insert(format!("sync/t/{tree_key}"), tree_bytes);
    let commit = Commit::new(
        1,
        tree_key.clone(),
        vec![],
        "alice-device",
        "Alice 的 AVD",
        1_796_000_000_000,
        "spike fixture",
    );
    let commit_key = commit.sha();
    routes.insert(format!("sync/m/{commit_key}"), commit.canonical_bytes());
    let head = Head::new(
        1,
        commit_key.clone(),
        "01hzheadidspike",
        1_796_000_000_500,
        "alice-device",
    );
    routes.insert("sync/head.json".to_string(), head.to_json_bytes());
    Fixture { routes, tree_key }
}

impl Fixture {
    fn key(&self, rel: &str) -> String {
        format!("sync/{rel}")
    }
}

struct TestServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(
        routes: HashMap<String, Vec<u8>>,
        delay: Duration,
        tamper: Option<(String, Vec<u8>)>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        listener.set_nonblocking(true).expect("非阻塞监听");
        let port = listener.local_addr().expect("本地地址").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let routes = Arc::new(routes);
        let tamper = tamper.map(|(key, bytes)| (key, Arc::new(bytes)));
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let routes = Arc::clone(&routes);
                        let tamper = tamper.clone();
                        thread::spawn(move || {
                            handle_conn(stream, &routes, delay, tamper.as_ref())
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_conn(
    mut stream: TcpStream,
    routes: &HashMap<String, Vec<u8>>,
    delay: Duration,
    tamper: Option<&(String, Arc<Vec<u8>>)>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_start_matches('/')
        .to_string();
    if !delay.is_zero() {
        thread::sleep(delay);
    }
    let body = match tamper {
        Some((key, bytes)) if *key == path => Some(bytes.as_ref().as_slice()),
        _ => routes.get(&path).map(Vec::as_slice),
    };
    match body {
        Some(bytes) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(bytes);
        }
        None => {
            let head =
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
        }
    }
    let _ = stream.flush();
}

// ---------------------------------------------------------------- Worker mock

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    authorization: Option<String>,
    body: String,
}

#[derive(Debug, Clone)]
struct MockResponse {
    status: u16,
    body: Vec<u8>,
}

fn json_response(status: u16, value: Value) -> MockResponse {
    MockResponse {
        status,
        body: serde_json::to_vec(&value).expect("JSON 序列化"),
    }
}

fn bytes_response(status: u16, bytes: &[u8]) -> MockResponse {
    MockResponse {
        status,
        body: bytes.to_vec(),
    }
}

fn not_found_response() -> MockResponse {
    json_response(
        404,
        json!({"error": {"code": "not_found", "message": "not found"}}),
    )
}

struct MockServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&RecordedRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        listener.set_nonblocking(true).expect("非阻塞监听");
        let port = listener.local_addr().expect("本地地址").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs = Arc::clone(&requests);
        let handler: Arc<dyn Fn(&RecordedRequest) -> MockResponse + Send + Sync> =
            Arc::new(handler);
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let handler = Arc::clone(&handler);
                        let reqs = Arc::clone(&reqs);
                        thread::spawn(move || handle_mock_conn(stream, handler.as_ref(), &reqs));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
            requests,
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("请求记录锁").clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_mock_conn(
    mut stream: TcpStream,
    handler: &(dyn Fn(&RecordedRequest) -> MockResponse + Send + Sync),
    requests: &Arc<Mutex<Vec<RecordedRequest>>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(2000)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.trim().is_empty() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut content_length = 0usize;
    let mut authorization = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_string());
            }
        }
    }
    let mut body = vec![0u8; content_length.min(1024 * 1024)];
    if !body.is_empty() && reader.read_exact(&mut body).is_err() {
        return;
    }
    let recorded = RecordedRequest {
        method,
        target,
        authorization,
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    requests.lock().expect("请求记录锁").push(recorded.clone());
    let response = handler(&recorded);
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        reason,
        response.body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
}

fn mock_from_routes(routes: HashMap<String, MockResponse>) -> MockServer {
    MockServer::start(move |req| {
        let path = req.target.split('?').next().unwrap_or("/");
        routes.get(path).cloned().unwrap_or_else(not_found_response)
    })
}

fn worker_config(server: &MockServer, token: Option<&str>) -> ReadConfig {
    ReadConfig {
        base_url: server.base_url(),
        prefix: String::new(),
        timeout_ms: 3000,
        auth_token: token.map(str::to_string),
        api_style: "worker_v1".to_string(),
    }
}

fn config(server: &TestServer, timeout_ms: u32) -> ReadConfig {
    ReadConfig {
        base_url: server.base_url(),
        prefix: "sync".to_string(),
        timeout_ms,
        auth_token: None,
        api_style: "path".to_string(),
    }
}

// ---------------------------------------------------------------- Worker fixtures

struct WorkerTreeFixture {
    routes: HashMap<String, MockResponse>,
}

fn build_worker_tree_routes() -> WorkerTreeFixture {
    let mut routes = HashMap::new();
    let mut put = |path: String, bytes: &[u8]| {
        routes.insert(path, bytes_response(200, bytes));
    };
    put(format!("/v1/objects/o/{}", sha(library_json())), library_json());
    put(format!("/v1/objects/o/{}", sha(item_0201_json())), item_0201_json());
    put(format!("/v1/objects/o/{}", sha(item_0202_json())), item_0202_json());
    put(
        format!("/v1/objects/o/{}", sha(original_0201_png())),
        original_0201_png(),
    );
    put(
        format!("/v1/objects/o/{}", sha(original_0202_jpg())),
        original_0202_jpg(),
    );
    let entries = vec![
        TreeEntry {
            path: "meta/library.json".into(),
            sha: sha(library_json()),
            size: library_json().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0201}/files/original.png"),
            sha: sha(original_0201_png()),
            size: original_0201_png().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0201}/item.json"),
            sha: sha(item_0201_json()),
            size: item_0201_json().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0202}/files/original.jpg"),
            sha: sha(original_0202_jpg()),
            size: original_0202_jpg().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0202}/item.json"),
            sha: sha(item_0202_json()),
            size: item_0202_json().len() as u64,
            chunked: false,
        },
    ];
    let tree = Tree::new(entries).expect("合法树");
    let tree_bytes = tree.canonical_bytes();
    let tree_sha = tree.sha();
    routes.insert(
        format!("/v1/objects/t/{tree_sha}"),
        bytes_response(200, &tree_bytes),
    );
    let commit = Commit::new(
        1,
        tree_sha,
        vec![],
        "alice-device",
        "Alice 的 AVD",
        1_796_000_000_000,
        "worker fixture",
    );
    let commit_sha = commit.sha();
    routes.insert(
        format!("/v1/objects/m/{commit_sha}"),
        bytes_response(200, &commit.canonical_bytes()),
    );
    let head = Head::new(
        1,
        commit_sha,
        "01hzheadidworker",
        1_796_000_000_500,
        "alice-device",
    );
    let head_value: Value =
        serde_json::from_slice(&head.to_json_bytes()).expect("head 转 JSON");
    routes.insert(
        "/v1/head".to_string(),
        json_response(200, json!({"head": head_value, "etag": "01hzheadidworker"})),
    );
    WorkerTreeFixture { routes }
}

struct CatalogFixture {
    manifest: CatalogManifest,
    shard_bytes: Vec<Vec<u8>>,
    preview_sha: String,
    preview_bytes: Vec<u8>,
}

fn catalog_item(
    id: &str,
    kind: CatalogItemKind,
    status: CatalogItemStatus,
    preview: Option<CatalogPreview>,
) -> CatalogItem {
    CatalogItem {
        id: id.to_string(),
        kind,
        title: format!("Title {id}"),
        folders: Vec::new(),
        tags: Vec::new(),
        status,
        deleted: false,
        added_at_ms: 10,
        updated_at_ms: 20,
        bytes: 30,
        sha256: Some(sha(id.as_bytes())),
        content_sha256: None,
        preview,
    }
}

fn build_catalog_fixture() -> CatalogFixture {
    let preview_bytes = sample_preview_bytes().to_vec();
    let preview_sha = sha(&preview_bytes);
    let first = CatalogItem {
        id: "cap_0101".into(),
        kind: CatalogItemKind::Image,
        title: "晨雾渐变".into(),
        folders: vec!["f_alpha".into()],
        tags: vec!["tag1".into(), "tag2".into()],
        status: CatalogItemStatus::Filed,
        deleted: false,
        added_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_500,
        bytes: 1234,
        sha256: Some(sha(b"original-0101")),
        content_sha256: None,
        preview: Some(CatalogPreview {
            sha256: preview_sha.clone(),
            bytes: preview_bytes.len() as i64,
            w: 320,
            h: 240,
            format: CatalogPreviewFormat::Webp,
        }),
    };
    let mut video = catalog_item(
        "cap_0202",
        CatalogItemKind::Video,
        CatalogItemStatus::Filed,
        None,
    );
    video.sha256 = None;
    video.content_sha256 = Some(sha(b"video-0202"));
    let mut deleted = catalog_item(
        "cap_0301",
        CatalogItemKind::Article,
        CatalogItemStatus::Archived,
        None,
    );
    deleted.deleted = true;
    let shards = vec![
        CatalogShard {
            v: 1,
            library_id: LIB_ID.into(),
            items: vec![
                first,
                catalog_item(
                    "cap_0102",
                    CatalogItemKind::Article,
                    CatalogItemStatus::Inbox,
                    None,
                ),
            ],
        },
        CatalogShard {
            v: 1,
            library_id: LIB_ID.into(),
            items: vec![
                catalog_item(
                    "cap_0201",
                    CatalogItemKind::Image,
                    CatalogItemStatus::Inbox,
                    None,
                ),
                video,
            ],
        },
        CatalogShard {
            v: 1,
            library_id: LIB_ID.into(),
            items: vec![deleted],
        },
    ];
    let shard_bytes: Vec<Vec<u8>> = shards
        .iter()
        .map(|shard| canonical_shard_json(shard).into_bytes())
        .collect();
    let refs = shard_bytes
        .iter()
        .map(|bytes| CatalogShardRef {
            sha256: sha(bytes),
            bytes: bytes.len() as i64,
        })
        .collect();
    let manifest = CatalogManifest {
        v: 1,
        library_id: LIB_ID.into(),
        item_count: 5,
        generated_at_ms: 1_700_000_003_000,
        shards: refs,
    };
    CatalogFixture {
        manifest,
        shard_bytes,
        preview_sha,
        preview_bytes,
    }
}

fn catalog_object_routes(fixture: &CatalogFixture) -> HashMap<String, MockResponse> {
    let mut routes = HashMap::new();
    for bytes in &fixture.shard_bytes {
        routes.insert(
            format!("/v1/objects/o/{}", sha(bytes)),
            bytes_response(200, bytes),
        );
    }
    routes.insert(
        format!("/v1/objects/o/{}", fixture.preview_sha),
        bytes_response(200, &fixture.preview_bytes),
    );
    routes
}

fn full_catalog_routes(
    fixture: &CatalogFixture,
    tree: &WorkerTreeFixture,
) -> HashMap<String, MockResponse> {
    let mut routes = tree.routes.clone();
    routes.extend(catalog_object_routes(fixture));
    routes.insert(
        "/v1/library".to_string(),
        json_response(200, json!({"library_id": LIB_ID})),
    );
    routes.insert(
        "/v1/catalog".to_string(),
        json_response(
            200,
            json!({"manifest": fixture.manifest, "etag": "test-etag"}),
        ),
    );
    routes
}

fn single_shard_manifest(shard_bytes: &[u8], item_count: i64) -> CatalogManifest {
    CatalogManifest {
        v: 1,
        library_id: LIB_ID.into(),
        item_count,
        generated_at_ms: 1_700_000_003_000,
        shards: vec![CatalogShardRef {
            sha256: sha(shard_bytes),
            bytes: shard_bytes.len() as i64,
        }],
    }
}

fn run_manifest_case(
    manifest: CatalogManifest,
    extra_routes: HashMap<String, MockResponse>,
) -> Result<MobileCatalogPage, FfiError> {
    let tree = build_worker_tree_routes();
    let mut routes = tree.routes;
    routes.extend(extra_routes);
    routes.insert(
        "/v1/library".to_string(),
        json_response(200, json!({"library_id": LIB_ID})),
    );
    routes.insert(
        "/v1/catalog".to_string(),
        json_response(200, json!({"manifest": manifest, "etag": "test-etag"})),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    session.fetch_mobile_catalog(0, 20)
}

// ---------------------------------------------------------------- 既有 path 测试

#[test]
fn catalog_and_media_verified() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let page = session.fetch_catalog(0, 8).expect("读取目录");
    assert_eq!(page.head.seq, 1);
    assert_eq!(page.commit_sha, page.head.commit_sha);
    assert_eq!(page.tree_sha, fixture.tree_key);
    assert_eq!(page.entries_total, 5);
    assert_eq!(page.items_total, 2);
    assert_eq!(page.page_size, 8);
    assert_eq!(page.items.len(), 2);
    assert!(page.items.iter().all(|item| item.verified));
    assert!(page.items[0].title.contains("晨雾渐变"));
    assert!(page.items[1].title.contains("Morning Mist Gradient"));
    // 请求数：head + commit + tree + 2×item.json = 5，串行且无多余请求。
    assert_eq!(page.requests, 5);

    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("media");
    let media = session
        .fetch_media(
            "cap_01j9samp1e0000000000000201".to_string(),
            dest.to_string_lossy().into_owned(),
        )
        .expect("读取媒体");
    assert!(media.verified);
    assert_eq!(media.mime, "image/png");
    assert_eq!(media.sha256, sha(original_0201_png()));
    assert_eq!(media.bytes, original_0201_png().len() as u64);
    let written = fs::read(&media.path).expect("落盘文件可读");
    assert_eq!(written, original_0201_png());
    // 1 次 item.json + 1 次 blob。
    assert_eq!(media.requests, 7);
    assert!(dest
        .join("cap_01j9samp1e0000000000000201.png")
        .exists());

    let second = session
        .fetch_media(
            "cap_01j9samp1e0000000000000202".to_string(),
            dest.to_string_lossy().into_owned(),
        )
        .expect("读取第二张媒体");
    assert_eq!(second.mime, "image/jpeg");
    assert_eq!(fs::read(&second.path).expect("可读"), original_0202_jpg());
    // 复用已绑定提交，不重复拉 head/commit/tree。
    assert_eq!(second.requests, 9);
}

#[test]
fn tampered_media_is_rejected_without_file() {
    let fixture = build_fixture();
    let media_key = fixture.key(&format!("o/{}", sha(original_0201_png())));
    let mut bad = original_0201_png().to_vec();
    bad[0] ^= 0xff;
    let server = TestServer::start(
        fixture.routes.clone(),
        Duration::ZERO,
        Some((media_key, bad)),
    );
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    session.fetch_catalog(0, 8).expect("目录正常");
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("media");
    let error = session
        .fetch_media(
            "cap_01j9samp1e0000000000000201".to_string(),
            dest.to_string_lossy().into_owned(),
        )
        .expect_err("篡改对象必须拒绝");
    assert!(
        matches!(error, FfiError::Protocol { .. }),
        "实际错误：{error:?}"
    );
    assert!(!dest
        .join("cap_01j9samp1e0000000000000201.png")
        .exists());
    if dest.exists() {
        assert_eq!(
            fs::read_dir(&dest).unwrap().count(),
            0,
            "不得留下临时文件"
        );
    }
}

#[test]
fn tampered_tree_is_rejected() {
    let fixture = build_fixture();
    let tree_path = fixture.key(&format!("t/{}", fixture.tree_key));
    let bad_tree = b"{\"v\":1,\"entries\":[]}".to_vec();
    let server = TestServer::start(
        fixture.routes.clone(),
        Duration::ZERO,
        Some((tree_path, bad_tree)),
    );
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let error = session.fetch_catalog(0, 8).expect_err("篡改树必须拒绝");
    match error {
        FfiError::Protocol { detail } => assert!(detail.contains("哈希不一致"), "{detail}"),
        other => panic!("期望协议错误，实际 {other:?}"),
    }
}

#[test]
fn timeout_maps_to_timed_out() {
    let fixture = build_fixture();
    let server = TestServer::start(
        fixture.routes.clone(),
        Duration::from_millis(700),
        None,
    );
    let session = ReadSession::new(config(&server, 150)).expect("创建会话");
    let started = Instant::now();
    let error = session.fetch_catalog(0, 8).expect_err("必须超时");
    assert!(matches!(error, FfiError::TimedOut), "实际错误：{error:?}");
    assert!(
        started.elapsed() < Duration::from_millis(600),
        "超时应及时收敛"
    );
}

#[test]
fn body_read_timeout_maps_to_timed_out() {
    // 服务端只发部分响应体后停住：读体阶段超时必须映射为 TimedOut 而非 Network。
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
    let port = listener.local_addr().expect("本地地址").port();
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0u8; 512];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 4096\r\nConnection: close\r\n\r\npartial",
            );
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(700));
        }
    });
    let session = ReadSession::new(ReadConfig {
        base_url: format!("http://127.0.0.1:{port}"),
        prefix: "sync".to_string(),
        timeout_ms: 200,
        auth_token: None,
        api_style: "path".to_string(),
    })
    .expect("创建会话");
    let started = Instant::now();
    let error = session.fetch_catalog(0, 8).expect_err("读体阶段必须超时");
    assert!(matches!(error, FfiError::TimedOut), "实际错误：{error:?}");
    assert!(
        started.elapsed() < Duration::from_millis(700),
        "超时应及时收敛"
    );
    server.join().expect("服务线程");
}

#[test]
fn cancel_during_inflight_request_discards_result() {
    let fixture = build_fixture();
    let server = TestServer::start(
        fixture.routes.clone(),
        Duration::from_millis(600),
        None,
    );
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let worker = Arc::clone(&session);
    let started = Instant::now();
    let handle = thread::spawn(move || worker.fetch_catalog(0, 8));
    thread::sleep(Duration::from_millis(120));
    session.cancel();
    let error = handle.join().expect("线程不 panic").expect_err("必须取消");
    assert!(matches!(error, FfiError::Cancelled), "实际错误：{error:?}");
    assert!(
        started.elapsed() < Duration::from_millis(1200),
        "取消后不再继续后续请求"
    );
    // 取消后的会话不得再发起或提交任何读取。
    assert!(matches!(
        session.fetch_catalog(0, 8),
        Err(FfiError::Cancelled)
    ));
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("media");
    assert!(matches!(
        session.fetch_media(
            "cap_01j9samp1e0000000000000201".to_string(),
            dest.to_string_lossy().into_owned()
        ),
        Err(FfiError::Cancelled)
    ));
    assert!(!dest.exists(), "取消后不得创建或提交产物");
}

#[test]
fn page_size_is_bounded_and_paged() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let big = session.fetch_catalog(0, 100).expect("页大小应被钳制");
    assert_eq!(big.page_size, MAX_PAGE_SIZE);
    assert_eq!(big.items.len(), 2);
    let tail = session.fetch_catalog(1, 8).expect("第二页");
    assert_eq!(tail.items.len(), 1);
    assert!(tail.items[0].title.contains("Morning Mist"));
    let beyond = session.fetch_catalog(9, 8).expect("越界页为空");
    assert!(beyond.items.is_empty());
    assert!(matches!(
        session.fetch_catalog(0, 0),
        Err(FfiError::InvalidConfig { .. })
    ));
}

#[test]
fn invalid_config_is_rejected() {
    let valid = |base_url: &str, prefix: &str, timeout_ms: u32| ReadConfig {
        base_url: base_url.to_string(),
        prefix: prefix.to_string(),
        timeout_ms,
        auth_token: None,
        api_style: "path".to_string(),
    };
    assert!(matches!(
        ReadSession::new(valid("ftp://example.com", "sync", 1000)),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ReadSession::new(valid("http://127.0.0.1:1", "../etc", 1000)),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ReadSession::new(valid("http://127.0.0.1:1", "sync", 0)),
        Err(FfiError::InvalidConfig { .. })
    ));
    let session = ReadSession::new(valid("http://127.0.0.1:1/", "/sync/", 1000))
        .expect("归一化前缀");
    assert_eq!(session.config.prefix, "sync");
    assert_eq!(session.config.base_url, "http://127.0.0.1:1");
    assert!(matches!(
        session.fetch_media("../evil".to_string(), "x".to_string()),
        Err(FfiError::InvalidConfig { .. })
    ));
}

#[test]
fn missing_object_is_not_found() {
    let mut fixture = build_fixture();
    let commit_key = fixture
        .routes
        .keys()
        .find(|key| key.starts_with("sync/m/"))
        .cloned()
        .expect("commit 键");
    fixture.routes.remove(&commit_key);
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let error = session.fetch_catalog(0, 8).expect_err("缺对象必须报错");
    assert!(
        matches!(error, FfiError::NotFound { .. }),
        "实际错误：{error:?}"
    );
}

#[test]
fn path_mode_mobile_catalog_uses_tree_fallback() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let page = session.fetch_mobile_catalog(0, 8).expect("旧树路径");
    assert_eq!(page.mode, MODE_TREE_FALLBACK);
    assert_eq!(page.library_id, None);
    assert_eq!(page.items_total, 2);
    assert!(page.items.is_empty());
    let tree_page = page.tree_page.expect("旧目录页");
    assert_eq!(tree_page.items.len(), 2);
    assert_eq!(tree_page.requests, 5);
}

// ---------------------------------------------------------------- 新增配置与脱敏测试

#[test]
fn worker_config_requires_token_and_valid_style() {
    let base = |token: Option<&str>, style: &str| ReadConfig {
        base_url: "http://127.0.0.1:1".to_string(),
        prefix: String::new(),
        timeout_ms: 1000,
        auth_token: token.map(str::to_string),
        api_style: style.to_string(),
    };
    assert!(matches!(
        ReadSession::new(base(None, "worker_v1")),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ReadSession::new(base(Some(WORKER_TOKEN), "s3")),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ReadSession::new(base(Some("qm_bad token"), "worker_v1")),
        Err(FfiError::InvalidConfig { .. })
    ));
    let session =
        ReadSession::new(base(Some(WORKER_TOKEN), "worker_v1")).expect("合法 worker 配置");
    assert_eq!(session.config.api_style, "worker_v1");
    let path = ReadSession::new(base(None, "path")).expect("path 配置无需 token");
    assert_eq!(path.config.api_style, "path");
}

#[test]
fn secrets_are_redacted_from_debug() {
    let config = ReadConfig {
        base_url: "http://127.0.0.1:1".to_string(),
        prefix: String::new(),
        timeout_ms: 1000,
        auth_token: Some(WORKER_TOKEN.to_string()),
        api_style: "worker_v1".to_string(),
    };
    let rendered = format!("{config:?}");
    assert!(!rendered.contains(WORKER_TOKEN), "Debug 泄漏 token：{rendered}");
    assert!(rendered.contains("<redacted>"));
    let result = MobilePairResult {
        token: WORKER_TOKEN.to_string(),
        token_id: WORKER_TOKEN_ID.to_string(),
        scope: "read".to_string(),
        library_id: LIB_ID.to_string(),
        created_at_ms: 1,
    };
    let rendered = format!("{result:?}");
    assert!(!rendered.contains(WORKER_TOKEN), "Debug 泄漏 token：{rendered}");
}

// ---------------------------------------------------------------- pair_mobile

fn pair_success_body() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "token": WORKER_TOKEN,
        "token_id": WORKER_TOKEN_ID,
        "scope": "read",
        "library_id": LIB_ID,
        "created_at_ms": 1_700_000_000_000i64,
    }))
    .expect("JSON 序列化")
}

#[test]
fn pair_mobile_success_and_request_shape() {
    let server = MockServer::start(|req| {
        assert_eq!(req.method, "POST");
        MockResponse {
            status: 201,
            body: pair_success_body(),
        }
    });
    let result = pair_mobile(
        server.base_url(),
        PAIR_CODE.to_string(),
        Some("Alice Pixel".to_string()),
        3000,
    )
    .expect("配对成功");
    assert_eq!(result.token, WORKER_TOKEN);
    assert_eq!(result.token_id, WORKER_TOKEN_ID);
    assert_eq!(result.scope, "read");
    assert_eq!(result.library_id, LIB_ID);
    assert_eq!(result.created_at_ms, 1_700_000_000_000);

    let without_label =
        pair_mobile(server.base_url(), PAIR_CODE.to_string(), None, 3000).expect("无 label 配对");
    assert_eq!(without_label.token, WORKER_TOKEN);

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for req in &requests {
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/v1/mobile/pair");
        assert!(req.authorization.is_none(), "配对请求不得带 Bearer");
        assert!(!req.target.contains(WORKER_TOKEN), "token 不得进入 URL");
    }
    let first: Value = serde_json::from_str(&requests[0].body).expect("请求体 JSON");
    assert_eq!(first["code"], PAIR_CODE);
    assert_eq!(first["label"], "Alice Pixel");
    assert!(first.get("token").is_none());
    let second: Value = serde_json::from_str(&requests[1].body).expect("请求体 JSON");
    assert_eq!(second["code"], PAIR_CODE);
    assert!(second.get("label").is_none());
}

fn assert_pair_error_case(status: u16, code: &str, expect_variant: fn(&FfiError) -> bool, detail_part: &str) {
    let body = serde_json::to_vec(&json!({
        "error": {"code": code, "message": format!("{code} {WORKER_TOKEN}")},
        "token": WORKER_TOKEN,
        "echo": WORKER_TOKEN,
    }))
    .expect("JSON 序列化");
    let server = MockServer::start(move |_| MockResponse {
        status,
        body: body.clone(),
    });
    let error = pair_mobile(
        server.base_url(),
        PAIR_CODE.to_string(),
        None,
        3000,
    )
    .expect_err("配对必须失败");
    assert!(
        expect_variant(&error),
        "{code}/{status} 错误映射不符：{error:?}"
    );
    let rendered = format!("{error:?} {error}");
    assert!(
        !rendered.contains(WORKER_TOKEN),
        "{code} 错误泄漏 token：{rendered}"
    );
    assert!(
        error.to_string().contains(detail_part),
        "{code} 错误详情缺少 {detail_part}：{error}"
    );
}

#[test]
fn pair_mobile_error_mapping_and_no_secret_leak() {
    assert_pair_error_case(
        401,
        "pair_expired",
        |error| matches!(error, FfiError::Protocol { .. }),
        "pair_expired",
    );
    assert_pair_error_case(
        401,
        "pair_used",
        |error| matches!(error, FfiError::Protocol { .. }),
        "pair_used",
    );
    assert_pair_error_case(
        401,
        "pair_invalid",
        |error| matches!(error, FfiError::Protocol { .. }),
        "pair_invalid",
    );
    assert_pair_error_case(
        429,
        "too_many_mobile_tokens",
        |error| matches!(error, FfiError::Network { .. }),
        "too_many_mobile_tokens",
    );
    assert_pair_error_case(
        400,
        "invalid_request",
        |error| matches!(error, FfiError::InvalidConfig { .. }),
        "invalid_request",
    );
    assert_pair_error_case(
        404,
        "not_found",
        |error| matches!(error, FfiError::NotFound { .. }),
        "旧版 Worker",
    );
    assert_pair_error_case(
        405,
        "method_not_allowed",
        |error| matches!(error, FfiError::NotFound { .. }),
        "旧版 Worker",
    );
}

#[test]
fn pair_mobile_rejects_malformed_success_response() {
    let invalid_token = "qm_short";
    let body = serde_json::to_vec(&json!({
        "token": invalid_token,
        "token_id": WORKER_TOKEN_ID,
        "scope": "read",
        "library_id": LIB_ID,
        "created_at_ms": 1,
    }))
    .expect("JSON 序列化");
    let server = MockServer::start(move |_| MockResponse {
        status: 201,
        body: body.clone(),
    });
    let error = pair_mobile(server.base_url(), PAIR_CODE.to_string(), None, 3000)
        .expect_err("非法 token 必须拒绝");
    assert!(
        matches!(error, FfiError::Protocol { .. }),
        "实际错误：{error:?}"
    );
    assert!(!format!("{error:?}").contains(invalid_token));
}

// ---------------------------------------------------------------- Worker v1 catalog

#[test]
fn worker_catalog_multishard_paging_preview_and_headers() {
    let tree = build_worker_tree_routes();
    let fixture = build_catalog_fixture();
    let server = mock_from_routes(full_catalog_routes(&fixture, &tree));
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");

    let page0 = session.fetch_mobile_catalog(0, 2).expect("首屏");
    assert_eq!(page0.mode, MODE_CATALOG);
    assert_eq!(page0.library_id.as_deref(), Some(LIB_ID));
    assert_eq!(page0.items_total, 5);
    assert_eq!(page0.offset, 0);
    assert_eq!(page0.page_size, 2);
    assert_eq!(page0.items.len(), 2);
    assert!(page0.tree_page.is_none());
    let first = &page0.items[0];
    assert_eq!(first.id, "cap_0101");
    assert_eq!(first.kind, "image");
    assert_eq!(first.title, "晨雾渐变");
    assert_eq!(first.folders, vec!["f_alpha".to_string()]);
    assert_eq!(first.tags, vec!["tag1".to_string(), "tag2".to_string()]);
    assert_eq!(first.status, "filed");
    assert!(!first.deleted);
    assert_eq!(first.added_at_ms, 1_700_000_000_000);
    assert_eq!(first.updated_at_ms, 1_700_000_000_500);
    assert_eq!(first.bytes, 1234);
    assert_eq!(first.sha256.as_deref(), Some(sha(b"original-0101").as_str()));
    assert_eq!(first.content_sha256, None);
    let preview = first.preview.as_ref().expect("预览引用");
    assert_eq!(preview.sha256, fixture.preview_sha);
    assert_eq!(preview.bytes, fixture.preview_bytes.len() as i64);
    assert_eq!(preview.w, 320);
    assert_eq!(preview.h, 240);
    assert_eq!(preview.format, "webp");
    assert_eq!(page0.items[1].id, "cap_0102");
    assert!(page0.items[1].preview.is_none());
    // 请求数：/v1/library + /v1/catalog + 分片 0 = 3。
    assert_eq!(page0.requests, 3);

    let page1 = session.fetch_mobile_catalog(2, 2).expect("第二页");
    assert_eq!(page1.offset, 2);
    assert_eq!(
        page1.items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
        vec!["cap_0201", "cap_0202"]
    );
    assert_eq!(page1.items[0].kind, "image");
    let video = &page1.items[1];
    assert_eq!(video.kind, "video");
    assert_eq!(video.sha256, None);
    let content_sha = sha(b"video-0202");
    assert_eq!(video.content_sha256.as_deref(), Some(content_sha.as_str()));
    assert_eq!(page1.requests, 4, "第二页只新增分片 1");

    let page2 = session.fetch_mobile_catalog(4, 2).expect("第三页");
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].id, "cap_0301");
    assert_eq!(page2.items[0].status, "archived");
    assert!(page2.items[0].deleted);
    assert_eq!(page2.requests, 5, "新增分片 2");

    let beyond = session.fetch_mobile_catalog(99, 2).expect("越界页");
    assert!(beyond.items.is_empty());
    assert_eq!(beyond.items_total, 5);
    assert_eq!(beyond.requests, 5, "分片缓存在会话内复用");

    let clamped = session.fetch_mobile_catalog(0, 100).expect("页大小被钳制");
    assert_eq!(clamped.page_size, MAX_PAGE_SIZE);
    assert_eq!(clamped.items.len(), 5);
    assert!(matches!(
        session.fetch_mobile_catalog(0, 0),
        Err(FfiError::InvalidConfig { .. })
    ));

    let requests = server.requests();
    assert!(!requests.is_empty());
    let expected_auth = format!("Bearer {WORKER_TOKEN}");
    for req in &requests {
        assert_eq!(req.method, "GET", "不得发起写请求：{} {}", req.method, req.target);
        assert_eq!(req.authorization.as_deref(), Some(expected_auth.as_str()));
        assert!(
            !req.target.contains(WORKER_TOKEN),
            "token 不得进入 URL：{}",
            req.target
        );
    }
    assert_eq!(
        requests
            .iter()
            .filter(|req| req.target == "/v1/library")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|req| req.target == "/v1/catalog")
            .count(),
        1
    );
    let shard0_path = format!("/v1/objects/o/{}", sha(&fixture.shard_bytes[0]));
    assert_eq!(
        requests
            .iter()
            .filter(|req| req.target == shard0_path)
            .count(),
        1,
        "分片不得重复拉取"
    );
}

#[test]
fn worker_catalog_rejects_bad_shards() {
    let fixture = build_catalog_fixture();
    let base_objects = catalog_object_routes(&fixture);

    // 1) 哈希不符。
    let mut tampered = fixture.shard_bytes[0].clone();
    tampered[0] ^= 0xff;
    let mut routes = base_objects.clone();
    routes.insert(
        format!("/v1/objects/o/{}", sha(&fixture.shard_bytes[0])),
        bytes_response(200, &tampered),
    );
    let error =
        run_manifest_case(fixture.manifest.clone(), routes).expect_err("哈希不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("哈希不一致")),
        "实际错误：{error:?}"
    );

    // 2) 长度短于 manifest 声明。
    let mut manifest = fixture.manifest.clone();
    manifest.shards[0].bytes += 5;
    let error =
        run_manifest_case(manifest, base_objects.clone()).expect_err("长度不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("长度")),
        "实际错误：{error:?}"
    );

    // 3) 实际字节超过 manifest 声明。
    let mut manifest = fixture.manifest.clone();
    manifest.shards[0].bytes -= 5;
    let error =
        run_manifest_case(manifest, base_objects.clone()).expect_err("超长分片必须拒绝");
    assert!(
        matches!(error, FfiError::Protocol { .. }),
        "实际错误：{error:?}"
    );

    // 4) 分片版本 v != 1。
    let bad_version = br#"{"v":2,"library_id":"lib_alice","items":[]}"#.to_vec();
    let manifest = single_shard_manifest(&bad_version, 1);
    let mut routes = HashMap::new();
    routes.insert(
        format!("/v1/objects/o/{}", sha(&bad_version)),
        bytes_response(200, &bad_version),
    );
    let error = run_manifest_case(manifest, routes).expect_err("v!=1 必须拒绝");
    assert!(
        matches!(error, FfiError::Protocol { .. }),
        "实际错误：{error:?}"
    );

    // 5) 分片 library_id 与 manifest/连接不符。
    let bad_lib = br#"{"v":1,"library_id":"lib_bob","items":[]}"#.to_vec();
    let manifest = single_shard_manifest(&bad_lib, 1);
    let mut routes = HashMap::new();
    routes.insert(
        format!("/v1/objects/o/{}", sha(&bad_lib)),
        bytes_response(200, &bad_lib),
    );
    let error = run_manifest_case(manifest, routes).expect_err("library_id 不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("library_id")),
        "实际错误：{error:?}"
    );

    // 6) 分片内条目 id 非严格升序。
    let bad_order = CatalogShard {
        v: 1,
        library_id: LIB_ID.into(),
        items: vec![
            catalog_item("cap_0201", CatalogItemKind::Image, CatalogItemStatus::Inbox, None),
            catalog_item("cap_0101", CatalogItemKind::Image, CatalogItemStatus::Inbox, None),
        ],
    };
    let bad_order_bytes = canonical_shard_json(&bad_order).into_bytes();
    let manifest = single_shard_manifest(&bad_order_bytes, 2);
    let mut routes = HashMap::new();
    routes.insert(
        format!("/v1/objects/o/{}", sha(&bad_order_bytes)),
        bytes_response(200, &bad_order_bytes),
    );
    let error = run_manifest_case(manifest, routes).expect_err("id 乱序必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("升序")),
        "实际错误：{error:?}"
    );

    // 7) 分片条目总数与 manifest.item_count 不符。
    let mut manifest = fixture.manifest.clone();
    manifest.item_count = 6;
    let error =
        run_manifest_case(manifest, base_objects).expect_err("总数不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("item_count")),
        "实际错误：{error:?}"
    );
}

#[test]
fn worker_missing_catalog_falls_back_to_tree() {
    let tree = build_worker_tree_routes();
    let mut routes = tree.routes;
    routes.insert(
        "/v1/library".to_string(),
        json_response(200, json!({"library_id": LIB_ID})),
    );
    routes.insert(
        "/v1/catalog".to_string(),
        json_response(
            404,
            json!({"error": {"code": "no_catalog", "message": "no catalog"}}),
        ),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let page = session.fetch_mobile_catalog(0, 8).expect("降级成功");
    assert_eq!(page.mode, MODE_TREE_FALLBACK);
    assert_eq!(page.library_id.as_deref(), Some(LIB_ID));
    assert!(page.items.is_empty());
    assert_eq!(page.items_total, 2);
    let tree_page = page.tree_page.expect("旧目录页");
    assert_eq!(tree_page.head.seq, 1);
    assert_eq!(tree_page.items_total, 2);
    assert_eq!(tree_page.items.len(), 2);
    assert!(tree_page.items[0].title.contains("晨雾渐变"));
    assert!(tree_page.items[1].title.contains("Morning Mist Gradient"));

    // 降级状态被缓存：后续页复用已绑定树，不重复发现 catalog。
    let second = session.fetch_mobile_catalog(1, 1).expect("第二页");
    assert_eq!(second.mode, MODE_TREE_FALLBACK);
    assert_eq!(
        second.tree_page.expect("旧目录页").items[0].id,
        "cap_01j9samp1e0000000000000202"
    );
    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|req| req.target == "/v1/library")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|req| req.target == "/v1/catalog")
            .count(),
        1
    );
    let expected_auth = format!("Bearer {WORKER_TOKEN}");
    for req in &requests {
        assert_eq!(req.method, "GET", "不得发起写请求");
        assert_eq!(req.authorization.as_deref(), Some(expected_auth.as_str()));
        assert!(!req.target.contains(WORKER_TOKEN));
    }
}

#[test]
fn old_worker_without_library_falls_back_without_catalog_call() {
    let tree = build_worker_tree_routes();
    let mut routes = tree.routes;
    routes.insert(
        "/v1/library".to_string(),
        json_response(
            404,
            json!({"error": {"code": "not_found", "message": "not found"}}),
        ),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let page = session.fetch_mobile_catalog(0, 8).expect("旧 Worker 降级");
    assert_eq!(page.mode, MODE_TREE_FALLBACK);
    assert_eq!(page.library_id, None);
    let tree_page = page.tree_page.expect("旧目录页");
    assert_eq!(tree_page.items.len(), 2);
    let requests = server.requests();
    assert!(requests.iter().all(|req| req.target != "/v1/catalog"));
    assert!(requests.iter().any(|req| req.target == "/v1/head"));
    let expected_auth = format!("Bearer {WORKER_TOKEN}");
    for req in &requests {
        assert_eq!(req.method, "GET");
        assert_eq!(req.authorization.as_deref(), Some(expected_auth.as_str()));
        assert!(!req.target.contains(WORKER_TOKEN));
    }
}

#[test]
fn worker_invalid_manifest_falls_back_to_tree() {
    let tree = build_worker_tree_routes();
    let fixture = build_catalog_fixture();

    // manifest library_id 与 /v1/library 不符 → 视为损坏并降级。
    let mut mismatch = fixture.manifest.clone();
    mismatch.library_id = "lib_bob".into();
    // v != 1 → 未来/损坏版本明确跳过并降级。
    let mut future = fixture.manifest.clone();
    future.v = 2;
    // 未知字段/缺字段的 manifest → 降级。
    for manifest_value in [
        json!(mismatch),
        json!(future),
        json!({"v": 1, "library_id": LIB_ID, "unknown": true}),
    ] {
        let mut routes = tree.routes.clone();
        routes.insert(
            "/v1/library".to_string(),
            json_response(200, json!({"library_id": LIB_ID})),
        );
        routes.insert(
            "/v1/catalog".to_string(),
            json_response(200, json!({"manifest": manifest_value, "etag": "test-etag"})),
        );
        let server = mock_from_routes(routes);
        let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
            .expect("创建会话");
        let page = session
            .fetch_mobile_catalog(0, 8)
            .expect("损坏 manifest 应降级");
        assert_eq!(page.mode, MODE_TREE_FALLBACK, "manifest={manifest_value}");
        assert_eq!(page.library_id.as_deref(), Some(LIB_ID));
        assert_eq!(page.items_total, 2);
        let tree_page = page.tree_page.expect("旧目录页");
        assert_eq!(tree_page.items.len(), 2);
        let requests = server.requests();
        assert!(
            requests.iter().all(|req| req.method == "GET"),
            "不得发起写请求"
        );
        // 不得尝试拉取 catalog 分片。
        let shard0_path = format!("/v1/objects/o/{}", sha(&fixture.shard_bytes[0]));
        assert!(requests.iter().all(|req| req.target != shard0_path));
    }
}

// ---------------------------------------------------------------- fetch_preview

#[test]
fn fetch_preview_worker_verified_atomic_and_bearer() {
    let fixture = build_catalog_fixture();
    let routes = catalog_object_routes(&fixture);
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("previews");
    let file = session
        .fetch_preview(
            fixture.preview_sha.clone(),
            fixture.preview_bytes.len() as u64,
            dest.to_string_lossy().into_owned(),
        )
        .expect("预览落盘");
    assert!(file.verified);
    assert_eq!(file.sha256, fixture.preview_sha);
    assert_eq!(file.bytes, fixture.preview_bytes.len() as u64);
    assert_eq!(file.mime, "image/png");
    assert_eq!(file.item_id, format!("preview_{}", fixture.preview_sha));
    assert!(file
        .path
        .ends_with(&format!("preview_{}", fixture.preview_sha)));
    assert_eq!(fs::read(&file.path).expect("可读"), fixture.preview_bytes);
    assert_eq!(file.requests, 1);
    let entries: Vec<_> = fs::read_dir(&dest)
        .expect("目录可读")
        .collect::<Result<Vec<_>, _>>()
        .expect("目录项");
    assert_eq!(entries.len(), 1, "只允许落一个预览文件（无临时文件残留）");

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(
        requests[0].target,
        format!("/v1/objects/o/{}", fixture.preview_sha)
    );
    assert_eq!(
        requests[0].authorization.as_deref(),
        Some(format!("Bearer {WORKER_TOKEN}").as_str())
    );
    assert!(!requests[0].target.contains(WORKER_TOKEN));
}

#[test]
fn fetch_preview_path_mode_uses_prefix_without_auth() {
    let preview = sample_preview_bytes();
    let preview_sha = sha(preview);
    let mut routes = HashMap::new();
    routes.insert(
        format!("/sync/o/{preview_sha}"),
        bytes_response(200, preview),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(ReadConfig {
        base_url: server.base_url(),
        prefix: "sync".to_string(),
        timeout_ms: 3000,
        auth_token: None,
        api_style: "path".to_string(),
    })
    .expect("创建会话");
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("previews");
    let file = session
        .fetch_preview(
            preview_sha.clone(),
            preview.len() as u64,
            dest.to_string_lossy().into_owned(),
        )
        .expect("path 预览落盘");
    assert!(file.verified);
    assert_eq!(fs::read(&file.path).expect("可读"), preview);
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, format!("/sync/o/{preview_sha}"));
    assert!(requests[0].authorization.is_none());
}

#[test]
fn fetch_preview_rejects_tampered_malicious_oversized_and_unauthorized() {
    let fixture = build_catalog_fixture();
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("previews");

    // 哈希不符（同长度篡改）→ Protocol，且不创建产物/目录。
    let mut bad = fixture.preview_bytes.clone();
    bad[0] ^= 0xff;
    let mut routes = HashMap::new();
    routes.insert(
        format!("/v1/objects/o/{}", fixture.preview_sha),
        bytes_response(200, &bad),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_preview(
            fixture.preview_sha.clone(),
            fixture.preview_bytes.len() as u64,
            dest.to_string_lossy().into_owned(),
        )
        .expect_err("篡改预览必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("哈希不一致")),
        "实际错误：{error:?}"
    );
    assert!(!dest.exists(), "校验失败不得创建目录或产物");

    // 本地非法参数 → Protocol，且不发请求。
    let before = server.requests().len();
    let bad_shas = vec![
        "../evil".to_string(),
        String::new(),
        "z".repeat(64),
        "A".repeat(64),
    ];
    for bad_sha in bad_shas {
        let error = session
            .fetch_preview(bad_sha, 10, dest.to_string_lossy().into_owned())
            .expect_err("非法 sha 必须拒绝");
        assert!(
            matches!(error, FfiError::Protocol { .. }),
            "实际错误：{error:?}"
        );
    }
    let error = session
        .fetch_preview(
            fixture.preview_sha.clone(),
            0,
            dest.to_string_lossy().into_owned(),
        )
        .expect_err("0 字节必须拒绝");
    assert!(matches!(error, FfiError::Protocol { .. }), "{error:?}");
    let error = session
        .fetch_preview(
            fixture.preview_sha.clone(),
            MAX_PREVIEW_BYTES + 1,
            dest.to_string_lossy().into_owned(),
        )
        .expect_err("超限必须拒绝");
    assert!(matches!(error, FfiError::Protocol { .. }), "{error:?}");
    assert_eq!(server.requests().len(), before, "本地校验失败不得发请求");

    // 长度不符 → Protocol。
    let mut routes = HashMap::new();
    routes.insert(
        format!("/v1/objects/o/{}", fixture.preview_sha),
        bytes_response(200, &fixture.preview_bytes),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_preview(
            fixture.preview_sha.clone(),
            fixture.preview_bytes.len() as u64 + 1,
            dest.to_string_lossy().into_owned(),
        )
        .expect_err("长度不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("长度")),
        "实际错误：{error:?}"
    );
    assert!(!dest.exists());

    // 401 token_revoked → Network，错误不泄漏 token。
    let mut routes = HashMap::new();
    routes.insert(
        format!("/v1/objects/o/{}", fixture.preview_sha),
        json_response(
            401,
            json!({
                "error": {"code": "token_revoked", "message": format!("token revoked {WORKER_TOKEN}")},
                "token": WORKER_TOKEN,
            }),
        ),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_preview(
            fixture.preview_sha.clone(),
            fixture.preview_bytes.len() as u64,
            dest.to_string_lossy().into_owned(),
        )
        .expect_err("吊销凭据必须拒绝");
    assert!(matches!(error, FfiError::Network { .. }), "{error:?}");
    assert!(error.to_string().contains("token_revoked"));
    assert!(!format!("{error:?} {error}").contains(WORKER_TOKEN));
    assert!(!dest.exists());
}

#[test]
fn new_session_methods_respect_cancel() {
    let server = mock_from_routes(HashMap::new());
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    session.cancel();
    assert!(matches!(
        session.fetch_mobile_catalog(0, 2),
        Err(FfiError::Cancelled)
    ));
    let dir = tempfile::tempdir().expect("临时目录");
    let sha_value = "a".repeat(64);
    assert!(matches!(
        session.fetch_preview(
            sha_value,
            10,
            dir.path().to_string_lossy().into_owned()
        ),
        Err(FfiError::Cancelled)
    ));
    assert!(matches!(
        session.fetch_item_content(ARTICLE_ID.to_string()),
        Err(FfiError::Cancelled)
    ));
    assert!(matches!(
        session.fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/a.png".to_string(),
            dir.path().to_string_lossy().into_owned()
        ),
        Err(FfiError::Cancelled)
    ));
    assert!(!dir.path().join(ARTICLE_ID).exists(), "取消后不得写文件");
    assert!(server.requests().is_empty(), "取消后不得发起任何请求");
}

// ---------------------------------------------------------------- 正文 / 条目文件按需读取

const ARTICLE_ID: &str = "cap_01j9samp1e0000000000000203";
const ARTICLE_DIR: &str = "2026/2026-12/cap_01j9samp1e0000000000000203";
const ARTICLE_TITLE: &str = "正文测试文章";
const ARTICLE_MD: &str =
    "# 正文测试\n\n第一段：content fixture。\n\n![配图](files/inline/a.png)\n";

struct ContentFixture {
    inline_png: Vec<u8>,
    routes: HashMap<String, MockResponse>,
    path_routes: HashMap<String, Vec<u8>>,
}

fn article_item_json(id: &str, kind: Option<&str>) -> Vec<u8> {
    let mut value = json!({
        "schema_version": 1,
        "id": id,
        "title": ARTICLE_TITLE,
        "status": "filed",
        "source_url": "https://example.com/mock/article-content",
    });
    if let Some(kind) = kind {
        value["kind"] = json!(kind);
    }
    serde_json::to_vec(&value).expect("item.json 序列化")
}

fn content_tree_fixture(
    item_json: &[u8],
    content_md: Option<&[u8]>,
    inline_png: &[u8],
) -> ContentFixture {
    let mut worker_routes: HashMap<String, MockResponse> = HashMap::new();
    let mut path_routes: HashMap<String, Vec<u8>> = HashMap::new();
    let head_bytes = {
        let mut put = |rel: &str, bytes: &[u8]| {
            worker_routes.insert(format!("/v1/objects/{rel}"), bytes_response(200, bytes));
            path_routes.insert(format!("/sync/{rel}"), bytes.to_vec());
        };
        put(&format!("o/{}", sha(item_json)), item_json);
        put(&format!("o/{}", sha(inline_png)), inline_png);
        if let Some(md) = content_md {
            put(&format!("o/{}", sha(md)), md);
        }
        let mut entries = vec![
            TreeEntry {
                path: format!("{ARTICLE_DIR}/item.json"),
                sha: sha(item_json),
                size: item_json.len() as u64,
                chunked: false,
            },
            TreeEntry {
                path: format!("{ARTICLE_DIR}/files/inline/a.png"),
                sha: sha(inline_png),
                size: inline_png.len() as u64,
                chunked: false,
            },
        ];
        if let Some(md) = content_md {
            entries.push(TreeEntry {
                path: format!("{ARTICLE_DIR}/files/content.md"),
                sha: sha(md),
                size: md.len() as u64,
                chunked: false,
            });
        }
        let tree = Tree::new(entries).expect("合法树");
        let tree_bytes = tree.canonical_bytes();
        let tree_sha = tree.sha();
        put(&format!("t/{tree_sha}"), &tree_bytes);
        let commit = Commit::new(
            1,
            tree_sha.clone(),
            vec![],
            "alice-device",
            "Alice 的 AVD",
            1_796_000_000_000,
            "content fixture",
        );
        let commit_sha = commit.sha();
        put(&format!("m/{commit_sha}"), &commit.canonical_bytes());
        let head = Head::new(
            1,
            commit_sha,
            "01hzheadidcontent",
            1_796_000_000_500,
            "alice-device",
        );
        head.to_json_bytes()
    };
    let head_value: Value = serde_json::from_slice(&head_bytes).expect("head 转 JSON");
    worker_routes.insert(
        "/v1/head".to_string(),
        json_response(
            200,
            json!({"head": head_value, "etag": "01hzheadidcontent"}),
        ),
    );
    path_routes.insert("/sync/head.json".to_string(), head_bytes);
    ContentFixture {
        inline_png: inline_png.to_vec(),
        routes: worker_routes,
        path_routes,
    }
}

fn build_content_fixture() -> ContentFixture {
    content_tree_fixture(
        &article_item_json(ARTICLE_ID, Some("article")),
        Some(ARTICLE_MD.as_bytes()),
        sample_preview_bytes(),
    )
}

fn list_files(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn worker_item_content_and_file_verified_with_bearer() {
    let fixture = build_content_fixture();
    let server = mock_from_routes(fixture.routes.clone());
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");

    let content = session
        .fetch_item_content(ARTICLE_ID.to_string())
        .expect("读取正文");
    assert_eq!(content.item_id, ARTICLE_ID);
    assert_eq!(content.title, ARTICLE_TITLE);
    assert_eq!(content.kind, "article");
    assert_eq!(content.content_md, ARTICLE_MD);
    assert_eq!(content.content_sha256, sha(ARTICLE_MD.as_bytes()));
    assert_eq!(content.content_bytes, ARTICLE_MD.len() as u64);
    assert_eq!(content.files.len(), 2);
    assert_eq!(content.files[0].path, "files/content.md");
    assert_eq!(content.files[0].sha256, sha(ARTICLE_MD.as_bytes()));
    assert_eq!(content.files[0].bytes, ARTICLE_MD.len() as u64);
    assert_eq!(content.files[1].path, "files/inline/a.png");
    assert_eq!(content.files[1].sha256, sha(&fixture.inline_png));
    assert_eq!(content.files[1].bytes, fixture.inline_png.len() as u64);
    assert!(
        content.files.iter().all(|file| file.path != "item.json"),
        "files 不得包含 item.json"
    );

    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("item-files");
    let dest_str = dest.to_string_lossy().into_owned();
    let file = session
        .fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/a.png".to_string(),
            dest_str.clone(),
        )
        .expect("下载条目图片");
    assert!(file.verified);
    assert_eq!(file.item_id, ARTICLE_ID);
    assert_eq!(file.sha256, sha(&fixture.inline_png));
    assert_eq!(file.bytes, fixture.inline_png.len() as u64);
    assert_eq!(file.mime, "image/png");
    assert_eq!(
        std::path::Path::new(&file.path),
        dest.join(ARTICLE_ID).join("files/inline/a.png")
    );
    assert_eq!(fs::read(&file.path).expect("可读"), fixture.inline_png);

    let md_file = session
        .fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/content.md".to_string(),
            dest_str,
        )
        .expect("下载正文文件");
    assert_eq!(md_file.mime, "text/markdown");
    assert_eq!(md_file.bytes, ARTICLE_MD.len() as u64);
    assert_eq!(fs::read(&md_file.path).expect("可读"), ARTICLE_MD.as_bytes());

    let written = list_files(&dest);
    assert_eq!(written.len(), 2, "只落目标文件，无临时文件残留：{written:?}");
    assert!(
        written
            .iter()
            .all(|path| !path.to_string_lossy().ends_with(".part")),
        "不得残留 .part：{written:?}"
    );

    let requests = server.requests();
    assert_eq!(requests.len(), 7, "head+commit+tree+item+md + png + md");
    assert!(requests.iter().any(|req| req.target == "/v1/head"));
    assert!(requests
        .iter()
        .any(|req| req.target.starts_with("/v1/objects/t/")));
    assert!(requests
        .iter()
        .any(|req| req.target.starts_with("/v1/objects/m/")));
    assert!(requests.iter().all(|req| req.target != "/v1/library"));
    assert!(requests.iter().all(|req| req.target != "/v1/catalog"));
    let expected_auth = format!("Bearer {WORKER_TOKEN}");
    for req in &requests {
        assert_eq!(req.method, "GET", "不得发起写请求：{} {}", req.method, req.target);
        assert_eq!(req.authorization.as_deref(), Some(expected_auth.as_str()));
        assert!(
            !req.target.contains(WORKER_TOKEN),
            "token 不得进入 URL：{}",
            req.target
        );
    }
}

#[test]
fn item_content_rejects_tampered_and_malformed_objects() {
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("item-files");
    let dest_str = dest.to_string_lossy().into_owned();

    // 1) content.md 同长度篡改 → 哈希不一致 → Protocol。
    let fixture = build_content_fixture();
    let mut bad_md = ARTICLE_MD.as_bytes().to_vec();
    bad_md[0] ^= 0xff;
    let mut routes = fixture.routes.clone();
    routes.insert(
        format!("/v1/objects/o/{}", sha(ARTICLE_MD.as_bytes())),
        bytes_response(200, &bad_md),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_item_content(ARTICLE_ID.to_string())
        .expect_err("篡改正文必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("哈希不一致")),
        "实际错误：{error:?}"
    );

    // 2) content.md 长度改变 → Protocol。
    let mut routes = fixture.routes.clone();
    routes.insert(
        format!("/v1/objects/o/{}", sha(ARTICLE_MD.as_bytes())),
        bytes_response(200, &ARTICLE_MD.as_bytes()[..ARTICLE_MD.len() - 1]),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_item_content(ARTICLE_ID.to_string())
        .expect_err("正文长度不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("不一致")),
        "实际错误：{error:?}"
    );

    // 3) png 同长度篡改 → fetch_item_file 报 Protocol 且不创建目录/文件。
    let mut bad_png = fixture.inline_png.clone();
    bad_png[0] ^= 0xff;
    let mut routes = fixture.routes.clone();
    routes.insert(
        format!("/v1/objects/o/{}", sha(&fixture.inline_png)),
        bytes_response(200, &bad_png),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/a.png".to_string(),
            dest_str.clone(),
        )
        .expect_err("篡改条目文件必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("哈希不一致")),
        "实际错误：{error:?}"
    );
    assert!(!dest.exists(), "校验失败不得创建目录或产物");

    // 4) png 长度不符 → Protocol 且不落盘。
    let mut routes = fixture.routes.clone();
    routes.insert(
        format!("/v1/objects/o/{}", sha(&fixture.inline_png)),
        bytes_response(200, &fixture.inline_png[..fixture.inline_png.len() - 1]),
    );
    let server = mock_from_routes(routes);
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/a.png".to_string(),
            dest_str.clone(),
        )
        .expect_err("长度不符必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("大小")),
        "实际错误：{error:?}"
    );
    assert!(!dest.exists());

    // 5) 非法 UTF-8 正文 → Protocol。
    let bad_utf8 = [0xff_u8, 0xfe, 0x80, 0x00];
    let fixture = content_tree_fixture(
        &article_item_json(ARTICLE_ID, Some("article")),
        Some(&bad_utf8),
        sample_preview_bytes(),
    );
    let server = mock_from_routes(fixture.routes.clone());
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_item_content(ARTICLE_ID.to_string())
        .expect_err("非法 UTF-8 必须拒绝");
    assert!(
        matches!(&error, FfiError::Protocol { detail } if detail.contains("UTF-8")),
        "实际错误：{error:?}"
    );

    // 6) 缺 kind / 缺 title / id 不符 → Protocol。
    let no_kind = article_item_json(ARTICLE_ID, None);
    let no_title = serde_json::to_vec(&json!({"id": ARTICLE_ID, "kind": "article"}))
        .expect("JSON 序列化");
    let wrong_id = article_item_json("cap_01j9samp1e0000000000000999", Some("article"));
    for bad_item in [no_kind, no_title, wrong_id] {
        let fixture = content_tree_fixture(
            &bad_item,
            Some(ARTICLE_MD.as_bytes()),
            sample_preview_bytes(),
        );
        let server = mock_from_routes(fixture.routes.clone());
        let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
            .expect("创建会话");
        let error = session
            .fetch_item_content(ARTICLE_ID.to_string())
            .expect_err("非法 item.json 必须拒绝");
        assert!(
            matches!(error, FfiError::Protocol { .. }),
            "实际错误：{error:?}"
        );
    }

    // 7) 缺 content.md → NotFound。
    let fixture = content_tree_fixture(
        &article_item_json(ARTICLE_ID, Some("article")),
        None,
        sample_preview_bytes(),
    );
    let server = mock_from_routes(fixture.routes.clone());
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let error = session
        .fetch_item_content(ARTICLE_ID.to_string())
        .expect_err("缺正文必须 NotFound");
    assert!(
        matches!(error, FfiError::NotFound { .. }),
        "实际错误：{error:?}"
    );
}

#[test]
fn item_content_and_file_not_found_and_invalid_paths() {
    let fixture = build_content_fixture();
    let server = mock_from_routes(fixture.routes.clone());
    let session = ReadSession::new(worker_config(&server, Some(WORKER_TOKEN)))
        .expect("创建会话");
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("item-files");
    let dest_str = dest.to_string_lossy().into_owned();
    let missing_id = "cap_01j9samp1e0000000000000999";

    let error = session
        .fetch_item_content(missing_id.to_string())
        .expect_err("条目不存在必须 NotFound");
    assert!(
        matches!(error, FfiError::NotFound { .. }),
        "实际错误：{error:?}"
    );
    let error = session
        .fetch_item_file(
            missing_id.to_string(),
            "files/inline/a.png".to_string(),
            dest_str.clone(),
        )
        .expect_err("条目不存在必须 NotFound");
    assert!(
        matches!(error, FfiError::NotFound { .. }),
        "实际错误：{error:?}"
    );

    let error = session
        .fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/missing.png".to_string(),
            dest_str.clone(),
        )
        .expect_err("文件不存在必须 NotFound");
    assert!(
        matches!(error, FfiError::NotFound { .. }),
        "实际错误：{error:?}"
    );
    assert!(!dest.exists(), "NotFound 不得写文件");

    // 非法 relative_path：不得发请求、不得写文件。
    let before = server.requests().len();
    let bad_paths = [
        "../x",
        "files/../x",
        "/etc/passwd",
        "files\\inline\\a.png",
        "files/inline\\a.png",
        "files//a.png",
        "files/./a.png",
        "files/",
        "",
        "C:/x",
        "files/C:/x",
        "item.json",
        "files/../item.json",
    ];
    for bad_path in bad_paths {
        let error = session
            .fetch_item_file(
                ARTICLE_ID.to_string(),
                bad_path.to_string(),
                dest_str.clone(),
            )
            .expect_err("非法相对路径必须拒绝");
        assert!(
            matches!(
                error,
                FfiError::InvalidConfig { .. } | FfiError::Protocol { .. }
            ),
            "路径 {bad_path:?} 实际错误：{error:?}"
        );
    }
    assert_eq!(
        server.requests().len(),
        before,
        "非法路径不得发起任何请求"
    );
    assert!(!dest.exists(), "非法路径不得写文件");

    // 非法 item_id / 空 dest_dir 同样在请求前拒绝。
    assert!(matches!(
        session.fetch_item_content("../x".to_string()),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        session.fetch_item_file(
            "../x".to_string(),
            "files/inline/a.png".to_string(),
            dest_str.clone()
        ),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        session.fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/a.png".to_string(),
            "  ".to_string()
        ),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert_eq!(server.requests().len(), before, "参数非法不得发请求");
}

#[test]
fn path_mode_item_content_and_file_compat() {
    let fixture = build_content_fixture();
    let routes: HashMap<String, MockResponse> = fixture
        .path_routes
        .iter()
        .map(|(path, bytes)| (path.clone(), bytes_response(200, bytes)))
        .collect();
    let server = mock_from_routes(routes);
    let session = ReadSession::new(ReadConfig {
        base_url: server.base_url(),
        prefix: "sync".to_string(),
        timeout_ms: 3000,
        auth_token: None,
        api_style: "path".to_string(),
    })
    .expect("创建会话");

    let content = session
        .fetch_item_content(ARTICLE_ID.to_string())
        .expect("path 正文");
    assert_eq!(content.title, ARTICLE_TITLE);
    assert_eq!(content.kind, "article");
    assert_eq!(content.content_md, ARTICLE_MD);
    assert_eq!(content.files.len(), 2);

    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("item-files");
    let file = session
        .fetch_item_file(
            ARTICLE_ID.to_string(),
            "files/inline/a.png".to_string(),
            dest.to_string_lossy().into_owned(),
        )
        .expect("path 条目文件");
    assert!(file.verified);
    assert_eq!(file.mime, "image/png");
    assert_eq!(fs::read(&file.path).expect("可读"), fixture.inline_png);

    let requests = server.requests();
    assert_eq!(requests.len(), 6);
    for req in &requests {
        assert_eq!(req.method, "GET");
        assert!(req.authorization.is_none(), "path 模式不得带认证头");
        assert!(req.target.starts_with("/sync/"), "{}", req.target);
    }
}
