//! M2 同步 WebDAV 后端集成回归。
//!
//! 所有常规用例只连接本机 `127.0.0.1` 临时 TCP stub，不访问外网、不读写真实图库；
//! 真机用例标记 `#[ignore]`，由 `FULLFOLD_WEBDAV_TEST_*` 环境变量触发且不打印凭证。

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fullfold_core::net::direct_agent_with_timeouts;
use fullfold_core::sync::{
    sha256_hex, Head, HeadRef, ObjectKey, RemoteError, RemoteErrorKind, SyncBackend, SyncRemote,
    Tree, TreeEntry, WebDavConfig, WebDavRemote, CHUNK_SIZE_BYTES, CHUNK_THRESHOLD_BYTES,
};

fn sha_of(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

fn sample_head(seq: u64) -> Head {
    Head::new(
        seq,
        sha256_hex(format!("commit-{seq}").as_bytes()),
        format!("head-{seq}"),
        1_700_000_000_000 + seq as i64,
        "alice-device",
    )
}

fn direct_agent() -> ureq::Agent {
    direct_agent_with_timeouts(Duration::from_secs(3), Duration::from_secs(5), 0)
}

fn normalize_etag_for_stub(raw: &str) -> String {
    let mut token = raw.trim();
    if token.get(..2).is_some_and(|prefix| prefix.eq_ignore_ascii_case("w/")) {
        token = token.get(2..).unwrap_or("").trim();
    }
    if token.len() >= 2 && token.starts_with('"') && token.ends_with('"') {
        token = &token[1..token.len() - 1];
    }
    token.trim().to_string()
}

// ---------------------------------------------------------------- 配置与寻址

#[test]
fn sync_webdav_config_validation_encoding_and_redaction() {
    let defaults = WebDavConfig::default();
    assert_eq!(defaults.directory, "/Fullfold");
    assert_eq!(defaults.min_request_interval_ms, 350);

    let invalid = [
        WebDavConfig::new("ftp://cloud.example/dav", "alice", "pw"),
        WebDavConfig::new("https://alice:secret@cloud.example/dav", "alice", "pw"),
        WebDavConfig::new("not a url", "alice", "pw"),
        WebDavConfig::new("https://cloud.example/dav?x=1", "alice", "pw"),
        WebDavConfig::new("https://cloud.example/dav", " ", "pw"),
        WebDavConfig::new("https://cloud.example/dav", "alice", ""),
        WebDavConfig::new("https://cloud.example/dav", "alice", "pw").with_directory("/a/../b"),
        WebDavConfig::new("https://cloud.example/dav", "alice", "pw").with_directory("/a//b"),
        WebDavConfig::new("https://cloud.example/dav", "alice", "pw").with_directory("/"),
        WebDavConfig::new("https://cloud.example/dav", "alice", "pw").with_directory("/a\\b"),
        WebDavConfig::new("https://cloud.example/dav", "alice", "pw").with_directory("C:/Users"),
    ];
    for config in invalid {
        let error = WebDavRemote::new(config).unwrap_err();
        assert!(matches!(error.kind, RemoteErrorKind::Config(_)), "{error:?}");
    }

    let sha = sha256_hex(b"hello");
    let key = ObjectKey::Blob(sha.clone());
    let remote = WebDavRemote::new(
        WebDavConfig::new(
            "https://cloud.example/remote.php/dav/files/alice/",
            "alice",
            "app-password",
        )
        .with_directory("/中文 目录/Fullfold/"),
    )
    .unwrap();
    assert_eq!(remote.config().directory, "/中文 目录/Fullfold");
    assert_eq!(
        remote.object_url(&key).unwrap(),
        format!(
            "https://cloud.example/remote.php/dav/files/alice/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95/Fullfold/o/{sha}"
        )
    );

    // base URL 里已有的百分号编码不能二次编码
    let pre_encoded = WebDavRemote::new(
        WebDavConfig::new("https://cloud.example/dav/my%20space", "alice", "pw")
            .with_directory("同步"),
    )
    .unwrap();
    assert_eq!(
        pre_encoded.object_url(&ObjectKey::Tree(sha.clone())).unwrap(),
        format!("https://cloud.example/dav/my%20space/%E5%90%8C%E6%AD%A5/t/{sha}")
    );

    let root = WebDavRemote::new(WebDavConfig::new(
        "http://127.0.0.1:9/",
        "alice",
        "pw",
    ))
    .unwrap();
    assert_eq!(
        root.object_url(&ObjectKey::Commit(sha.clone())).unwrap(),
        format!("http://127.0.0.1:9/Fullfold/m/{sha}")
    );
    assert!(matches!(
        root.object_url(&ObjectKey::Blob("bad".to_string()))
            .unwrap_err()
            .kind,
        RemoteErrorKind::Protocol(_)
    ));

    // Debug 与文案均不泄露密码、用户名或 Authorization 头
    let config = WebDavConfig::new(
        "https://alice:url-secret@cloud.example/dav",
        "alice-user",
        "super-secret-password",
    )
    .with_directory("Fullfold");
    let rendered_config = format!("{config:?}");
    assert!(!rendered_config.contains("super-secret-password"));
    assert!(!rendered_config.contains("alice-user"));
    assert!(!rendered_config.contains("url-secret"));
    let remote = WebDavRemote::new(WebDavConfig::new(
        "https://cloud.example/dav",
        "alice-user",
        "super-secret-password",
    ))
    .unwrap();
    let rendered_remote = format!("{remote:?}");
    assert!(!rendered_remote.contains("super-secret-password"));
    assert!(!rendered_remote.contains("alice-user"));
    assert!(!rendered_remote.contains("YWxpY2UtdXNlcg"));

    // 后端专属人话文案
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Auth).human_message_for(SyncBackend::WebDav),
        "认证失败，请核对账号和应用密码。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Permission).human_message_for(SyncBackend::WebDav),
        "没有写入权限，请换一个目录。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Network).human_message_for(SyncBackend::WebDav),
        "地址不可达，请检查 WebDAV 地址。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::RateLimited { retry_after: None })
            .human_message_for(SyncBackend::WebDav),
        "请求过于频繁，请稍后再试。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::QuotaExceeded).human_message_for(SyncBackend::WebDav),
        "存储空间已满，释放一些空间后再试。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Auth).human_message_for(SyncBackend::S3),
        RemoteError::new(RemoteErrorKind::Auth).human_message()
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Network).human_message_for(SyncBackend::SelfHosted),
        "无法访问服务器，请检查地址。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Auth).human_message_for(SyncBackend::SelfHosted),
        "连接密钥无效，请重新复制。"
    );
    assert_eq!(
        RemoteError::new(RemoteErrorKind::Permission).human_message_for(SyncBackend::SelfHosted),
        "配对码已过期，请在已连接的电脑上重新生成。"
    );
}

// ---------------------------------------------------------------- WebDAV stub

#[derive(Clone, Default)]
struct StubConfig {
    base_path: String,
    reject_conditional_status: Option<u16>,
    head_status: Option<u16>,
    delete_forbidden: bool,
    /// 模拟坚果云：ETag 为裸字符串（无引号），`If-Match` 只接受原样裸值。
    bare_etags: bool,
}

#[derive(Clone)]
struct Override {
    method: String,
    path_contains: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

#[derive(Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct StubState {
    config: StubConfig,
    dirs: BTreeSet<String>,
    files: BTreeMap<String, Vec<u8>>,
    etags: BTreeMap<String, String>,
    etag_seq: u64,
    requests: Vec<RecordedRequest>,
    overrides: VecDeque<Override>,
}

struct Stub {
    addr: String,
    state: Arc<Mutex<StubState>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Stub {
    fn start(config: StubConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let base = clean_path(&config.base_path);
        let mut dirs = BTreeSet::new();
        dirs.insert(base);
        let state = Arc::new(Mutex::new(StubState {
            config,
            dirs,
            files: BTreeMap::new(),
            etags: BTreeMap::new(),
            etag_seq: 0,
            requests: Vec::new(),
            overrides: VecDeque::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let join = {
            let state = state.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            // 每连接独立线程：单个慢/半开连接不能卡住后续请求，
                            // 并发测试共享同一 stub 时也不会互相串行阻塞。
                            let state = state.clone();
                            thread::spawn(move || handle_connection(stream, &state));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) if is_transient_accept_error(&error) => {
                            // 并发负载下 Windows 可能返回连接被重置/中止等瞬时错误，
                            // 继续监听而不是让 stub 线程静默退出。
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => {
                            // 未知错误同样短退避重试，仅由 stop 标志终止循环。
                            thread::sleep(Duration::from_millis(10));
                        }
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

    fn webdav_config(&self, directory: &str) -> WebDavConfig {
        WebDavConfig::new(format!("http://{}", self.addr), "alice", "app-password")
            .with_directory(directory)
            .with_min_request_interval_ms(0)
    }

    fn remote(&self, directory: &str) -> WebDavRemote {
        WebDavRemote::with_agent(self.webdav_config(directory), direct_agent())
            .expect("构造 WebDavRemote")
    }

    fn push_override(
        &self,
        method: &str,
        path_contains: &str,
        status: u16,
        headers: Vec<(&str, &str)>,
        body: Vec<u8>,
    ) {
        self.state.lock().unwrap().overrides.push_back(Override {
            method: method.to_string(),
            path_contains: path_contains.to_string(),
            status,
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body,
        });
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }

    fn object(&self, path: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().files.get(path).cloned()
    }

    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        self.state.lock().unwrap().files.clone()
    }

    fn put_raw(&self, path: &str, body: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state.etag_seq += 1;
        let etag = format!("\"raw-{}\"", state.etag_seq);
        state.etags.insert(path.to_string(), etag);
        state.files.insert(path.to_string(), body.to_vec());
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn clean_path(target: &str) -> String {
    let path = target.split('?').next().unwrap_or("");
    if path.len() > 1 {
        path.trim_end_matches('/').to_string()
    } else {
        path.to_string()
    }
}

fn parent_path(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((parent, _)) => parent,
        None => "",
    }
}

fn is_transient_accept_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::WouldBlock
    )
}

/// 读取一段数据；兼容阻塞流上偶发的非致命错误（`Interrupted`/`WouldBlock`）。
/// 返回 `Ok(0)` 表示对端关闭，返回 `Err(())` 表示阻塞超时或连接失败。
fn read_chunk(stream: &mut TcpStream, temp: &mut [u8]) -> Result<usize, ()> {
    let started = Instant::now();
    loop {
        match stream.read(temp) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                // Windows 上 accept 出的套接字可能继承监听套接字的非阻塞属性；
                // 统一在 handle_connection 里切回阻塞，这里再兜底等待可读，
                // 同时用本地截止时间兜住 `SO_RCVTIMEO` 返回的 WouldBlock。
                if started.elapsed() >= Duration::from_secs(5) {
                    return Err(());
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return Err(()),
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<StubState>>) {
    // Windows 的 accept 会继承监听套接字的非阻塞模式，这里显式恢复阻塞读，
    // 否则请求字节尚未到达时首读会直接 WouldBlock 并提前关闭连接。
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut temp = [0u8; 4096];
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

    let (status, extra_headers, response_body) = {
        let mut guard = state.lock().unwrap();
        guard.requests.push(RecordedRequest {
            method: method.clone(),
            target: target.clone(),
            headers: headers.clone(),
            body: body.clone(),
        });
        build_response(&mut guard, &method, &target, &headers, &body)
    };
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        207 => "Multi-Status",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        412 => "Precondition Failed",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
        _ => "Status",
    };
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response_body.len()
    );
    for (name, value) in extra_headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    write_all_best_effort(&mut stream, out.as_bytes());
    write_all_best_effort(&mut stream, &response_body);
    let _ = stream.flush();
}

fn write_all_best_effort(stream: &mut TcpStream, data: &[u8]) {
    let started = Instant::now();
    let mut written = 0;
    while written < data.len() {
        match stream.write(&data[written..]) {
            Ok(0) => return,
            Ok(count) => written += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= Duration::from_secs(5) {
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return,
        }
    }
}

fn build_response(
    state: &mut StubState,
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    if let Some(pos) = state
        .overrides
        .iter()
        .position(|item| item.method == method && target.contains(&item.path_contains))
    {
        let item = state.overrides.remove(pos).unwrap();
        return (item.status, item.headers, item.body);
    }
    let path = clean_path(target);
    match method {
        "GET" => match state.files.get(&path) {
            Some(bytes) => {
                let etag = state.etags.get(&path).cloned().unwrap_or_default();
                (200, vec![("ETag".to_string(), etag)], bytes.clone())
            }
            None => (404, vec![], vec![]),
        },
        "HEAD" => {
            if let Some(status) = state.config.head_status {
                return (status, vec![], vec![]);
            }
            match state.files.get(&path) {
                Some(_) => {
                    let etag = state.etags.get(&path).cloned().unwrap_or_default();
                    (200, vec![("ETag".to_string(), etag)], vec![])
                }
                None => (404, vec![], vec![]),
            }
        }
        "PUT" => {
            let has_if_match = headers.contains_key("if-match");
            let has_if_none_match = headers.contains_key("if-none-match");
            if let Some(status) = state.config.reject_conditional_status {
                if has_if_match || has_if_none_match {
                    return (status, vec![], b"conditional rejected".to_vec());
                }
            }
            if has_if_none_match
                && headers.get("if-none-match").map(String::as_str) == Some("*")
                && state.files.contains_key(&path)
            {
                return (412, vec![], b"precondition failed".to_vec());
            }
            if let Some(expected) = headers.get("if-match") {
                let expected = expected.trim();
                let matched = if expected == "*" {
                    state.files.contains_key(&path)
                } else if state.config.bare_etags {
                    // 裸 ETag 服务器（如坚果云）：按原始字符串精确匹配，带引号即 412。
                    state
                        .etags
                        .get(&path)
                        .is_some_and(|etag| etag == expected)
                } else {
                    match state.etags.get(&path) {
                        Some(etag) => {
                            normalize_etag_for_stub(expected) == normalize_etag_for_stub(etag)
                        }
                        None => false,
                    }
                };
                if !matched {
                    return (412, vec![], b"precondition failed".to_vec());
                }
            }
            let parent = parent_path(&path);
            if !state.dirs.contains(parent) {
                return (409, vec![], b"parent missing".to_vec());
            }
            state.etag_seq += 1;
            let etag = if state.config.bare_etags {
                format!("etag-{}", state.etag_seq)
            } else {
                format!("\"etag-{}\"", state.etag_seq)
            };
            state.etags.insert(path.clone(), etag.clone());
            state.files.insert(path, body.to_vec());
            (201, vec![("ETag".to_string(), etag)], vec![])
        }
        "DELETE" => {
            if state.config.delete_forbidden {
                return (403, vec![], b"delete forbidden".to_vec());
            }
            if state.files.remove(&path).is_some() {
                state.etags.remove(&path);
                (204, vec![], vec![])
            } else {
                (404, vec![], vec![])
            }
        }
        "MKCOL" => {
            let base = clean_path(&state.config.base_path);
            if path.is_empty() || path == "/" || path == base {
                return (405, vec![], vec![]);
            }
            if !state.dirs.contains(parent_path(&path)) {
                return (409, vec![], vec![]);
            }
            if state.dirs.contains(&path) {
                return (405, vec![], vec![]);
            }
            state.dirs.insert(path);
            (201, vec![], vec![])
        }
        "PROPFIND" => {
            if state.files.contains_key(&path) || state.dirs.contains(&path) {
                (207, vec![], b"<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\"/>".to_vec())
            } else {
                (404, vec![], vec![])
            }
        }
        _ => (400, vec![], vec![]),
    }
}

// ---------------------------------------------------------------- 全流程与条件写

#[test]
fn sync_webdav_roundtrip_collections_encoding_and_conditional_head() {
    let stub = Stub::start(StubConfig {
        base_path: "/remote.php/dav/files/alice".to_string(),
        ..StubConfig::default()
    });
    let remote = WebDavRemote::with_agent(
        WebDavConfig::new(
            format!("http://{}/remote.php/dav/files/alice", stub.addr),
            "alice",
            "app-password",
        )
        .with_directory("/中文 目录/Fullfold")
        .with_min_request_interval_ms(0),
        direct_agent(),
    )
    .unwrap();
    let expected_dir =
        "/remote.php/dav/files/alice/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95/Fullfold";

    remote.test_connection().unwrap();
    let requests = stub.requests();
    let mkcols: Vec<String> = requests
        .iter()
        .filter(|request| request.method == "MKCOL")
        .map(|request| request.target.clone())
        .collect();
    assert!(mkcols.contains(
        &"/remote.php/dav/files/alice/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95".to_string()
    ));
    assert!(mkcols.contains(&expected_dir.to_string()));
    for name in ["o", "c", "i", "t", "m"] {
        assert!(
            mkcols.contains(&format!("{expected_dir}/{name}")),
            "缺少子集合 MKCOL: {name}"
        );
    }

    let probe_put = requests
        .iter()
        .find(|request| request.method == "PUT" && request.target.contains(".fullfold-probe-"))
        .expect("写探测 PUT");
    assert!(probe_put.target.starts_with(&format!("{expected_dir}/")));
    assert_eq!(
        probe_put.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert!(!probe_put.body.is_empty() && probe_put.body.len() <= 32);
    assert!(probe_put
        .target
        .ends_with(std::str::from_utf8(&probe_put.body).unwrap()));
    assert_eq!(
        probe_put.headers.get("authorization").map(String::as_str),
        Some("Basic YWxpY2U6YXBwLXBhc3N3b3Jk")
    );
    assert!(requests
        .iter()
        .any(|request| request.method == "GET" && request.target == probe_put.target));
    assert!(requests
        .iter()
        .any(|request| request.method == "DELETE" && request.target == probe_put.target));
    assert!(stub
        .files()
        .keys()
        .all(|path| !path.contains(".fullfold-probe-")));
    for request in &requests {
        assert_eq!(
            request.headers.get("authorization").map(String::as_str),
            Some("Basic YWxpY2U6YXBwLXBhc3N3b3Jk")
        );
        for value in request.headers.values() {
            assert!(!value.contains("app-password"));
        }
    }

    // 空远端 get_head
    assert!(remote.get_head().unwrap().is_none());

    // 创建 head：If-None-Match: *，回读校验，ETag 归一化
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    assert_eq!(ref1.head, head1);
    let token1 = ref1.token.clone().expect("head token");
    assert!(token1.starts_with("etag-"));
    assert!(!token1.contains('"'));
    let head_url = format!("{expected_dir}/head.json");
    assert_eq!(
        stub.object(&head_url).as_deref(),
        Some(head1.to_json_bytes().as_slice())
    );
    let fetched1 = remote.get_head().unwrap().unwrap();
    assert_eq!(fetched1.head, head1);
    assert_eq!(fetched1.token.as_deref(), Some(token1.as_str()));
    let create_put = stub
        .requests()
        .into_iter()
        .find(|request| request.method == "PUT" && request.target == head_url)
        .expect("创建 head PUT");
    assert_eq!(
        create_put.headers.get("if-none-match").map(String::as_str),
        Some("*")
    );
    assert_eq!(
        create_put.headers.get("content-type").map(String::as_str),
        Some("application/json")
    );

    // 弱 ETag 与无引号 ETag 归一化
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "W/\"weak-9\"")],
        head1.to_json_bytes(),
    );
    assert_eq!(
        remote.get_head().unwrap().unwrap().token.as_deref(),
        Some("weak-9")
    );

    // 已存在时 expected=None 冲突并带回当前头部
    let err = remote.put_head(None, &sample_head(2)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => assert_eq!(current.head, head1),
        other => panic!("expected conflict, got {other:?}"),
    }

    // 条件更新：If-Match 带 RFC 实体标签引号，token 递增
    let head2 = sample_head(2);
    let ref2 = remote.put_head(Some(&fetched1), &head2).unwrap();
    assert_ne!(ref2.token, ref1.token);
    let update_put = stub
        .requests()
        .into_iter()
        .rev()
        .find(|request| request.method == "PUT" && request.target == head_url)
        .expect("更新 head PUT");
    let if_match = update_put.headers.get("if-match").expect("If-Match");
    assert_eq!(
        normalize_etag_for_stub(if_match),
        token1,
        "If-Match 应携带归一化 token 对应的实体标签"
    );
    assert!(if_match.starts_with('"') && if_match.ends_with('"'));

    // 过期 token 冲突并带回最新头部
    let err = remote.put_head(Some(&fetched1), &sample_head(3)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => assert_eq!(current.head, head2),
        other => panic!("expected conflict, got {other:?}"),
    }
    assert_eq!(remote.get_head().unwrap().unwrap().head, head2);

    // 不可变对象：写/存在/读/删
    let payload = b"blob payload";
    let key = ObjectKey::Blob(sha256_hex(payload));
    remote.put_object(&key, payload).unwrap();
    let object_path = format!("{expected_dir}/o/{}", key.sha());
    assert_eq!(stub.object(&object_path).as_deref(), Some(payload.as_slice()));
    assert!(remote.object_exists(&key).unwrap());
    assert_eq!(
        remote.get_object(&key).unwrap().as_deref(),
        Some(payload.as_slice())
    );
    remote.delete_object(&key).unwrap();
    assert!(!remote.object_exists(&key).unwrap());
    assert_eq!(remote.get_object(&key).unwrap(), None);
    remote.delete_object(&key).unwrap();

    // JSON 对象（Tree）走同一对象路径
    let tree = Tree::new(vec![TreeEntry {
        path: "a.txt".to_string(),
        sha: sha_of(0x11),
        size: 3,
        chunked: false,
    }])
    .unwrap();
    let tree_bytes = tree.canonical_bytes();
    let tree_key = ObjectKey::Tree(tree.sha());
    remote.put_object(&tree_key, &tree_bytes).unwrap();
    assert_eq!(
        remote.get_object(&tree_key).unwrap(),
        Some(tree_bytes.clone())
    );
    assert!(stub
        .object(&format!("{expected_dir}/t/{}", tree_key.sha()))
        .is_some());

    // 分块对象走 c/ 前缀
    let chunk_bytes = b"chunk bytes";
    let chunk_key = ObjectKey::Chunk(sha256_hex(chunk_bytes));
    remote.put_object(&chunk_key, chunk_bytes).unwrap();
    assert!(stub
        .object(&format!("{expected_dir}/c/{}", chunk_key.sha()))
        .is_some());
    assert_eq!(
        remote.get_object(&chunk_key).unwrap().as_deref(),
        Some(chunk_bytes.as_slice())
    );
}

#[test]
fn sync_webdav_put_head_falls_back_when_conditional_unsupported() {
    for status in [501u16, 400] {
        let stub = Stub::start(StubConfig {
            reject_conditional_status: Some(status),
            ..StubConfig::default()
        });
        let remote = stub.remote("/Fullfold");
        let head1 = sample_head(1);
        let ref1 = remote.put_head(None, &head1).unwrap();
        assert_eq!(ref1.head, head1);
        assert!(ref1.token.is_some());
        let unconditional_puts = |stub: &Stub| {
            stub.requests()
                .iter()
                .filter(|request| {
                    request.method == "PUT"
                        && !request.headers.contains_key("if-none-match")
                        && !request.headers.contains_key("if-match")
                })
                .count()
        };
        let requests = stub.requests();
        assert!(requests
            .iter()
            .any(|request| request.method == "PUT" && request.headers.contains_key("if-none-match")));
        assert_eq!(unconditional_puts(&stub), 1);
        assert!(requests.iter().any(|request| request.method == "GET"
            && request.target.ends_with("/head.json")));
        assert_eq!(remote.get_head().unwrap().unwrap().head, head1);

        // expected=None 但远端已有 head：回退路径先回读即冲突，不再无条件覆盖
        let err = remote.put_head(None, &sample_head(9)).unwrap_err();
        match err.kind {
            RemoteErrorKind::Conflict {
                current: Some(current),
            } => assert_eq!(current.head, head1),
            other => panic!("expected conflict, got {other:?}"),
        }
        assert_eq!(unconditional_puts(&stub), 1);

        // 过期 expected：回退路径同样先回读再冲突
        let stale = HeadRef {
            head: sample_head(99),
            token: Some("etag-stale".to_string()),
        };
        let err = remote.put_head(Some(&stale), &sample_head(10)).unwrap_err();
        assert!(matches!(
            err.kind,
            RemoteErrorKind::Conflict { current: Some(_) }
        ));
        assert_eq!(unconditional_puts(&stub), 1);
    }
}

#[test]
fn sync_webdav_put_head_409_missing_parent_retries_after_mkcol() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override("PUT", "/head.json", 409, vec![], b"parent missing".to_vec());
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    assert_eq!(ref1.head, head1);
    let head_puts = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.target.ends_with("/head.json"))
        .count();
    assert_eq!(head_puts, 2, "409 父集合缺失后应重试一次条件 PUT");
    assert_eq!(remote.get_head().unwrap().unwrap().head, head1);
}

#[test]
fn sync_webdav_put_head_persistent_409_is_conflict() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    stub.push_override("PUT", "/head.json", 409, vec![], vec![]);
    stub.push_override("PUT", "/head.json", 409, vec![], vec![]);
    let err = remote.put_head(Some(&ref1), &sample_head(2)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => assert_eq!(current.head, head1),
        other => panic!("expected conflict, got {other:?}"),
    }
}

#[test]
fn sync_webdav_put_head_bare_etag_server_falls_back_to_raw_if_match() {
    // 坚果云形态：GET 返回无引号裸 ETag，If-Match 必须先带引号（412）再回退裸值（201）。
    let stub = Stub::start(StubConfig {
        bare_etags: true,
        ..StubConfig::default()
    });
    let remote = stub.remote("/Fullfold");
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    let token1 = ref1.token.clone().expect("head token");
    assert!(token1.starts_with("etag-"));
    assert!(!token1.contains('"'), "token 应为归一化无引号形态：{token1}");
    let fetched1 = remote.get_head().unwrap().unwrap();
    assert_eq!(fetched1.head, head1);
    assert_eq!(fetched1.token.as_deref(), Some(token1.as_str()));

    let before = stub.requests().len();
    let head2 = sample_head(2);
    let ref2 = remote.put_head(Some(&fetched1), &head2).unwrap();
    assert_eq!(ref2.head, head2);
    assert_ne!(ref2.token.as_deref(), Some(token1.as_str()));
    let new_requests = stub.requests()[before..].to_vec();
    let head_puts: Vec<&RecordedRequest> = new_requests
        .iter()
        .filter(|request| request.method == "PUT" && request.target.ends_with("/head.json"))
        .collect();
    assert_eq!(head_puts.len(), 2, "应先发带引号 If-Match，412 后回退裸形态重试一次");
    let quoted = format!("\"{token1}\"");
    assert_eq!(
        head_puts[0].headers.get("if-match").map(String::as_str),
        Some(quoted.as_str())
    );
    assert_eq!(
        head_puts[1].headers.get("if-match").map(String::as_str),
        Some(token1.as_str())
    );
    assert_eq!(remote.get_head().unwrap().unwrap().head, head2);

    // 过期裸 token：回读头部与预期不一致，按冲突返回且不再回退裸形态。
    let stale = HeadRef {
        head: head1,
        token: Some(token1.clone()),
    };
    let before_stale = stub.requests().len();
    let err = remote.put_head(Some(&stale), &sample_head(3)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => assert_eq!(current.head, head2),
        other => panic!("expected conflict, got {other:?}"),
    }
    let stale_puts = stub.requests()[before_stale..]
        .iter()
        .filter(|request| request.method == "PUT" && request.target.ends_with("/head.json"))
        .count();
    assert_eq!(stale_puts, 1, "头部已变化时不应继续尝试裸形态回退");
}

#[test]
fn sync_webdav_redirects_follow_same_origin_only() {
    // 同源重定向：保留方法并携带 Authorization
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    let head1 = sample_head(1);
    stub.put_raw("/moved/head.json", &head1.to_json_bytes());
    stub.push_override(
        "GET",
        "/head.json",
        302,
        vec![("Location", "/moved/head.json")],
        vec![],
    );
    let fetched = remote.get_head().unwrap().unwrap();
    assert_eq!(fetched.head, head1);
    let requests = stub.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].target, "/moved/head.json");
    assert_eq!(
        requests[1].headers.get("authorization").map(String::as_str),
        Some("Basic YWxpY2U6YXBwLXBhc3N3b3Jk")
    );

    // 跨主机重定向：直接拒绝，不向新主机发送任何请求或凭证
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override(
        "GET",
        "/head.json",
        302,
        vec![("Location", "http://localhost:1/evil")],
        vec![],
    );
    let err = remote.get_head().unwrap_err();
    assert!(matches!(err.kind, RemoteErrorKind::Protocol(_)));
    assert_eq!(stub.requests().len(), 1);
    assert!(!err
        .human_message_for(SyncBackend::WebDav)
        .contains("app-password"));
}

#[test]
fn sync_webdav_loopback_default_agent_bypasses_process_proxy() {
    // 默认构造（非注入 Agent）必须对回环地址强制直连：即使宿主机设置了
    // HTTP(S)_PROXY，请求也不能被转发到外部代理端口。
    let stub = Stub::start(StubConfig::default());
    let head = sample_head(1);
    stub.put_raw("/Fullfold/head.json", &head.to_json_bytes());
    let remote = WebDavRemote::new(stub.webdav_config("/Fullfold")).expect("构造 WebDavRemote");
    let fetched = remote.get_head().expect("get_head").expect("head");
    assert_eq!(fetched.head, head);
}

#[test]
fn sync_webdav_put_head_gives_up_after_two_unconditional_writes() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();

    // 条件写返回 2xx，但回读发现被别的写入覆盖；两次无条件 PUT + 回读均不一致 → Conflict。
    let other = sample_head(77);
    let other_body = other.to_json_bytes();
    let head1_body = head1.to_json_bytes();
    let sequence = [
        (&other_body, "\"etag-other\""),
        (&head1_body, "\"etag-checked\""),
        (&other_body, "\"etag-other\""),
        (&head1_body, "\"etag-checked\""),
        (&other_body, "\"etag-other\""),
        (&other_body, "\"etag-other\""),
    ];
    for (body, etag) in sequence {
        stub.push_override("GET", "/head.json", 200, vec![("ETag", etag)], body.clone());
    }
    let err = remote.put_head(Some(&ref1), &sample_head(2)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => {
            assert_eq!(current.head, other);
            assert_eq!(current.token.as_deref(), Some("etag-other"));
        }
        other_kind => panic!("expected conflict, got {other_kind:?}"),
    }
    let head_puts: Vec<RecordedRequest> = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.target.ends_with("/head.json"))
        .collect();
    let conditional = head_puts
        .iter()
        .filter(|request| request.headers.contains_key("if-match"))
        .count();
    let unconditional = head_puts
        .iter()
        .filter(|request| {
            !request.headers.contains_key("if-match")
                && !request.headers.contains_key("if-none-match")
        })
        .count();
    assert_eq!(conditional, 1);
    assert_eq!(unconditional, 2);
}

#[test]
fn sync_webdav_put_head_readback_get_failure_propagates_without_second_put() {
    let head_puts = |stub: &Stub| {
        stub.requests()
            .into_iter()
            .filter(|request| request.method == "PUT" && request.target.ends_with("/head.json"))
            .count()
    };
    let unconditional_head_puts = |stub: &Stub| {
        stub.requests()
            .into_iter()
            .filter(|request| {
                request.method == "PUT"
                    && request.target.ends_with("/head.json")
                    && !request.headers.contains_key("if-match")
                    && !request.headers.contains_key("if-none-match")
            })
            .count()
    };

    // expected=None 无条件回退：写后回读不一致，随后的确认 GET 失败必须原样返回，
    // 不能把失败当成 head 不存在而再次无条件 PUT 覆盖并发写入。
    let stub = Stub::start(StubConfig {
        reject_conditional_status: Some(501),
        ..StubConfig::default()
    });
    let remote = stub.remote("/Fullfold");
    let other = sample_head(77);
    stub.push_override("GET", "/head.json", 404, vec![], vec![]);
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "\"etag-other\"")],
        other.to_json_bytes(),
    );
    stub.push_override("GET", "/head.json", 503, vec![], vec![]);
    let err = remote.put_head(None, &sample_head(1)).unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Server { status: 503 });
    // 1 次条件 PUT（被 501 拒绝）+ 1 次无条件 PUT；确认 GET 失败后不得再无条件 PUT。
    assert_eq!(head_puts(&stub), 2, "确认 GET 失败后不得再次无条件 PUT");
    assert_eq!(unconditional_head_puts(&stub), 1);

    // expected=Some 路径：回读不一致后的确认 GET 返回 401 时返回 Auth，而非 Conflict{None}。
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    let head1_body = head1.to_json_bytes();
    let other_body = other.to_json_bytes();
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "\"etag-other\"")],
        other_body.clone(),
    );
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "\"etag-checked\"")],
        head1_body,
    );
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "\"etag-other\"")],
        other_body,
    );
    stub.push_override("GET", "/head.json", 401, vec![], vec![]);
    let err = remote.put_head(Some(&ref1), &sample_head(2)).unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Auth);
    // 初始创建 1 次 + 条件 PUT 1 次 + 无条件 PUT 1 次；确认 GET 失败后不再有第二次无条件 PUT。
    assert_eq!(head_puts(&stub), 3, "确认 GET 失败后不得再次无条件 PUT");
    assert_eq!(unconditional_head_puts(&stub), 1);
}

// ---------------------------------------------------------------- 错误分类与探测

#[test]
fn sync_webdav_error_classification_and_test_connection_messages() {
    // 写探测 401 → Auth
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override(
        "PUT",
        ".fullfold-probe-",
        401,
        vec![],
        b"unauthorized".to_vec(),
    );
    let err = remote.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Auth);
    assert_eq!(
        err.human_message_for(SyncBackend::WebDav),
        "认证失败，请核对账号和应用密码。"
    );

    // 写探测阶段 403 → Permission
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override("MKCOL", "/Fullfold", 403, vec![], b"forbidden".to_vec());
    let err = remote.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Permission);
    assert_eq!(
        err.human_message_for(SyncBackend::WebDav),
        "没有写入权限，请换一个目录。"
    );

    // 读探测 403 → Auth
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override(
        "GET",
        ".fullfold-probe-",
        403,
        vec![],
        b"forbidden".to_vec(),
    );
    let err = remote.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Auth);
    assert_eq!(
        err.human_message_for(SyncBackend::WebDav),
        "认证失败，请核对账号和应用密码。"
    );

    // 写探测 507 → QuotaExceeded
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override("PUT", ".fullfold-probe-", 507, vec![], vec![]);
    let err = remote.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::QuotaExceeded);
    assert_eq!(
        err.human_message_for(SyncBackend::WebDav),
        "存储空间已满，释放一些空间后再试。"
    );

    // 写探测回读内容不一致 → Protocol
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    stub.push_override(
        "GET",
        ".fullfold-probe-",
        200,
        vec![],
        b"tampered".to_vec(),
    );
    assert!(matches!(
        remote.test_connection().unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));

    // DELETE 被拒不影响「可写」结论
    let stub = Stub::start(StubConfig {
        delete_forbidden: true,
        ..StubConfig::default()
    });
    let remote = stub.remote("/Fullfold");
    remote.test_connection().unwrap();

    // 限流、5xx、配额与读权限分类
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");

    stub.push_override(
        "GET",
        "/head.json",
        429,
        vec![("Retry-After", "5")],
        vec![],
    );
    let err = remote.get_head().unwrap_err();
    assert!(matches!(
        err.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay)
        } if delay == Duration::from_secs(5)
    ));
    assert_eq!(
        err.human_message_for(SyncBackend::WebDav),
        "请求过于频繁，请稍后再试。"
    );

    let future = chrono::Utc::now() + chrono::Duration::seconds(10);
    let http_date = future.format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    stub.push_override(
        "GET",
        "/head.json",
        429,
        vec![("Retry-After", http_date.as_str())],
        vec![],
    );
    match remote.get_head().unwrap_err().kind {
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay),
        } => {
            assert!(delay >= Duration::from_secs(4) && delay <= Duration::from_secs(12));
        }
        other => panic!("expected HTTP-date Retry-After, got {other:?}"),
    }

    stub.push_override("GET", "/head.json", 503, vec![], vec![]);
    assert_eq!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Server { status: 503 }
    );
    stub.push_override(
        "GET",
        "/head.json",
        503,
        vec![("Retry-After", "2")],
        vec![],
    );
    assert!(matches!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay)
        } if delay == Duration::from_secs(2)
    ));
    stub.push_override("GET", "/head.json", 500, vec![], vec![]);
    assert_eq!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Server { status: 500 }
    );
    stub.push_override("GET", "/head.json", 408, vec![], vec![]);
    assert_eq!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Network
    );
    stub.push_override("GET", "/head.json", 401, vec![], vec![]);
    assert_eq!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    stub.push_override("GET", "/head.json", 403, vec![], vec![]);
    assert_eq!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    stub.push_override("GET", "/head.json", 410, vec![], vec![]);
    assert_eq!(remote.get_head().unwrap(), None);
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "\"x\"")],
        b"{not-json".to_vec(),
    );
    assert!(matches!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));

    // 连接被直接关闭 → Network
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let join = thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            drop(stream);
        }
    });
    let dead = WebDavRemote::with_agent(
        WebDavConfig::new(format!("http://{addr}"), "alice", "app-password")
            .with_directory("/Fullfold")
            .with_min_request_interval_ms(0),
        direct_agent(),
    )
    .unwrap();
    let err = dead.get_head().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Network);
    assert_eq!(
        err.human_message_for(SyncBackend::WebDav),
        "地址不可达，请检查 WebDAV 地址。"
    );
    let _ = join.join();
}

// ---------------------------------------------------------------- 对象完整性与上限

#[test]
fn sync_webdav_object_integrity_limits_and_parent_retry() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");

    let payload = b"payload";
    let before = stub.requests().len();
    let bad_key = ObjectKey::Blob("not-a-sha".to_string());
    assert!(matches!(
        remote.put_object(&bad_key, payload).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert!(matches!(
        remote.get_object(&bad_key).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let wrong_key = ObjectKey::Blob(sha256_hex(b"other"));
    assert!(matches!(
        remote.put_object(&wrong_key, payload).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let big_blob_key = ObjectKey::Blob(sha256_hex(b"unused"));
    let big = vec![0u8; CHUNK_THRESHOLD_BYTES as usize + 1];
    assert!(matches!(
        remote.put_object(&big_blob_key, &big).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let empty_chunk = ObjectKey::Chunk(sha256_hex(b""));
    assert!(matches!(
        remote.put_object(&empty_chunk, b"").unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let big_chunk_bytes = vec![0u8; CHUNK_SIZE_BYTES as usize + 1];
    let big_chunk = ObjectKey::Chunk(sha256_hex(&big_chunk_bytes));
    assert!(matches!(
        remote.put_object(&big_chunk, &big_chunk_bytes)
            .unwrap_err()
            .kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert_eq!(stub.requests().len(), before, "本地校验失败不得发请求");

    // 读回内容被篡改 → Protocol
    let key = ObjectKey::Blob(sha256_hex(payload));
    remote.put_object(&key, payload).unwrap();
    let object_url = remote.object_url(&key).unwrap();
    let object_path = object_url
        .strip_prefix(&format!("http://{}", stub.addr))
        .unwrap()
        .to_string();
    stub.put_raw(&object_path, b"tampered");
    assert!(matches!(
        remote.get_object(&key).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));

    // 恢复对象；首次 PUT 409 父集合缺失 → MKCOL 父集合后重试一次
    remote.put_object(&key, payload).unwrap();
    let puts_before = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.target == object_path)
        .count();
    let mkcols_before = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "MKCOL")
        .count();
    stub.push_override("PUT", &format!("/o/{}", key.sha()), 409, vec![], vec![]);
    remote.put_object(&key, payload).unwrap();
    let puts_after = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.target == object_path)
        .count();
    let mkcols_after = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "MKCOL")
        .count();
    assert_eq!(puts_after, puts_before + 2);
    assert!(mkcols_after > mkcols_before);

    // 删除 404/410 视为成功；403 → Permission
    remote.delete_object(&key).unwrap();
    remote.delete_object(&key).unwrap();
    stub.push_override("DELETE", &format!("/o/{}", key.sha()), 410, vec![], vec![]);
    remote.delete_object(&key).unwrap();
    stub.push_override("DELETE", &format!("/o/{}", key.sha()), 403, vec![], vec![]);
    assert_eq!(
        remote.delete_object(&key).unwrap_err().kind,
        RemoteErrorKind::Permission
    );

    // put_object 错误分类
    let key2 = ObjectKey::Blob(sha256_hex(b"second"));
    stub.push_override("PUT", "/o/", 507, vec![], vec![]);
    assert_eq!(
        remote.put_object(&key2, b"second").unwrap_err().kind,
        RemoteErrorKind::QuotaExceeded
    );
    stub.push_override("PUT", "/o/", 429, vec![("Retry-After", "4")], vec![]);
    assert!(matches!(
        remote.put_object(&key2, b"second").unwrap_err().kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay)
        } if delay == Duration::from_secs(4)
    ));
    stub.push_override("PUT", "/o/", 503, vec![], vec![]);
    assert_eq!(
        remote.put_object(&key2, b"second").unwrap_err().kind,
        RemoteErrorKind::Server { status: 503 }
    );
    stub.push_override("PUT", "/o/", 503, vec![("Retry-After", "6")], vec![]);
    assert!(matches!(
        remote.put_object(&key2, b"second").unwrap_err().kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay)
        } if delay == Duration::from_secs(6)
    ));
    stub.push_override("PUT", "/o/", 401, vec![], vec![]);
    assert_eq!(
        remote.put_object(&key2, b"second").unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    stub.push_override("PUT", "/o/", 403, vec![], vec![]);
    assert_eq!(
        remote.put_object(&key2, b"second").unwrap_err().kind,
        RemoteErrorKind::Permission
    );
}

#[test]
fn sync_webdav_object_exists_falls_back_to_propfind() {
    for head_status in [405u16, 501] {
        let stub = Stub::start(StubConfig {
            head_status: Some(head_status),
            ..StubConfig::default()
        });
        let remote = stub.remote("/Fullfold");
        let payload = b"exists";
        let key = ObjectKey::Blob(sha256_hex(payload));
        remote.put_object(&key, payload).unwrap();
        assert!(remote.object_exists(&key).unwrap());
        let propfinds: Vec<RecordedRequest> = stub
            .requests()
            .into_iter()
            .filter(|request| request.method == "PROPFIND")
            .collect();
        let last = propfinds.last().expect("PROPFIND 回退");
        assert_eq!(last.headers.get("depth").map(String::as_str), Some("0"));
        assert!(last.body.starts_with(b"<?xml"));

        let missing = ObjectKey::Blob(sha256_hex(b"missing"));
        assert!(!remote.object_exists(&missing).unwrap());
    }
}

// ---------------------------------------------------------------- 限频

#[test]
fn sync_webdav_rate_limits_adjacent_requests() {
    // 首次请求不等待限频间隔（间隔设大留足调度抖动余量；单次请求不会真正等待）。
    let stub = Stub::start(StubConfig::default());
    let config = stub
        .webdav_config("/Fullfold")
        .with_min_request_interval_ms(2000);
    let remote = WebDavRemote::with_agent(config, direct_agent()).unwrap();
    let started = Instant::now();
    remote.get_head().unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(1000),
        "首次请求不应等待限频间隔"
    );

    // 相邻请求下界：客户端总耗时是确定性下界（调度抖动只会让它更长）；
    // 三次请求必须覆盖两次限频间隔，跳过等待或明显缩短间隔都会跌破下界。
    let stub = Stub::start(StubConfig::default());
    let config = stub
        .webdav_config("/Fullfold")
        .with_min_request_interval_ms(120);
    let remote = WebDavRemote::with_agent(config, direct_agent()).unwrap();
    let started = Instant::now();
    remote.get_head().unwrap();
    remote.get_head().unwrap();
    remote.get_head().unwrap();
    let elapsed = started.elapsed();
    let requests = stub.requests();
    assert_eq!(requests.len(), 3);
    assert!(
        elapsed >= Duration::from_millis(220),
        "三次请求总耗时不足以覆盖两次限频间隔：{elapsed:?}"
    );

    // 多线程并发共享同一后端时同样串行限频
    let stub = Stub::start(StubConfig::default());
    let config = stub
        .webdav_config("/Fullfold")
        .with_min_request_interval_ms(120);
    let remote = Arc::new(WebDavRemote::with_agent(config, direct_agent()).unwrap());
    let started = Instant::now();
    let handles: Vec<_> = (0..3)
        .map(|_| {
            let remote = remote.clone();
            thread::spawn(move || {
                remote.get_head().unwrap();
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(220),
        "并发请求总耗时不足以覆盖串行限频：{elapsed:?}"
    );
    assert_eq!(stub.requests().len(), 3);
}

// ---------------------------------------------------------------- 真机（默认忽略）

#[test]
#[ignore = "需要 FULLFOLD_WEBDAV_TEST_URL/USER/PASS/DIR 指向测试工作区"]
fn sync_webdav_real_backend_roundtrip() {
    let read_env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (Some(url), Some(username), Some(password), Some(directory)) = (
        read_env("FULLFOLD_WEBDAV_TEST_URL"),
        read_env("FULLFOLD_WEBDAV_TEST_USER"),
        read_env("FULLFOLD_WEBDAV_TEST_PASS"),
        read_env("FULLFOLD_WEBDAV_TEST_DIR"),
    ) else {
        return;
    };
    let config = WebDavConfig::new(url, username, password).with_directory(directory);
    let remote = WebDavRemote::new(config).expect("构造 WebDavRemote");
    remote.test_connection().expect("test_connection");

    let payload = b"fullfold webdav real roundtrip";
    let key = ObjectKey::Blob(sha256_hex(payload));
    remote.put_object(&key, payload).expect("put_object");
    assert!(remote.object_exists(&key).expect("object_exists"));
    assert_eq!(
        remote.get_object(&key).expect("get_object").as_deref(),
        Some(payload.as_slice())
    );

    let current = remote.get_head().expect("get_head");
    let next_seq = current.as_ref().map(|head| head.head.seq + 1).unwrap_or(1);
    let new_head = Head::new(
        next_seq,
        sha256_hex(b"fullfold-real-test-commit"),
        format!("real-test-{next_seq}"),
        1_700_000_000_000,
        "alice-test-device",
    );
    let expected = current.as_ref();
    remote.put_head(expected, &new_head).expect("put_head");
    assert_eq!(
        remote.get_head().expect("get_head").expect("head").head,
        new_head
    );

    remote.delete_object(&key).expect("delete_object");
    assert!(!remote.object_exists(&key).expect("object_exists after delete"));
}

// ---------------------------------------------------------------- 只读连接探测

#[test]
fn sync_webdav_readonly_probe_uses_only_read_requests() {
    // 目录尚未建立（PROPFIND 404）且无 head.json → 成功，不建目录、不写探针。
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote("/Fullfold");
    remote.test_connection_readonly().unwrap();
    let requests = stub.requests();
    assert!(requests.iter().any(|r| {
        r.method == "PROPFIND"
            && r.target == "/Fullfold"
            && r.headers.get("depth").map(String::as_str) == Some("0")
    }));
    assert!(requests
        .iter()
        .any(|r| r.method == "GET" && r.target.ends_with("/Fullfold/head.json")));
    assert!(requests
        .iter()
        .all(|r| matches!(r.method.as_str(), "OPTIONS" | "PROPFIND" | "HEAD" | "GET")));
    assert!(!requests
        .iter()
        .any(|r| matches!(r.method.as_str(), "MKCOL" | "PUT" | "DELETE")));
    assert!(!requests.iter().any(|r| r.target.contains(".fullfold-probe-")));
    assert!(stub.files().is_empty());

    // 目录存在（PROPFIND 207）且 head.json 可读 → 成功。
    let existing = Stub::start(StubConfig::default());
    existing.push_override(
        "PROPFIND",
        "/Fullfold",
        207,
        vec![],
        b"<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\"/>".to_vec(),
    );
    let head = sample_head(1);
    existing.put_raw("/Fullfold/head.json", &head.to_json_bytes());
    let remote = existing.remote("/Fullfold");
    remote.test_connection_readonly().unwrap();
    assert!(existing
        .requests()
        .iter()
        .all(|r| matches!(r.method.as_str(), "PROPFIND" | "GET")));
    assert_eq!(existing.files().len(), 1);

    // PROPFIND 403 → Auth；无任何写方法。
    let forbidden = Stub::start(StubConfig::default());
    forbidden.push_override(
        "PROPFIND",
        "/Fullfold",
        403,
        vec![],
        b"forbidden".to_vec(),
    );
    let remote = forbidden.remote("/Fullfold");
    assert_eq!(
        remote.test_connection_readonly().unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    assert!(!forbidden
        .requests()
        .iter()
        .any(|r| matches!(r.method.as_str(), "MKCOL" | "PUT" | "DELETE")));

    // head.json 401 → Auth；403 → Auth。
    let unauthorized = Stub::start(StubConfig::default());
    unauthorized.push_override("GET", "/Fullfold/head.json", 401, vec![], vec![]);
    let remote = unauthorized.remote("/Fullfold");
    assert_eq!(
        remote.test_connection_readonly().unwrap_err().kind,
        RemoteErrorKind::Auth
    );

    let denied = Stub::start(StubConfig::default());
    denied.push_override(
        "GET",
        "/Fullfold/head.json",
        403,
        vec![],
        b"forbidden".to_vec(),
    );
    let remote = denied.remote("/Fullfold");
    assert_eq!(
        remote.test_connection_readonly().unwrap_err().kind,
        RemoteErrorKind::Auth
    );

    // head.json 200 但内容非法（如门户页）→ Protocol，不误判为成功。
    let portal = Stub::start(StubConfig::default());
    portal.put_raw("/Fullfold/head.json", b"<html>login</html>");
    let remote = portal.remote("/Fullfold");
    assert!(matches!(
        remote.test_connection_readonly().unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));

    // 原写探测行为保留：test_connection 仍 MKCOL + PUT + GET + DELETE。
    let legacy = Stub::start(StubConfig::default());
    let remote = legacy.remote("/Fullfold");
    remote.test_connection().unwrap();
    let legacy_requests = legacy.requests();
    assert!(legacy_requests.iter().any(|r| r.method == "MKCOL"));
    assert!(legacy_requests
        .iter()
        .any(|r| r.method == "PUT" && r.target.contains(".fullfold-probe-")));
    assert!(legacy_requests
        .iter()
        .any(|r| r.method == "DELETE" && r.target.contains(".fullfold-probe-")));
}
