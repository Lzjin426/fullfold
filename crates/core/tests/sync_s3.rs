//! S3 后端定向模拟回归：SigV4 条件写、ETag、分页、限流重试、错误分类与零写入探测。
//!
//! 全部走本机 127.0.0.1 临时端口的轻量 HTTP stub，不使用真实凭据或外网。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use fullfold_core::sync::s3::{S3Config, S3Storage};
use fullfold_core::sync::{
    BoundedObject, BoundedRead, ChangeBody, ConditionalPut, DeviceProgress, LibraryConfig,
    RemoteBatch, RemoteLibrary, SYNC_PROTOCOL, SyncChange, SyncStorage,
};
use fullfold_core::{Backend, CloudSyncProvider, CloudSyncTarget, Fullfold};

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
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

struct StubResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    send_bytes: Option<usize>,
    chunked: bool,
}

impl StubResponse {
    fn new(status: u16, headers: Vec<(String, String)>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers,
            body: body.into(),
            send_bytes: None,
            chunked: false,
        }
    }

    fn truncated(mut self, bytes: usize) -> Self {
        self.send_bytes = Some(bytes);
        self
    }

    fn chunked(mut self) -> Self {
        self.chunked = true;
        self
    }
}

struct StubServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StubServer {
    fn start(handler: impl Fn(&RecordedRequest) -> StubResponse + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_requests = requests.clone();
        let thread_stop = stop.clone();
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        if let Some(request) = read_request(&mut stream) {
                            let response = handler(&request);
                            thread_requests.lock().unwrap().push(request);
                            let _ = write_response(&mut stream, response);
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
            requests,
            stop,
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

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
            break position + 4;
        }
        if buffer.len() > 64 * 1024 {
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
        if line.is_empty() {
            continue;
        }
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

fn write_response(stream: &mut TcpStream, response: StubResponse) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        412 => "Precondition Failed",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
        _ => "Status",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", response.status);
    if response.chunked {
        head.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n");
    } else {
        head.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n",
            response.body.len()
        ));
    }
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if response.chunked {
        let split = response.body.len() / 2;
        for chunk in [&response.body[..split], &response.body[split..]] {
            if chunk.is_empty() {
                continue;
            }
            stream.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())?;
            stream.write_all(chunk)?;
            stream.write_all(b"\r\n")?;
        }
        stream.write_all(b"0\r\n\r\n")?;
    } else {
        let send = response
            .send_bytes
            .map(|bytes| bytes.min(response.body.len()))
            .unwrap_or(response.body.len());
        stream.write_all(&response.body[..send])?;
    }
    stream.flush()
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn list_xml(keys: &[&str], next_token: Option<&str>) -> Vec<u8> {
    let mut body = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">",
    );
    body.push_str(&format!(
        "<IsTruncated>{}</IsTruncated>",
        next_token.is_some()
    ));
    if let Some(token) = next_token {
        body.push_str(&format!(
            "<NextContinuationToken>{}</NextContinuationToken>",
            escape_xml(token)
        ));
    }
    for key in keys {
        body.push_str(&format!(
            "<Contents><Key>{}</Key></Contents>",
            escape_xml(key)
        ));
    }
    body.push_str("</ListBucketResult>");
    body.into_bytes()
}

fn error_xml(code: &str) -> Vec<u8> {
    format!("<Error><Code>{code}</Code><Message>ignored detail</Message></Error>").into_bytes()
}

fn not_found_key() -> StubResponse {
    StubResponse::new(404, vec![], error_xml("NoSuchKey"))
}

fn test_config(endpoint: &str) -> S3Config {
    S3Config::new(
        endpoint,
        "example-bucket",
        "auto",
        "example-access",
        "example-secret",
    )
    .with_prefix("fullfold")
    .with_session_token("example-token")
}

fn test_storage(endpoint: &str) -> S3Storage {
    S3Storage::new(test_config(endpoint)).unwrap()
}

#[test]
fn config_defaults_https_requirement_and_redaction() {
    for rejected in [
        "http://example.test",
        "http://192.0.2.10:9000",
        "ftp://127.0.0.1:9000",
        "https://example-access:example-secret@example.test",
        "https://example.test?token=example-token",
        "https://example.test/#fragment",
    ] {
        let error = S3Storage::new(test_config(rejected)).unwrap_err().to_string();
        assert!(!error.contains("example-secret"), "{error}");
        assert!(!error.contains("example-access"), "{error}");
        assert!(!error.contains("example-token"), "{error}");
    }
    assert!(S3Storage::new(test_config("http://127.0.0.1:9000")).is_ok());
    assert!(S3Storage::new(test_config("http://localhost:9000")).is_ok());
    assert!(S3Storage::new(test_config("https://s3.example.test")).is_ok());
    let config = test_config("https://s3.example.test")
        .with_prefix("  /team/  ")
        .with_region("");
    let storage = S3Storage::new(config).unwrap();
    assert_eq!(storage.config().prefix, "team");
    assert_eq!(storage.config().region, "auto");
    let rendered = format!("{storage:?}");
    assert!(rendered.contains("<redacted>"));
    for secret in ["example-access", "example-secret", "example-token"] {
        assert!(!rendered.contains(secret), "{rendered}");
    }
    let error = S3Storage::new(
        S3Config::new(
            "https://example.test",
            "bad bucket",
            "auto",
            "example-access",
            "example-secret",
        )
        .with_session_token("example-token"),
    )
    .unwrap_err()
    .to_string();
    for secret in ["example-access", "example-secret", "example-token"] {
        assert!(!error.contains(secret), "{error}");
    }
}

#[test]
fn conditional_puts_use_strong_etag_and_never_overwrite_on_conflict() {
    struct State {
        object: Option<(Vec<u8>, String)>,
        counter: usize,
    }
    let state = Arc::new(Mutex::new(State {
        object: None,
        counter: 0,
    }));
    let handler_state = state.clone();
    let server = StubServer::start(move |request| {
        let path = request.target.split('?').next().unwrap_or("");
        if request.target.contains("list-type=2") {
            return StubResponse::new(200, vec![], list_xml(&[], None));
        }
        if path.ends_with("/library.json") && request.method == "GET" {
            return not_found_key();
        }
        match request.method.as_str() {
            "GET" => match &handler_state.lock().unwrap().object {
                Some((bytes, etag)) => StubResponse::new(
                    200,
                    vec![("ETag".to_string(), etag.clone())],
                    bytes.clone(),
                ),
                None => not_found_key(),
            },
            "PUT" => {
                let mut state = handler_state.lock().unwrap();
                let condition_ok = match (
                    request.header("if-none-match"),
                    request.header("if-match"),
                    state.object.as_ref(),
                ) {
                    (Some("*"), None, None) => true,
                    (Some("*"), None, Some(_)) => false,
                    (None, Some(expected), Some((_, current))) => {
                        expected == current.as_str()
                    }
                    _ => false,
                };
                if !condition_ok {
                    return StubResponse::new(412, vec![], error_xml("PreconditionFailed"));
                }
                state.counter += 1;
                let etag = format!("\"v{}\"", state.counter);
                state.object = Some((request.body.clone(), etag.clone()));
                StubResponse::new(
                    200,
                    vec![("ETag".to_string(), etag)],
                    Vec::new(),
                )
            }
            _ => StubResponse::new(405, vec![], Vec::new()),
        }
    });
    let storage = test_storage(&server.endpoint());
    let key = "objects/state.bin";
    assert!(storage.get_with_version(key).unwrap().is_none());

    let first = storage
        .put_if_version(key, b"first", None)
        .unwrap();
    let ConditionalPut::Written { version: first_version } = first else {
        panic!("条件创建应成功");
    };
    assert_eq!(first_version, "\"v1\"");

    assert_eq!(
        storage.put_if_version(key, b"second", None).unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get(key).unwrap().as_deref(), Some(b"first".as_slice()));

    let current = storage.get_with_version(key).unwrap().unwrap();
    assert_eq!(current.version, "\"v1\"");
    let ConditionalPut::Written { version: second_version } = storage
        .put_if_version(key, b"second", Some(&first_version))
        .unwrap()
    else {
        panic!("持有最新版本应可更新");
    };
    assert_eq!(second_version, "\"v2\"");
    assert_eq!(
        storage.put_if_version(key, b"stale", Some(&first_version)).unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get(key).unwrap().as_deref(), Some(b"second".as_slice()));

    // 真实并发条件写：只能一个成功，失败方绝不覆盖成功方内容。
    let barrier = Barrier::new(2);
    let (left, right) = thread::scope(|scope| {
        let left_storage = storage.clone();
        let right_storage = storage.clone();
        let left_version = second_version.clone();
        let right_version = second_version.clone();
        let barrier = &barrier;
        let left = scope.spawn(move || {
            barrier.wait();
            left_storage
                .put_if_version(key, b"left", Some(&left_version))
                .unwrap()
        });
        let right = scope.spawn(move || {
            barrier.wait();
            right_storage
                .put_if_version(key, b"right", Some(&right_version))
                .unwrap()
        });
        (left.join().unwrap(), right.join().unwrap())
    });
        let stored = storage.get(key).unwrap().unwrap();
    match (left, right) {
        (ConditionalPut::Written { .. }, ConditionalPut::Conflict) => {
            assert_eq!(stored, b"left")
        }
        (ConditionalPut::Conflict, ConditionalPut::Written { .. }) => {
            assert_eq!(stored, b"right")
        }
        other => panic!("并发条件写应一胜一负：{other:?}"),
    }

    let before = server.requests();
    storage.test_connection().unwrap();
    let after = server.requests();
    let probe_requests = &after[before.len()..];
    assert!(!probe_requests.is_empty());
    assert!(
        probe_requests
            .iter()
            .all(|request| request.method == "GET"),
        "连接检查只允许只读 GET"
    );
    assert!(probe_requests.iter().all(|request| request.body.is_empty()));
    let put_requests: Vec<&RecordedRequest> = before
        .iter()
        .filter(|request| request.method == "PUT")
        .collect();
    assert_eq!(put_requests[0].header("if-none-match"), Some("*"));
    assert!(put_requests[1].header("if-match").is_none());
    let conditional_headers: Vec<&str> = put_requests
        .iter()
        .filter_map(|request| request.header("if-match"))
        .collect();
    assert!(conditional_headers.contains(&"\"v1\""));
    assert!(conditional_headers.contains(&"\"v2\""));
    for request in &put_requests {
        let auth = request.header("authorization").unwrap();
        assert!(auth.contains("x-amz-security-token"));
        assert!(request.header("x-amz-security-token").is_some());
        assert!(!auth.contains("example-secret"));
    }
}

#[test]
fn weak_wildcard_and_invalid_etags_are_rejected_for_conditional_versioning() {
    let server = StubServer::start(|request| {
        let path = request.target.split('?').next().unwrap_or("");
        let headers = |value: &str| vec![("ETag".to_string(), value.to_string())];
        match path.rsplit('/').next().unwrap_or("") {
            "weak" => StubResponse::new(200, headers("W/\"weak\""), b"plain".to_vec()),
            "lower-weak" => StubResponse::new(200, headers("w/\"weak\""), b"plain".to_vec()),
            "wildcard" => StubResponse::new(200, headers("*"), b"plain".to_vec()),
            "quoted-wildcard" => StubResponse::new(200, headers("\"*\""), b"plain".to_vec()),
            "unquoted" => StubResponse::new(200, headers("plain-etag"), b"plain".to_vec()),
            "empty" => StubResponse::new(200, headers("\"\""), b"plain".to_vec()),
            "missing" => StubResponse::new(200, vec![], b"plain".to_vec()),
            "strong" => StubResponse::new(200, headers("\"strong-etag\""), b"plain".to_vec()),
            _ => StubResponse::new(200, vec![], b"plain".to_vec()),
        }
    });
    let storage = test_storage(&server.endpoint());
    for key in [
        "weak",
        "lower-weak",
        "wildcard",
        "quoted-wildcard",
        "unquoted",
        "empty",
        "missing",
    ] {
        let error = storage
            .get_with_version(key)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("强 ETag") && error.contains("条件发布"),
            "{key}: {error}"
        );
        assert_eq!(
            storage.get(key).unwrap().as_deref(),
            Some(b"plain".as_slice()),
            "普通只读 GET 不受 ETag 限制影响"
        );
    }
    let versioned = storage.get_with_version("strong").unwrap().unwrap();
    assert_eq!(versioned.version, "\"strong-etag\"");

    let before = server.requests().len();
    for bad in [
        "W/\"strong-etag\"",
        "w/\"strong-etag\"",
        "*",
        "\"*\"",
        "strong-etag",
        "\"\"",
        "\"a,b\"",
        " \"strong-etag\" extra",
    ] {
        let error = storage
            .put_if_version("strong", b"overwrite", Some(bad))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("强 ETag") && error.contains("拒绝"),
            "{bad}: {error}"
        );
    }
    assert_eq!(
        server.requests().len(),
        before,
        "弱/通配/非法版本必须在发请求前拒绝"
    );
}

#[test]
fn successful_put_without_trusted_etag_verifies_same_response_content() {
    struct Case {
        put_etag: Option<&'static str>,
        read_etag: Option<&'static str>,
        overwrite_on_read: bool,
    }
    let cases = [
        // PUT 响应缺少可信版本，但同一次 GET 响应内容一致且带强版本 -> 成功回执。
        Case {
            put_etag: None,
            read_etag: Some("\"own-etag\""),
            overwrite_on_read: false,
        },
        // PUT 响应只有弱 ETag，同样不能直接采信；回读内容一致且强 ETag -> 成功。
        Case {
            put_etag: Some("W/\"weak\""),
            read_etag: Some("\"own-etag\""),
            overwrite_on_read: false,
        },
        // 回读内容已被另一个写端覆盖 -> 冲突，不能把别人的版本当自己的回执。
        Case {
            put_etag: None,
            read_etag: Some("\"other-etag\""),
            overwrite_on_read: true,
        },
        // PUT 响应弱 ETag 且回读已被覆盖 -> 冲突。
        Case {
            put_etag: Some("W/\"weak\""),
            read_etag: Some("\"other-etag\""),
            overwrite_on_read: true,
        },
    ];
    for case in cases {
        let state = Arc::new(Mutex::new(Vec::new()));
        let handler_state = state.clone();
        let server = StubServer::start(move |request| match request.method.as_str() {
            "PUT" => {
                *handler_state.lock().unwrap() = request.body.clone();
                let headers = case
                    .put_etag
                    .map(|etag| vec![("ETag".to_string(), etag.to_string())])
                    .unwrap_or_default();
                StubResponse::new(200, headers, Vec::new())
            }
            "GET" => {
                let bytes = if case.overwrite_on_read {
                    b"other-writer".to_vec()
                } else {
                    handler_state.lock().unwrap().clone()
                };
                let headers = case
                    .read_etag
                    .map(|etag| vec![("ETag".to_string(), etag.to_string())])
                    .unwrap_or_default();
                StubResponse::new(200, headers, bytes)
            }
            "HEAD" => StubResponse::new(500, vec![], Vec::new()),
            _ => StubResponse::new(405, vec![], Vec::new()),
        });
        let storage = test_storage(&server.endpoint());
        let outcome = storage
            .put_if_version("catalog/manifest.json", b"mine", None)
            .unwrap();
        if case.overwrite_on_read {
            assert_eq!(
                outcome,
                ConditionalPut::Conflict,
                "回读内容变化必须返回冲突而非假成功"
            );
        } else {
            let ConditionalPut::Written { version } = outcome else {
                panic!("回读一致且强 ETag 应确认成功");
            };
            assert_eq!(version, "\"own-etag\"");
        }
        let requests = server.requests();
        assert!(
            requests.iter().all(|request| request.method != "HEAD"),
            "不得用 HEAD 猜测他人版本"
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "PUT")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "GET")
                .count(),
            1
        );
    }

    // 回读内容一致，但响应仍缺强 ETag（缺失/弱/通配） -> 明确失败，不伪造成功回执。
    for read_etag in [None, Some("W/\"weak\""), Some("*")] {
        let server = StubServer::start(move |request| match request.method.as_str() {
            "PUT" => StubResponse::new(200, vec![], Vec::new()),
            "GET" => {
                let headers = read_etag
                    .map(|etag| vec![("ETag".to_string(), etag.to_string())])
                    .unwrap_or_default();
                StubResponse::new(200, headers, b"mine".to_vec())
            }
            _ => StubResponse::new(405, vec![], Vec::new()),
        });
        let storage = test_storage(&server.endpoint());
        let error = storage
            .put_if_version("catalog/manifest.json", b"mine", None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("强 ETag") && error.contains("回执"),
            "{read_etag:?}: {error}"
        );
    }

    // 成功回读时对象已消失 -> 冲突，不当作成功。
    let server = StubServer::start(|request| match request.method.as_str() {
        "PUT" => StubResponse::new(200, vec![], Vec::new()),
        "GET" => not_found_key(),
        _ => StubResponse::new(405, vec![], Vec::new()),
    });
    let storage = test_storage(&server.endpoint());
    assert_eq!(
        storage
            .put_if_version("catalog/manifest.json", b"mine", None)
            .unwrap(),
        ConditionalPut::Conflict
    );
}

#[test]
fn list_objects_v2_paginates_and_encodes_prefix_token_and_path() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let server = StubServer::start(move |request| {
        if request.method == "GET" && request.target.contains("list-type=2") {
            let index = handler_calls.fetch_add(1, Ordering::SeqCst);
            if index == 0 {
                return StubResponse::new(
                    200,
                    vec![],
                    list_xml(
                        &[
                            "fullfold/docs/b.json",
                            "fullfold/docs/",
                            "fullfold/docs/a.json",
                        ],
                        Some("tok+/="),
                    ),
                );
            }
            return StubResponse::new(
                200,
                vec![],
                list_xml(&["fullfold/docs/c.json"], None),
            );
        }
        // 带空格与中文前缀的对象路径必须正确百分号编码。
        assert_eq!(
            request.target,
            "/example-bucket/my%20prefix/%E4%B8%AD%E6%96%87/library.json"
        );
        StubResponse::new(
            200,
            vec![("ETag".to_string(), "\"v1\"".to_string())],
            b"encoded".to_vec(),
        )
    });
    let storage = test_storage(&server.endpoint());
    let keys = storage.list("docs/").unwrap();
    assert_eq!(keys, vec!["docs/a.json", "docs/b.json", "docs/c.json"]);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request.method == "GET"));
    assert_eq!(
        requests[0].target,
        "/example-bucket?list-type=2&prefix=fullfold%2Fdocs%2F"
    );
    assert_eq!(
        requests[1].target,
        "/example-bucket?continuation-token=tok%2B%2F%3D&list-type=2&prefix=fullfold%2Fdocs%2F"
    );

    let encoded_storage = S3Storage::new(
        test_config(&server.endpoint()).with_prefix("my prefix/中文"),
    )
    .unwrap();
    assert_eq!(
        encoded_storage.get("library.json").unwrap().as_deref(),
        Some(b"encoded".as_slice())
    );
    assert!(storage.list("docs//").is_err());
}

#[test]
fn rate_limit_retries_are_bounded() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let server = StubServer::start(move |_| {
        let index = handler_calls.fetch_add(1, Ordering::SeqCst);
        if index < 2 {
            StubResponse::new(
                429,
                vec![("Retry-After".to_string(), "0".to_string())],
                error_xml("SlowDown"),
            )
        } else {
            StubResponse::new(200, vec![], b"ok".to_vec())
        }
    });
    let storage = test_storage(&server.endpoint());
    assert_eq!(storage.get("library.json").unwrap().as_deref(), Some(b"ok".as_slice()));
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let always_calls = Arc::new(AtomicUsize::new(0));
    let always_handler_calls = always_calls.clone();
    let limited = StubServer::start(move |_| {
        always_handler_calls.fetch_add(1, Ordering::SeqCst);
        StubResponse::new(
            503,
            vec![("Retry-After".to_string(), "0".to_string())],
            error_xml("SlowDown"),
        )
    });
    let limited_storage = test_storage(&limited.endpoint());
    let error = limited_storage.get("library.json").unwrap_err().to_string();
    assert!(error.contains("限流"), "{error}");
    assert_eq!(always_calls.load(Ordering::SeqCst), 3);
}

#[test]
fn conditional_write_refuses_when_server_lacks_atomicity() {
    for (status, code) in [(501, "NotImplemented"), (400, "InvalidArgument")] {
        let server = StubServer::start(move |_| {
            StubResponse::new(status, vec![], error_xml(code))
        });
        let storage = test_storage(&server.endpoint());
        let error = storage
            .put_if_version("catalog/manifest.json", b"{}", None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("不支持") && error.contains("条件写入"), "{error}");
        let requests = server.requests();
        assert_eq!(requests.len(), 1, "服务端不支持条件写时禁止退化为无条件下写");
        assert_eq!(requests[0].method, "PUT");
        assert_eq!(requests[0].header("if-none-match"), Some("*"));
    }
}

#[test]
fn errors_are_classified_and_never_leak_credentials_or_follow_redirects() {
    let second = StubServer::start(|_| StubResponse::new(200, vec![], b"unexpected".to_vec()));
    let second_endpoint = second.endpoint();
    let server = StubServer::start(move |request| {
        let path = request.target.split('?').next().unwrap_or("");
        if path.ends_with("/auth") {
            return StubResponse::new(
                403,
                vec![],
                b"<Error><Code>InvalidAccessKeyId</Code><Message>example-access example-secret example-token</Message></Error>".to_vec(),
            );
        }
        if path.ends_with("/denied") {
            return StubResponse::new(
                403,
                vec![],
                error_xml("AccessDenied"),
            );
        }
        if path.ends_with("/missing-bucket") {
            return StubResponse::new(404, vec![], error_xml("NoSuchBucket"));
        }
        if path.ends_with("/missing") {
            return not_found_key();
        }
        if path.ends_with("/server") {
            return StubResponse::new(
                500,
                vec![("Retry-After".to_string(), "0".to_string())],
                error_xml("InternalError"),
            );
        }
        if path.ends_with("/quota") {
            return StubResponse::new(507, vec![], error_xml("InsufficientStorage"));
        }
        if path.ends_with("/redirect") {
            return StubResponse::new(
                302,
                vec![("Location".to_string(), format!("{second_endpoint}/steal"))],
                Vec::new(),
            );
        }
        StubResponse::new(418, vec![], Vec::new())
    });
    let storage = test_storage(&server.endpoint());
    let auth = storage.get("auth").unwrap_err();
    assert!(auth.cloud_sync_auth_failed());
    let auth = auth.to_string();
    assert!(auth.contains("凭据"), "{auth}");
    let denied = storage.get("denied").unwrap_err();
    assert!(!denied.cloud_sync_auth_failed());
    let denied = denied.to_string();
    assert!(denied.contains("权限"), "{denied}");
    let bucket = storage.get("missing-bucket").unwrap_err().to_string();
    assert!(bucket.contains("存储桶不存在"), "{bucket}");
    assert!(storage.get("missing").unwrap().is_none());
    let server_error = storage.get("server").unwrap_err().to_string();
    assert!(server_error.contains("暂时不可用"), "{server_error}");
    let quota = storage.get("quota").unwrap_err().to_string();
    assert!(quota.contains("配额"), "{quota}");
    let redirect = storage.get("redirect").unwrap_err().to_string();
    assert!(redirect.contains("重定向"), "{redirect}");
    assert!(
        second.requests().is_empty(),
        "重定向不得把签名凭据转发到其他源"
    );
    let rendered = format!("{storage:?}");
    for error in [&auth, &denied, &bucket, &server_error, &quota, &redirect, &rendered] {
        for secret in [
            "example-access",
            "example-secret",
            "example-token",
            "Authorization",
        ] {
            assert!(!error.contains(secret), "泄漏 {secret}: {error}");
        }
    }
    let server_hits = server
        .requests()
        .iter()
        .filter(|request| request.target.ends_with("/server"))
        .count();
    assert_eq!(server_hits, 3, "5xx 有界重试 3 次");
}

#[test]
fn accepted_and_partial_statuses_are_not_treated_as_complete() {
    // GET 206 Partial Content：普通读、带版本读、列举与连接检查都不得把部分内容当完整成功。
    let partial = StubServer::start(|request| {
        if request.method == "GET" && request.target.contains("list-type=2") {
            StubResponse::new(
                206,
                vec![("ETag".to_string(), "\"list-partial\"".to_string())],
                list_xml(&["fullfold/partial.json"], None),
            )
        } else if request.method == "GET" {
            StubResponse::new(
                206,
                vec![("ETag".to_string(), "\"v206\"".to_string())],
                b"partial".to_vec(),
            )
        } else {
            StubResponse::new(405, vec![], Vec::new())
        }
    });
    let storage = test_storage(&partial.endpoint());
    let error = storage.get("library.json").unwrap_err().to_string();
    assert!(error.contains("200") && error.contains("206"), "{error}");
    let error = storage
        .get_with_version("library.json")
        .unwrap_err()
        .to_string();
    assert!(error.contains("200") && error.contains("206"), "{error}");
    let error = storage.list("").unwrap_err().to_string();
    assert!(error.contains("200") && error.contains("206"), "{error}");
    let error = storage.test_connection().unwrap_err().to_string();
    assert!(error.contains("200") && error.contains("206"), "{error}");

    // PUT 202 Accepted 带 ETag 也不算落盘完成；普通写与条件写都必须失败，且不得继续回读假成功。
    let accepted = StubServer::start(|request| match request.method.as_str() {
        "PUT" => StubResponse::new(
            202,
            vec![("ETag".to_string(), "\"v202\"".to_string())],
            Vec::new(),
        ),
        "GET" => StubResponse::new(
            200,
            vec![("ETag".to_string(), "\"v202\"".to_string())],
            b"new".to_vec(),
        ),
        _ => StubResponse::new(405, vec![], Vec::new()),
    });
    let storage = test_storage(&accepted.endpoint());
    let error = storage.put("library.json", b"new").unwrap_err().to_string();
    assert!(error.contains("202") && error.contains("未确认完成"), "{error}");
    let plain_requests = accepted.requests();
    assert_eq!(plain_requests.len(), 1);
    assert_eq!(plain_requests[0].method, "PUT");

    let before = accepted.requests().len();
    let error = storage
        .put_if_version("library.json", b"new", None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("202") && error.contains("条件写入未确认完成"),
        "{error}"
    );
    let conditional_requests = accepted.requests();
    let new_requests = &conditional_requests[before..];
    assert_eq!(new_requests.len(), 1);
    assert_eq!(new_requests[0].method, "PUT");
}

#[test]
fn s3_background_probe_reads_only_header_list_and_foreign_progress() {
    let dir = tempfile::tempdir().unwrap();
    let library = Fullfold::open_with_sync_install_id(dir.path(), "probe-install").unwrap();
    let state = library.sync_enable().unwrap();
    let library_id = state.library_id.unwrap();
    let own = format!("fullfold/devices/{}/progress.json", state.device_id.unwrap());
    let peer = "fullfold/devices/peer/progress.json";
    let published = Arc::new(AtomicBool::new(false));
    let visibility = published.clone();
    let server = StubServer::start(move |request| {
        assert_eq!(request.method, "GET");
        if request.target.ends_with("/fullfold/library.json") {
            return StubResponse::new(200, vec![], serde_json::to_vec(&RemoteLibrary {
                protocol: SYNC_PROTOCOL, library_id: library_id.clone(),
            }).unwrap());
        }
        if request.target.contains("list-type=2") {
            let mut keys = vec![own.as_str()];
            if visibility.load(Ordering::SeqCst) {
                keys.push(peer);
            }
            return StubResponse::new(200, vec![], list_xml(&keys, None));
        }
        if request.target.ends_with("fullfold/batches/peer/1.json") {
            return StubResponse::new(200, vec![], serde_json::to_vec(&RemoteBatch {
                protocol: SYNC_PROTOCOL, library_id: library_id.clone(), device_id: "peer".into(), seq: 1,
                changes: vec![SyncChange {
                    change_id: "peer-1".into(), item_id: "__library__".into(), device_version: 1,
                    body: ChangeBody::Library { config: LibraryConfig {
                        tag_styles: serde_json::json!({}),
                        ..Default::default()
                    } },
                }],
            }).unwrap());
        }
        let device_id = if request.target.ends_with(&own) {
            own.split('/').nth(2).unwrap()
        } else {
            assert!(request.target.ends_with(peer), "unexpected probe path");
            "peer"
        };
        StubResponse::new(200, vec![], serde_json::to_vec(&DeviceProgress {
            protocol: SYNC_PROTOCOL, library_id: library_id.clone(),
            device_id: device_id.into(), latest_seq: 1,
        }).unwrap())
    });
    let target = CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: server.endpoint(),
        bucket: "example-bucket".into(),
        region: "auto".into(),
        prefix: "fullfold".into(),
        path_style: Some(true),
        username: "example-access".into(),
        secret: "example-secret".into(),
        session_token: None,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    assert!(!library.cloud_sync_probe(&target, &cancel).unwrap());
    assert_eq!(server.requests().len(), 2);
    published.store(true, Ordering::SeqCst);
    assert!(library.cloud_sync_probe(&target, &cancel).unwrap());
    assert_eq!(server.requests().len(), 5);
    assert_eq!(library.sync_status().unwrap().cursors, state.cursors);
    assert_eq!(library.sync_pull(&test_storage(&server.endpoint())).unwrap().batches, 1);
    let requests_before = server.requests().len();
    assert!(!library.cloud_sync_probe(&target, &cancel).unwrap());
    let requests = server.requests();
    let idle = &requests[requests_before..];
    assert_eq!(idle.len(), 3);
    assert!(idle.iter().all(|request| {
        request.method == "GET" && !request.target.contains("/batches/") && !request.target.contains("/attachments/")
    }));
}

#[test]
fn s3_long_retry_after_is_returned_without_shortening_or_sleeping() {
    let server = StubServer::start(|_| StubResponse::new(
        503,
        vec![("Retry-After".into(), "240".into())],
        error_xml("SlowDown"),
    ));
    let error = test_storage(&server.endpoint()).get("library.json").unwrap_err();
    assert_eq!(error.cloud_sync_retry_after(), Some(Duration::from_secs(240)));
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn s3_bounded_get_classifies_protocol_errors_with_small_object_budget() {
    let server = StubServer::start(|request| {
        let path = request.target.split('?').next().unwrap_or("");
        if path.ends_with("/expired") {
            let mut xml = b"<Error><Code>ExpiredToken</Code><Message>".to_vec();
            xml.extend(std::iter::repeat_n(b'x', 4096));
            xml.extend_from_slice(b"</Message></Error>");
            return StubResponse::new(403, vec![], xml);
        }
        if path.ends_with("/denied") {
            return StubResponse::new(403, vec![], error_xml("AccessDenied"));
        }
        if path.ends_with("/missing-bucket") {
            return StubResponse::new(404, vec![], error_xml("NoSuchBucket"));
        }
        if path.ends_with("/missing-key") {
            return StubResponse::new(404, vec![], error_xml("NoSuchKey"));
        }
        StubResponse::new(404, vec![], Vec::new())
    });
    let storage = test_storage(&server.endpoint());
    let enough = 8192;

    let expired = storage.get_bounded("expired", enough).unwrap_err();
    assert!(
        expired.cloud_sync_auth_failed(),
        "足够诊断预算必须识别 ExpiredToken：{expired}"
    );
    let expired_text = expired.to_string();
    assert!(
        expired_text.contains("凭据") || expired_text.contains("过期"),
        "{expired_text}"
    );

    let denied = storage.get_bounded("denied", enough).unwrap_err();
    assert!(!denied.cloud_sync_auth_failed(), "{denied}");
    assert!(denied.to_string().contains("权限"), "{denied}");

    let bucket = storage
        .get_bounded("missing-bucket", enough)
        .unwrap_err()
        .to_string();
    assert!(bucket.contains("存储桶不存在"), "{bucket}");

    let missing = storage
        .get_bounded_accounted("missing-key", enough)
        .unwrap();
    assert_eq!(missing.object, BoundedObject::Missing);
    assert_eq!(
        missing.bytes_read,
        error_xml("NoSuchKey").len() as u64,
        "404 非空诊断正文必须回报为实际读取字节"
    );

    for key in ["expired", "denied", "missing-bucket", "missing-key"] {
        let deferred = storage.get_bounded_accounted(key, 4).unwrap();
        assert_eq!(
            deferred,
            BoundedRead {
                object: BoundedObject::Deferred { bytes_read: 4 },
                bytes_read: 4
            },
            "余额不足以可靠分类 {key} 时必须延期且只读 4 字节"
        );
    }
    let retried = storage.get_bounded_with_usage("expired", enough);
    let auth = retried
        .outcome
        .expect_err("下一轮余额足够后必须到达真实 ExpiredToken 错误");
    assert!(auth.cloud_sync_auth_failed(), "{auth}");
    assert!(retried.bytes_read > 4, "完整诊断正文应计入实际读取字节");
}

#[test]
fn s3_partial_retry_bytes_share_limit_and_chunked_exact_boundary_is_found() {
    let full = b"0123456789".to_vec();
    for (path, budget, expect_found) in [("partial-big", 14, true), ("partial-small", 10, false)] {
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = calls.clone();
        let value = full.clone();
        let server = StubServer::start(move |request| {
            if request.target.contains(path) {
                let attempt = handler_calls.fetch_add(1, Ordering::SeqCst);
                let response = StubResponse::new(200, vec![], value.clone());
                return if attempt == 0 {
                    response.truncated(4)
                } else {
                    response
                };
            }
            StubResponse::new(404, vec![], Vec::new())
        });
        let storage = test_storage(&server.endpoint());
        let read = storage.get_bounded_accounted(path, budget).unwrap();
        if expect_found {
            assert_eq!(
                read,
                BoundedRead {
                    object: BoundedObject::Found(full.clone()),
                    bytes_read: 14
                },
                "前一次已读 4 字节必须计入同次预算，重试只可用剩余 10 字节"
            );
            assert_eq!(calls.load(Ordering::SeqCst), 2);
        } else {
            assert_eq!(
                read.object,
                BoundedObject::Deferred { bytes_read: 4 },
                "重试剩余额度不足以完整读取时必须延期而不是误报 TooLarge/Found"
            );
            assert_eq!(read.bytes_read, 4);
        }
    }

    let chunk_body = full.clone();
    let server = StubServer::start(move |_| StubResponse::new(200, vec![], chunk_body.clone()).chunked());
    let storage = test_storage(&server.endpoint());
    let read = storage.get_bounded_accounted("exact", 10).unwrap();
    assert_eq!(
        read,
        BoundedRead {
            object: BoundedObject::Found(full),
            bytes_read: 10
        },
        "无 Content-Length 的分块响应恰好等于余额时不得多读探测字节或误判超限"
    );
}

#[test]
fn s3_bounded_get_respects_limit_and_reports_missing() {
    let server = StubServer::start(|request| {
        if request.target.contains("small") {
            StubResponse::new(200, vec![], b"12345".to_vec())
        } else if request.target.contains("large") {
            StubResponse::new(200, vec![], vec![b'x'; 8192])
        } else {
            StubResponse::new(404, vec![], Vec::new())
        }
    });
    let storage = test_storage(&server.endpoint());
    assert_eq!(
        storage.get_bounded("small", 5).unwrap(),
        BoundedObject::Found(b"12345".to_vec())
    );
    assert_eq!(
        storage.get_bounded("small", 4).unwrap(),
        BoundedObject::TooLarge { bytes_read: 0 }
    );
    assert_eq!(
        storage.get_bounded("large", 100).unwrap(),
        BoundedObject::TooLarge { bytes_read: 0 }
    );
    assert_eq!(
        storage.get_bounded("absent", 100).unwrap(),
        BoundedObject::Missing
    );
}
