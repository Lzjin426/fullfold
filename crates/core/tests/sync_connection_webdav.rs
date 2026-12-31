//! WebDAV 目录校验、远端目标只读检查、创建前确认（MKCOL 语义）与 Join 只读回归。

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use std::path::PathBuf;

use fullfold_core::sync::webdav::{
    WebDavStorage, validate_webdav_directory, webdav_directory_endpoint,
};
use fullfold_core::sync::{LocalDirStorage, SyncStorage};
use fullfold_core::{
    classify_cloud_sync_error, Backend, CaptureArticle, CaptureKind, CapturePayload,
    CaptureSource, CloudSyncAction, CloudSyncDirectoryState, CloudSyncErrorKind,
    CloudSyncProvider, CloudSyncTarget, CoreError, Fullfold,
};

#[derive(Debug, Clone)]
struct MockRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

#[derive(Debug, Clone)]
struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl MockResponse {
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

struct MockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<MockRequest>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&MockRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop_thread = stop.clone();
        let requests_thread = requests.clone();
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        if let Some(request) = read_mock_request(&mut stream) {
                            requests_thread.lock().unwrap().push(request.clone());
                            let response = handler(&request);
                            let _ = write_mock_response(&mut stream, &response);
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
            requests,
            handle: Some(handle),
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn requests(&self) -> Vec<MockRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_mock_request(stream: &mut TcpStream) -> Option<MockRequest> {
    let mut buffer = Vec::new();
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position;
        }
        let read = stream.read(&mut temp).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&temp[..read]);
        if buffer.len() > 1024 * 1024 {
            return None;
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut temp).ok()?;
        if read == 0 {
            return None;
        }
        body.extend_from_slice(&temp[..read]);
    }
    body.truncate(content_length);
    Some(MockRequest {
        method,
        path,
        headers,
        body,
    })
}

fn write_mock_response(stream: &mut TcpStream, response: &MockResponse) -> std::io::Result<()> {
    let mut out = format!("HTTP/1.1 {} Mock\r\nConnection: close\r\n", response.status);
    out.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    for (name, value) in &response.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn propfind_collection(hrefs: &[(&str, bool)]) -> String {
    let mut body = String::from(r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#);
    for (href, collection) in hrefs {
        body.push_str("<D:response><D:href>");
        body.push_str(href);
        body.push_str("</D:href><D:propstat><D:prop><D:resourcetype>");
        if *collection {
            body.push_str("<D:collection/>");
        }
        body.push_str("</D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
    }
    body.push_str("</D:multistatus>");
    body
}

fn webdav_target(server: &MockServer, prefix: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: server.endpoint("/dav"),
        bucket: String::new(),
        region: "auto".to_string(),
        prefix: prefix.to_string(),
        path_style: None,
        username: "alice".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    }
}

#[test]
fn webdav_directory_name_and_endpoint_boundaries() {
    for bad in [
        "",
        "   ",
        "\t\n",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a?b",
        "a#b",
        "a%b",
        "a\nb",
        "a\u{7f}b",
        "name.",
        "name. ",
        &"a".repeat(129),
    ] {
        assert!(validate_webdav_directory(bad).is_err(), "应拒绝 {bad:?}");
    }
    assert_eq!(validate_webdav_directory(" sync ").unwrap(), "sync");
    assert_eq!(validate_webdav_directory(".hidden").unwrap(), ".hidden");
    assert_eq!(validate_webdav_directory(&"a".repeat(128)).unwrap(), "a".repeat(128));
    let chinese_42 = "中".repeat(42); // 126 字节
    assert_eq!(validate_webdav_directory(&chinese_42).unwrap(), chinese_42);
    assert!(validate_webdav_directory(&"中".repeat(43)).is_err());

    assert_eq!(
        webdav_directory_endpoint("https://example.test/dav/", "sync").unwrap(),
        "https://example.test/dav/sync/"
    );
    assert_eq!(
        webdav_directory_endpoint("https://example.test/dav", "sync").unwrap(),
        "https://example.test/dav/sync/"
    );
    assert_eq!(
        webdav_directory_endpoint("https://example.test/dav///", "sync").unwrap(),
        "https://example.test/dav/sync/"
    );
    assert_eq!(
        webdav_directory_endpoint("https://example.test", "sync").unwrap(),
        "https://example.test/sync/"
    );
    assert_eq!(
        webdav_directory_endpoint("http://127.0.0.1:8080/dav/", " sync ").unwrap(),
        "http://127.0.0.1:8080/dav/sync/"
    );
    assert_eq!(
        webdav_directory_endpoint("https://example.test/dav/", "my dir").unwrap(),
        "https://example.test/dav/my%20dir/"
    );
    let encoded = webdav_directory_endpoint("https://example.test/dav/", "中文目录").unwrap();
    assert!(encoded.starts_with("https://example.test/dav/"));
    assert!(encoded.ends_with('/'));
    assert!(encoded.contains('%'));
    for bad_base in [
        "http://example.test/dav/",
        "https://alice:secret@example.test/dav/",
        "https://example.test/dav/?x=1",
        "https://example.test/dav/#frag",
        "ftp://example.test/dav/",
    ] {
        assert!(webdav_directory_endpoint(bad_base, "sync").is_err(), "{bad_base}");
    }
    assert!(webdav_directory_endpoint("http://localhost:9/dav", "sync").is_ok());
    assert!(webdav_directory_endpoint("http://[::1]:9/dav", "sync").is_ok());
}

#[test]
fn webdav_inspect_reports_states_and_errors_without_writing() {
    let server = MockServer::start(|request| match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/dav/missing/library.json")
        | ("GET", "/dav/empty/library.json")
        | ("GET", "/dav/nonempty/library.json")
        | ("GET", "/dav/file/library.json")
        | ("GET", "/dav/auth/library.json")
        | ("GET", "/dav/forbidden/library.json")
        | ("GET", "/dav/broken/library.json")
        | ("GET", "/library.json") => MockResponse::new(404),
        ("GET", "/dav/rate/library.json") => MockResponse::new(429),
        ("GET", "/dav/rate2/library.json") => {
            MockResponse::new(429).header("Retry-After", "120")
        }
        ("GET", "/dav/full/library.json") => MockResponse::new(507),
        ("PROPFIND", "/dav/missing/") => MockResponse::new(404),
        ("PROPFIND", "/dav/empty/") => MockResponse::new(207)
            .body(propfind_collection(&[("/dav/empty/", true)])),
        ("PROPFIND", "/dav/nonempty/") => MockResponse::new(207).body(propfind_collection(&[
            ("/dav/nonempty/", true),
            ("/dav/nonempty/%E7%BB%84%201.json", false),
        ])),
        ("PROPFIND", "/dav/file/") => MockResponse::new(207).body(
            r#"<D:multistatus xmlns:D="DAV:" xmlns:X="urn:test"><D:response><D:href>/dav/file/</D:href><D:propstat><D:prop><D:resourcetype><X:collection/></D:resourcetype><X:other><D:collection/></X:other></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#,
        ),
        ("PROPFIND", "/dav/auth/") => MockResponse::new(401),
        ("PROPFIND", "/dav/forbidden/") => MockResponse::new(403),
        ("PROPFIND", "/dav/broken/") => {
            MockResponse::new(207).body("<D:multistatus><D:response>")
        }
        ("PROPFIND", "/") => MockResponse::new(207).body(propfind_collection(&[
            ("/", true),
            ("/item", false),
        ])),
        ("GET", "/dav/haslib/library.json") => MockResponse::new(200)
            .body(br#"{"protocol":2,"library_id":"lib_abc123"}"#.to_vec()),
        ("GET", "/dav/haslib/catalog/manifest.json") => MockResponse::new(200).body(
            br#"{"library_id":"lib_abc123","pages":[{"count":4,"live_count":3}]}"#.to_vec(),
        ),
        ("GET", "/dav/high/library.json") => MockResponse::new(200)
            .body(br#"{"protocol":3,"library_id":"lib_abc123"}"#.to_vec()),
        ("GET", "/dav/v1/library.json") => MockResponse::new(200)
            .body(br#"{"protocol":1,"library_id":"lib_old_v1"}"#.to_vec()),
        ("GET", "/dav/corrupt/library.json") => MockResponse::new(200).body(b"{not-json".to_vec()),
        ("GET", "/dav/badid/library.json") => MockResponse::new(200)
            .body(br#"{"protocol":2,"library_id":"bad/id"}"#.to_vec()),
        _ => MockResponse::new(404),
    });
    let lib = Fullfold::open(tempfile::tempdir().unwrap().path().join("lib")).unwrap();

    let missing = lib.cloud_sync_inspect(&webdav_target(&server, "missing")).unwrap();
    assert_eq!(missing.directory, CloudSyncDirectoryState::Missing);
    let empty = lib.cloud_sync_inspect(&webdav_target(&server, "empty")).unwrap();
    assert_eq!(empty.directory, CloudSyncDirectoryState::Empty);
    let nonempty = lib.cloud_sync_inspect(&webdav_target(&server, "nonempty")).unwrap();
    assert_eq!(nonempty.directory, CloudSyncDirectoryState::Occupied);
    let file = lib.cloud_sync_inspect(&webdav_target(&server, "file")).unwrap();
    assert_eq!(file.directory, CloudSyncDirectoryState::Occupied);
    let storage = WebDavStorage::new(&server.endpoint("/dav/file/"), "", "").unwrap();
    for result in [storage.test_connection(), storage.list("").map(|_| ())] {
        assert!(matches!(
            result, Err(CoreError::Corrupt(message)) if message.contains("不是集合")
        ));
    }

    let auth = lib
        .cloud_sync_inspect(&webdav_target(&server, "auth"))
        .unwrap_err();
    assert!(auth.to_string().contains("认证失败"), "{auth}");
    assert_eq!(classify_cloud_sync_error(&auth), CloudSyncErrorKind::NeedsAuth);
    let forbidden = lib
        .cloud_sync_inspect(&webdav_target(&server, "forbidden"))
        .unwrap_err();
    assert!(forbidden.to_string().contains("权限不足"), "{forbidden}");
    assert_eq!(
        classify_cloud_sync_error(&forbidden),
        CloudSyncErrorKind::PermissionDenied
    );
    let rate = lib
        .cloud_sync_inspect(&webdav_target(&server, "rate"))
        .unwrap_err();
    assert_eq!(classify_cloud_sync_error(&rate), CloudSyncErrorKind::RateLimited);
    assert!(rate.cloud_sync_retry_after().is_none(), "{rate}");
    let rate2 = lib
        .cloud_sync_inspect(&webdav_target(&server, "rate2"))
        .unwrap_err();
    assert_eq!(classify_cloud_sync_error(&rate2), CloudSyncErrorKind::RateLimited);
    assert_eq!(
        rate2.cloud_sync_retry_after().map(|duration| duration.as_secs()),
        Some(120)
    );
    let full = lib
        .cloud_sync_inspect(&webdav_target(&server, "full"))
        .unwrap_err();
    assert_eq!(classify_cloud_sync_error(&full), CloudSyncErrorKind::SpaceFull);
    let broken = lib
        .cloud_sync_inspect(&webdav_target(&server, "broken"))
        .unwrap_err();
    assert!(broken.to_string().contains("多状态") || broken.to_string().contains("数据损坏"), "{broken}");

    // 根路径 PROPFIND 的普通子项也必须识别为占用。
    let root_target = CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: server.endpoint("/"),
        bucket: String::new(),
        region: "auto".to_string(),
        prefix: String::new(),
        path_style: None,
        username: "alice".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    };
    let root = lib.cloud_sync_inspect(&root_target).unwrap();
    assert_eq!(root.directory, CloudSyncDirectoryState::Occupied);

    let exists = lib.cloud_sync_inspect(&webdav_target(&server, "haslib")).unwrap();
    assert_eq!(exists.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(exists.library_id.as_deref(), Some("lib_abc123"));
    assert_eq!(exists.active_items, Some(3));
    assert_eq!(exists.trashed_items, Some(1));

    for (prefix, needle) in [
        ("high", "版本过高"),
        ("v1", "协议"),
        ("corrupt", "损坏"),
        ("badid", "图库 ID"),
    ] {
        let err = lib
            .cloud_sync_inspect(&webdav_target(&server, prefix))
            .unwrap_err();
        assert!(err.to_string().contains(needle), "{prefix}: {err}");
    }

    let requests = server.requests();
    assert!(requests.iter().all(|r| r.method == "GET" || r.method == "PROPFIND"));
    // 前缀 URL 必须正确拼接到目标目录。
    assert!(requests
        .iter()
        .any(|r| r.path == "/dav/nonempty/library.json"));
    assert!(requests
        .iter()
        .any(|r| r.path == "/dav/nonempty/"));
}

#[test]
fn webdav_create_confirm_mkcol_semantics_and_join_never_mkcol() {
    let created = Arc::new(Mutex::new((false, None::<Vec<u8>>)));
    let created_handler = created.clone();
    let server = MockServer::start(move |request| {
        let (dir_created, library_body) = created_handler.lock().unwrap().clone();
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/dav/createok/library.json") => {
                if let Some(body) = library_body {
                    MockResponse::new(200).body(body)
                } else {
                    MockResponse::new(404)
                }
            }
            ("PROPFIND", "/dav/createok/") => {
                if dir_created {
                    MockResponse::new(207)
                        .body(propfind_collection(&[("/dav/createok", true)]))
                } else {
                    MockResponse::new(404)
                }
            }
            ("PROPFIND", "/dav/createok/devices/") => {
                if dir_created {
                    MockResponse::new(207)
                        .body(propfind_collection(&[("/dav/createok/devices/", true)]))
                } else {
                    MockResponse::new(404)
                }
            }
            ("MKCOL", "/dav/createok/") => {
                created_handler.lock().unwrap().0 = true;
                MockResponse::new(201)
            }
            ("PUT", "/dav/createok/library.json") => {
                let mut state = created_handler.lock().unwrap();
                state.0 = true;
                state.1 = Some(request.body.clone());
                drop(state);
                MockResponse::new(201).header("ETag", "\"lib-v1\"")
            }
            // Occupied / library exists / existing MKCOL branches.
            ("GET", "/dav/haslib/library.json") => MockResponse::new(200)
                .body(br#"{"protocol":2,"library_id":"lib_abc123"}"#.to_vec()),
            ("GET", "/dav/nonempty/library.json")
            | ("GET", "/dav/blocked405/library.json")
            | ("GET", "/dav/parent409/library.json") => MockResponse::new(404),
            ("PROPFIND", "/dav/nonempty/") => MockResponse::new(207).body(
                propfind_collection(&[("/dav/nonempty/", true), ("/dav/nonempty/a", false)]),
            ),
            ("PROPFIND", "/dav/blocked405/")
            | ("PROPFIND", "/dav/parent409/") => MockResponse::new(404),
            ("MKCOL", "/dav/blocked405/") => MockResponse::new(405),
            ("MKCOL", "/dav/parent409/") => MockResponse::new(409),
            // Join target.
            ("GET", "/dav/joinok/library.json") => MockResponse::new(200)
                .body(br#"{"protocol":2,"library_id":"lib_join_ok"}"#.to_vec()),
            ("PROPFIND", "/dav/joinok/devices/") => MockResponse::new(207)
                .body(propfind_collection(&[("/dav/joinok/devices/", true)])),
            _ => MockResponse::new(404),
        }
    });
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(root.path().join("lib")).unwrap();
    let cancel = AtomicBool::new(false);

    for (prefix, needle) in [
        ("haslib", "已有云端图库"),
        ("nonempty", "占用"),
        ("blocked405", "已存在"),
        ("parent409", "父目录"),
    ] {
        let err = lib
            .cloud_sync_run(
                &webdav_target(&server, prefix),
                CloudSyncAction::Create,
                &cancel,
                &mut |_| {},
            )
            .unwrap_err();
        assert!(err.to_string().contains(needle), "{prefix}: {err}");
    }
    let requests = server.requests();
    assert!(requests.iter().all(|r| r.method != "PUT"), "失败流程不得写对象");
    assert!(!requests.iter().any(|r| r.method == "MKCOL" && r.path.contains("haslib")));
    assert!(!requests.iter().any(|r| r.method == "MKCOL" && r.path.contains("nonempty")));
    assert!(requests
        .iter()
        .any(|r| r.method == "MKCOL" && r.path == "/dav/blocked405/"));
    assert!(requests
        .iter()
        .any(|r| r.method == "MKCOL" && r.path == "/dav/parent409/"));

    // Missing -> MKCOL 201 -> 再校验 Empty -> 条件写库头成功。
    let before = server.requests().len();
    let summary = lib
        .cloud_sync_run(
            &webdav_target(&server, "createok"),
            CloudSyncAction::Create,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(summary.status.enabled);
    let created_requests = &server.requests()[before..];
    let mkcol = created_requests
        .iter()
        .position(|r| r.method == "MKCOL")
        .expect("应先 MKCOL");
    let put = created_requests
        .iter()
        .position(|r| r.method == "PUT" && r.path == "/dav/createok/library.json")
        .expect("应条件写 library.json");
    assert!(mkcol < put, "确认后才能创建目录并写库头");
    assert!(created_requests[mkcol + 1..put].iter().any(|request| {
        request.method == "PROPFIND"
            && request.path == "/dav/createok/"
            && request.headers.get("depth").is_some_and(|depth| depth == "1")
    }));
    let put_request = &created_requests[put];
    assert_eq!(
        put_request.headers.get("if-none-match").map(String::as_str),
        Some("*")
    );
    let header: serde_json::Value = serde_json::from_slice(&put_request.body).unwrap();
    assert_eq!(header["protocol"], 2);
    assert_eq!(server.requests()[before..].iter().filter(|r| r.method == "MKCOL").count(), 1);

    // Join：只读，绝不发 MKCOL/PUT。
    let join_root = root.path().join("join");
    let joiner = Fullfold::open(&join_root).unwrap();
    let before_join = server.requests().len();
    joiner
        .cloud_sync_run(
            &webdav_target(&server, "joinok"),
            CloudSyncAction::Join,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(joiner.info().id, "lib_join_ok");
    let join_requests = &server.requests()[before_join..];
    assert!(join_requests
        .iter()
        .all(|r| r.method == "GET" || r.method == "PROPFIND"));
    assert!(join_requests
        .iter()
        .all(|r| r.path.starts_with("/dav/joinok/")));
}

#[test]
fn webdav_propfind_accepts_collection_without_trailing_slash_at_both_depths() {
    let server = MockServer::start(|request| {
        let depth = request.headers.get("depth").map(String::as_str);
        match (request.method.as_str(), request.path.as_str(), depth) {
            ("PROPFIND", "/dav/test/", Some("0")) => {
                MockResponse::new(207).body(propfind_collection(&[("/dav/test", true)]))
            }
            ("PROPFIND", "/dav/test/", Some("1")) => MockResponse::new(207)
                .body(propfind_collection(&[("/dav/test", true), ("/dav/test/nested", true)])),
            ("PROPFIND", "/dav/test/nested/", Some("1")) => MockResponse::new(207).body(
                propfind_collection(&[("/dav/test/nested/", true), ("item%5F1.json", false)]),
            ),
            ("PROPFIND", "/dav/test/foreign/", Some("1")) => {
                MockResponse::new(207).body(propfind_collection(&[
                    ("/dav/test/foreign/", true),
                    ("item%201.json", false),
                ]))
            }
            ("GET", "/dav/test/nested/item_1.json", None) => MockResponse::new(200).body(b"{}"),
            _ => MockResponse::new(404),
        }
    });
    let storage = WebDavStorage::new(&server.endpoint("/dav/test/"), "", "").unwrap();
    storage.test_connection().unwrap();
    assert_eq!(storage.list("").unwrap(), ["nested/item_1.json"]);
    assert_eq!(
        storage.get("nested/item_1.json").unwrap().as_deref(),
        Some(&b"{}"[..])
    );
    let error = storage.list("foreign/").unwrap_err();
    assert!(error.to_string().contains("远端对象键"), "{error}");
    assert!(server.requests().iter().all(|request| {
        matches!(request.method.as_str(), "GET" | "PROPFIND")
    }));
}

#[test]
fn webdav_propfind_rejects_out_of_scope_or_unconfirmed_entries_for_every_reader() {
    let denied = r#"<multistatus xmlns="DAV:"><response><href>/dav/test</href><propstat><prop><resourcetype><collection/></resourcetype></prop><status>HTTP/1.1 403 Forbidden</status></propstat><propstat><prop><displayname>Test</displayname></prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"#;
    let outside = propfind_collection(&[("/dav/test-evil", true)]);
    for (body, reason) in [(outside, "越界"), (denied.to_string(), "资源类型未确认")] {
        let server = MockServer::start(move |request| match request.method.as_str() {
            "PROPFIND" => MockResponse::new(207).body(body.clone()),
            _ => MockResponse::new(404),
        });
        assert_propfind_rejected_by_all_readers(&server, reason);
    }
}

#[test]
fn webdav_propfind_rejects_empty_or_missing_hrefs_for_every_reader() {
    for response in [
        "<response><href/></response>",
        "<response><href></href></response>",
        "<response><href> </href></response>",
        "<response></response>",
        "<response/>",
        "<response><location><href>/dav/test/</href></location></response>",
    ] {
        let body = format!(
            r#"<multistatus xmlns="DAV:"><response><href>/dav/test</href><propstat><prop><resourcetype><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>{response}</multistatus>"#
        );
        let server = MockServer::start(move |request| match request.method.as_str() {
            "PROPFIND" => MockResponse::new(207).body(body.clone()),
            _ => MockResponse::new(404),
        });
        assert_propfind_rejected_by_all_readers(&server, "href 缺失或为空");
    }
}

#[test]
fn webdav_propfind_requires_the_requested_resource_at_both_depths() {
    let server = MockServer::start(|request| match (request.method.as_str(), request.path.as_str()) {
        ("PROPFIND", "/dav/test/") => MockResponse::new(207)
            .body(propfind_collection(&[("/dav/test/nested/", true)])),
        ("PROPFIND", "/dav/test/nested/") => MockResponse::new(207)
            .body(propfind_collection(&[("/dav/test/", true), ("item.json", false)])),
        ("PROPFIND", "/dav/test/file/") => {
            MockResponse::new(207).body(propfind_collection(&[("/dav/test/file", false)]))
        }
        _ => MockResponse::new(404),
    });
    assert_propfind_rejected_by_all_readers(&server, "缺少目标资源");
    let storage = WebDavStorage::new(&server.endpoint("/dav/test/"), "", "").unwrap();
    assert!(matches!(
        storage.list("nested/"), Err(CoreError::Corrupt(message)) if message.contains("缺少目标资源")
    ));
    assert!(matches!(
        storage.list("file/"), Err(CoreError::Corrupt(message)) if message.contains("不是集合")
    ));
    let file = WebDavStorage::new(&server.endpoint("/dav/test/file/"), "", "").unwrap();
    assert!(matches!(
        file.test_connection(), Err(CoreError::Corrupt(message)) if message.contains("不是集合")
    ));
}

fn assert_propfind_rejected_by_all_readers(server: &MockServer, reason: &str) {
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(root.path().join("lib")).unwrap();
    let storage = WebDavStorage::new(&server.endpoint("/dav/test/"), "", "").unwrap();
    let errors = [
        storage.test_connection().unwrap_err(),
        lib.cloud_sync_inspect(&webdav_target(server, "test"))
            .unwrap_err(),
        storage.list("").unwrap_err(),
    ];
    assert!(
        errors.iter().all(|error| {
            matches!(error, CoreError::Corrupt(message) if message.contains(reason))
        }),
        "{errors:?}"
    );
}

fn simple_article_payload(title: &str, url: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 正文\n\n内容".to_string(),
            html: "<!doctype html><html><body><p>内容</p></body></html>".to_string(),
            text: "内容".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        ..Default::default()
    }
}

#[test]
fn cloud_sync_probe_prefers_local_pending_and_does_not_report_blocked_only_as_pending() {
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(root.path().join("lib")).unwrap();
    let id = lib
        .save_capture(
            &simple_article_payload("待上传条目", "https://example.test/probe"),
            &mut |_| {},
        )
        .unwrap()
        .items[0]
        .clone();
    let doc = lib.article(&id).unwrap();
    let mut dir: PathBuf = doc.markdown_path.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().unwrap().to_path_buf();
    }
    let bulk = dir.join("files/bulk");
    std::fs::create_dir_all(&bulk).unwrap();
    for index in 0..2049 {
        std::fs::write(
            bulk.join(format!("p{index:04}.bin")),
            format!("bulk-{index:04}-payload"),
        )
        .unwrap();
    }
    lib.sync_enable().unwrap();

    let library_id = lib.info().id.clone();
    let remote_changed = Arc::new(AtomicBool::new(false));
    let handler_changed = remote_changed.clone();
    let handler_library = library_id.clone();
    let server = MockServer::start(move |request| match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/dav/probe/library.json") => MockResponse::new(200).body(
            serde_json::json!({"protocol":2,"library_id": handler_library}).to_string(),
        ),
        ("PROPFIND", "/dav/probe/devices/") => {
            let mut entries: Vec<(String, bool)> = vec![("/dav/probe/devices/".to_string(), true)];
            if handler_changed.load(Ordering::SeqCst) {
                entries.push((
                    "/dav/probe/devices/dev_peer/progress.json".to_string(),
                    false,
                ));
            }
            let refs: Vec<(&str, bool)> = entries
                .iter()
                .map(|(href, collection)| (href.as_str(), *collection))
                .collect();
            MockResponse::new(207).body(propfind_collection(&refs))
        }
        ("GET", "/dav/probe/devices/dev_peer/progress.json") => {
            let body = serde_json::json!({
                "protocol": 2,
                "library_id": handler_library,
                "device_id": "dev_peer",
                "latest_seq": 1
            });
            MockResponse::new(200).body(body.to_string())
        }
        _ => MockResponse::new(404),
    });
    let target = webdav_target(&server, "probe");
    let cancel = Arc::new(AtomicBool::new(false));

    // 本地有未隔离待发：直接返回 true，不访问远端。
    assert!(lib.cloud_sync_probe(&target, &cancel).unwrap());
    assert_eq!(server.requests().len(), 0, "本地有待发不应联网空转");

    // 通过本地目录远端触发一次隔离，只留下 blocked 条目。
    let local_remote = LocalDirStorage::new(root.path().join("local-remote"));
    assert!(lib.sync_push(&local_remote).is_err());
    let status = lib.sync_status().unwrap();
    assert_eq!((status.pending_changes, status.blocked_changes), (1, 1));

    // 只有 blocked：不得误判成本机待同步，远端无新批次返回 false。
    assert!(!lib.cloud_sync_probe(&target, &cancel).unwrap());
    let first_requests = server.requests().len();
    assert!(first_requests > 0);
    assert!(server
        .requests()
        .iter()
        .all(|r| r.method == "GET" || r.method == "PROPFIND"));

    // 远端有新批次时仍能正确报告 true。
    remote_changed.store(true, Ordering::SeqCst);
    assert!(lib.cloud_sync_probe(&target, &cancel).unwrap());
}
