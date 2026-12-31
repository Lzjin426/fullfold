//! S3 目标前缀只读检查 / 占用与库头判定 / 创建不覆盖 / 错误分类回归（本机回环 stub）。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fullfold_core::{
    classify_cloud_sync_error, Backend, CloudSyncAction, CloudSyncDirectoryState, CloudSyncErrorKind,
    CloudSyncProvider, CloudSyncTarget, Fullfold,
};

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl RecordedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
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

struct StubServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    handle: Option<JoinHandle<()>>,
}

impl StubServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&RecordedRequest) -> StubResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        if let Some(request) = read_request(&mut stream) {
                            requests_thread.lock().unwrap().push(request.clone());
                            let response = handler(&request);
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
            requests,
            handle: Some(handle),
        }
    }

    fn endpoint(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for StubServer {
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
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let content_length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);
    Some(RecordedRequest {
        method,
        target,
        headers,
        body,
    })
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

fn list_xml(keys: &[&str]) -> Vec<u8> {
    let mut body = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><IsTruncated>false</IsTruncated>"#,
    );
    for key in keys {
        body.push_str("<Contents><Key>");
        body.push_str(key);
        body.push_str("</Key></Contents>");
    }
    body.push_str("</ListBucketResult>");
    body.into_bytes()
}

fn error_xml(code: &str) -> Vec<u8> {
    format!("<Error><Code>{code}</Code><Message>ignored</Message></Error>").into_bytes()
}

fn s3_target(server: &StubServer, prefix: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: server.endpoint(),
        bucket: "example-bucket".to_string(),
        region: "auto".to_string(),
        prefix: prefix.to_string(),
        path_style: Some(true),
        username: "example-access".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    }
}

fn is_list(request: &RecordedRequest) -> bool {
    request.target.contains("list-type=2")
}

#[test]
fn s3_inspect_prefix_uses_bounded_lists_and_reports_library() {
    let server = StubServer::start(|request| {
        let target = request.target.as_str();
        if target.starts_with("/example-bucket?") {
            if target.contains("prefix=empty%2F") {
                return StubResponse::new(200).body(list_xml(&[]));
            }
            if target.contains("prefix=empty&") || target.ends_with("prefix=empty") {
                return StubResponse::new(200).body(list_xml(&[]));
            }
            if target.contains("prefix=haschild%2F") {
                return StubResponse::new(200).body(list_xml(&["haschild/item.json"]));
            }
            if target.contains("prefix=exact%2F") {
                return StubResponse::new(200).body(list_xml(&[]));
            }
            if target.contains("prefix=exact&") || target.ends_with("prefix=exact") {
                return StubResponse::new(200).body(list_xml(&["exact"]));
            }
            if target.contains("prefix=sibling%2F") {
                return StubResponse::new(200).body(list_xml(&[]));
            }
            if target.contains("prefix=sibling&") || target.ends_with("prefix=sibling") {
                return StubResponse::new(200).body(list_xml(&["sibling-folder/x"]));
            }
            return StubResponse::new(200).body(list_xml(&[]));
        }
        if target == "/example-bucket/empty/library.json"
            || target == "/example-bucket/sibling/library.json"
        {
            return StubResponse::new(404).body(error_xml("NoSuchKey"));
        }
        if target == "/example-bucket/haslib/library.json" {
            return StubResponse::new(200)
                .body(br#"{"protocol":2,"library_id":"lib_s3_abc"}"#.to_vec());
        }
        if target == "/example-bucket/haslib/catalog/manifest.json" {
            return StubResponse::new(200)
                .body(br#"{"library_id":"lib_s3_abc","pages":[{"count":5,"live_count":4}]}"#.to_vec());
        }
        if target.ends_with("/library.json") {
            return StubResponse::new(404).body(error_xml("NoSuchKey"));
        }
        StubResponse::new(404).body(error_xml("NoSuchKey"))
    });
    let lib = Fullfold::open(tempfile::tempdir().unwrap().path().join("lib")).unwrap();

    let empty = lib.cloud_sync_inspect(&s3_target(&server, "empty")).unwrap();
    assert_eq!(empty.directory, CloudSyncDirectoryState::Missing);
    let haschild = lib.cloud_sync_inspect(&s3_target(&server, "haschild")).unwrap();
    assert_eq!(haschild.directory, CloudSyncDirectoryState::Occupied);
    let exact = lib.cloud_sync_inspect(&s3_target(&server, "exact")).unwrap();
    assert_eq!(exact.directory, CloudSyncDirectoryState::Occupied);
    let sibling = lib.cloud_sync_inspect(&s3_target(&server, "sibling")).unwrap();
    assert_eq!(
        sibling.directory,
        CloudSyncDirectoryState::Missing,
        "同名前缀兄弟对象不算占用"
    );
    let haslib = lib.cloud_sync_inspect(&s3_target(&server, "haslib")).unwrap();
    assert_eq!(haslib.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(haslib.library_id.as_deref(), Some("lib_s3_abc"));
    assert_eq!(haslib.active_items, Some(4));
    assert_eq!(haslib.trashed_items, Some(1));

    let requests = server.requests();
    assert!(requests.iter().all(|r| r.method == "GET"));
    let lists: Vec<&RecordedRequest> = requests.iter().filter(|r| is_list(r)).collect();
    assert!(!lists.is_empty());
    for request in &lists {
        assert!(
            request.target.contains("max-keys=1"),
            "目录占用检查必须使用 max-keys=1: {}",
            request.target
        );
    }
    // 库存在时只读库头 + 目录计数，不做前缀列表。
    let before_haslib = requests
        .iter()
        .position(|r| r.target == "/example-bucket/haslib/library.json")
        .unwrap();
    let after_haslib = &requests[before_haslib..];
    assert!(after_haslib.iter().all(|r| !is_list(r)));
}

#[test]
fn s3_create_rejects_existing_library_and_occupied_prefix_without_put() {
    let server = StubServer::start(|request| {
        let target = request.target.as_str();
        if target.starts_with("/example-bucket?") {
            if target.contains("prefix=occupied%2F") {
                return StubResponse::new(200).body(list_xml(&["occupied/object.bin"]));
            }
            return StubResponse::new(200).body(list_xml(&[]));
        }
        if target == "/example-bucket/haslib/library.json" {
            return StubResponse::new(200)
                .body(br#"{"protocol":2,"library_id":"lib_other"}"#.to_vec());
        }
        if target.ends_with("/library.json") {
            return StubResponse::new(404).body(error_xml("NoSuchKey"));
        }
        StubResponse::new(404).body(error_xml("NoSuchKey"))
    });
    let lib = Fullfold::open(tempfile::tempdir().unwrap().path().join("lib")).unwrap();
    let cancel = AtomicBool::new(false);
    for prefix in ["haslib", "occupied"] {
        let err = lib
            .cloud_sync_run(
                &s3_target(&server, prefix),
                CloudSyncAction::Create,
                &cancel,
                &mut |_| {},
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("已有云端图库") || err.to_string().contains("占用"),
            "{prefix}: {err}"
        );
    }
    assert!(server.requests().iter().all(|r| r.method == "GET"));
}

#[test]
fn s3_create_missing_prefix_creates_conditional_header_and_join_is_read_only() {
    let state = Arc::new(Mutex::new(None::<Vec<u8>>));
    let handler_state = state.clone();
    let server = StubServer::start(move |request| {
        let target = request.target.as_str();
        if target.starts_with("/example-bucket?") {
            return StubResponse::new(200).body(list_xml(&[]));
        }
        if target == "/example-bucket/fresh/library.json" {
            if request.method == "PUT" {
                *handler_state.lock().unwrap() = Some(request.body.clone());
                return StubResponse::new(201).header("ETag", "\"lib-v1\"");
            }
            let stored = handler_state.lock().unwrap().clone();
            return match stored {
                Some(body) => StubResponse::new(200).body(body),
                None => StubResponse::new(404).body(error_xml("NoSuchKey")),
            };
        }
        if target == "/example-bucket/joinok/library.json" {
            return StubResponse::new(200)
                .body(br#"{"protocol":2,"library_id":"lib_s3_join"}"#.to_vec());
        }
        if target.ends_with("/library.json") {
            return StubResponse::new(404).body(error_xml("NoSuchKey"));
        }
        StubResponse::new(404).body(error_xml("NoSuchKey"))
    });
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(root.path().join("lib")).unwrap();
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run(
        &s3_target(&server, "fresh"),
        CloudSyncAction::Create,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    assert!(lib.sync_status().unwrap().enabled);
    let requests = server.requests();
    let put = requests
        .iter()
        .find(|r| r.method == "PUT" && r.target == "/example-bucket/fresh/library.json")
        .expect("应条件写库头");
    assert_eq!(put.header("if-none-match"), Some("*"));
    let header: serde_json::Value = serde_json::from_slice(&put.body).unwrap();
    assert_eq!(header["protocol"], 2);
    assert_eq!(
        state.lock().unwrap().as_deref(),
        Some(put.body.as_slice()),
        "库头已写入 stub"
    );
    assert!(requests.iter().all(|r| r.method != "POST" && r.method != "DELETE"));

    let joiner = Fullfold::open(root.path().join("join")).unwrap();
    let before = server.requests().len();
    joiner
        .cloud_sync_run(
            &s3_target(&server, "joinok"),
            CloudSyncAction::Join,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(joiner.info().id, "lib_s3_join");
    let join_requests = &server.requests()[before..];
    assert!(join_requests.iter().all(|r| r.method == "GET"));
    assert!(join_requests
        .iter()
        .all(|r| r.target.contains("/example-bucket")));
}

#[test]
fn s3_inspect_error_classification_is_stable() {
    let lib = Fullfold::open(tempfile::tempdir().unwrap().path().join("lib")).unwrap();
    let err_server = StubServer::start(|request| {
        if request.target == "/example-bucket/err401/library.json" {
            StubResponse::new(401).body(error_xml("InvalidAccessKeyId"))
        } else if request.target == "/example-bucket/err403/library.json" {
            StubResponse::new(403).body(error_xml("AccessDenied"))
        } else if request.target == "/example-bucket/err507/library.json" {
            StubResponse::new(507).body(error_xml("QuotaExceeded"))
        } else {
            StubResponse::new(404).body(error_xml("NoSuchKey"))
        }
    });
    for (prefix, expected) in [
        ("err401", CloudSyncErrorKind::NeedsAuth),
        ("err403", CloudSyncErrorKind::PermissionDenied),
        ("err507", CloudSyncErrorKind::SpaceFull),
    ] {
        let err = lib
            .cloud_sync_inspect(&s3_target(&err_server, prefix))
            .unwrap_err();
        assert_eq!(classify_cloud_sync_error(&err), expected, "{prefix}: {err}");
    }
}
