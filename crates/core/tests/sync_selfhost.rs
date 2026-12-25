//! M4b1 自部署云同步客户端集成回归：SelfHostedRemote、配对/初始化 API、
//! 本机 loopback HTTP stub（对齐 cloud-sync-worker 契约）与双机 SyncEngine 往返。
//!
//! 所有用例只连接 `127.0.0.1` 临时端口，不访问外网、不读写真实图库；密钥/令牌
//! 全部为测试内生成的占位值。

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fullfold_core::net::{direct_agent_with_timeouts, proxy_config, set_proxy_config, ProxyConfig};
use fullfold_core::sync::{
    is_valid_sha256_hex, selfhost_health, selfhost_pair, selfhost_setup, sha256_hex, ChunkSpec,
    Commit, FileIndex, Head, HeadRef, ObjectKey, RemoteErrorKind, SelfHostConfig,
    SelfHostedRemote, SyncBackend, SyncEngine, SyncOutcomeStatus, SyncRemote, Tree, TreeEntry,
    CHUNK_SIZE_BYTES, CHUNK_THRESHOLD_BYTES, SELFHOST_PROTOCOL,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold, Sort,
};
use serde_json::json;

fn direct_agent() -> ureq::Agent {
    direct_agent_with_timeouts(Duration::from_secs(3), Duration::from_secs(10), 0)
}

fn now_real_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- loopback stub

#[derive(Clone)]
struct StubConfig {
    setup_token: String,
    connection_key: String,
    initialized: bool,
    now_ms: i64,
    max_active_codes: usize,
    pair_unavailable: bool,
    quota_limit_bytes: Option<u64>,
    service: String,
    protocol: String,
    storage: String,
}

impl Default for StubConfig {
    fn default() -> Self {
        Self {
            setup_token: "example-setup-token-not-real-0123456789".to_string(),
            connection_key: format!("qk_{}", "0123456789abcdef".repeat(3)),
            initialized: true,
            now_ms: 1_700_000_000_000,
            max_active_codes: 8,
            pair_unavailable: false,
            quota_limit_bytes: None,
            service: "fullfold-cloud-sync".to_string(),
            protocol: SELFHOST_PROTOCOL.to_string(),
            storage: "do".to_string(),
        }
    }
}

#[derive(Clone)]
struct Override {
    method: String,
    path_prefix: String,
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

struct CodeState {
    expires_at_ms: i64,
    used: bool,
}

struct StubState {
    config: StubConfig,
    head: Option<Head>,
    objects: BTreeMap<String, Vec<u8>>,
    codes: BTreeMap<String, CodeState>,
    code_counter: u64,
    requests: Vec<RecordedRequest>,
    overrides: VecDeque<Override>,
}

type StubResponse = (u16, Vec<(String, String)>, Vec<u8>);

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
        let state = Arc::new(Mutex::new(StubState {
            config,
            head: None,
            objects: BTreeMap::new(),
            codes: BTreeMap::new(),
            code_counter: 0,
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
                            let state = state.clone();
                            thread::spawn(move || handle_connection(stream, &state));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) if is_transient_accept_error(&error) => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(10)),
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

    fn config(&self) -> SelfHostConfig {
        let state = self.state.lock().unwrap();
        SelfHostConfig {
            url: self.base_url(),
            connection_key: state.config.connection_key.clone(),
        }
    }

    fn connection_key(&self) -> String {
        self.state.lock().unwrap().config.connection_key.clone()
    }

    fn remote(&self) -> SelfHostedRemote {
        SelfHostedRemote::with_agent(self.config(), direct_agent()).expect("构造 SelfHostedRemote")
    }

    fn remote_with_key(&self, key: &str) -> SelfHostedRemote {
        let mut config = self.config();
        config.connection_key = key.to_string();
        SelfHostedRemote::with_agent(config, direct_agent()).expect("构造 SelfHostedRemote")
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }

    fn head(&self) -> Option<Head> {
        self.state.lock().unwrap().head.clone()
    }

    fn object(&self, relative: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().objects.get(relative).cloned()
    }

    fn tamper_object(&self, relative: &str, bytes: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .objects
            .insert(relative.to_string(), bytes);
    }

    fn set_now(&self, now_ms: i64) {
        self.state.lock().unwrap().config.now_ms = now_ms;
    }

    fn set_quota(&self, limit: Option<u64>) {
        self.state.lock().unwrap().config.quota_limit_bytes = limit;
    }

    fn set_protocol(&self, protocol: &str) {
        self.state.lock().unwrap().config.protocol = protocol.to_string();
    }

    fn set_service(&self, service: &str) {
        self.state.lock().unwrap().config.service = service.to_string();
    }

    fn set_pair_unavailable(&self, value: bool) {
        self.state.lock().unwrap().config.pair_unavailable = value;
    }

    fn push_override(
        &self,
        method: &str,
        path_prefix: &str,
        status: u16,
        headers: Vec<(&str, &str)>,
        body: Vec<u8>,
    ) {
        self.state.lock().unwrap().overrides.push_back(Override {
            method: method.to_string(),
            path_prefix: path_prefix.to_string(),
            status,
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body,
        });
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

fn read_chunk(stream: &mut TcpStream, temp: &mut [u8]) -> Result<usize, ()> {
    let started = Instant::now();
    loop {
        match stream.read(temp) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= Duration::from_secs(5) {
                    return Err(());
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return Err(()),
        }
    }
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

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<StubState>>) {
    // Windows 的 accept 会继承监听套接字的非阻塞模式，这里显式恢复阻塞读。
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
    let mut out = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        reason_phrase(status),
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

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
        _ => "Status",
    }
}

fn json_resp(status: u16, value: serde_json::Value) -> StubResponse {
    (
        status,
        vec![
            (
                "Content-Type".to_string(),
                "application/json; charset=utf-8".to_string(),
            ),
            ("Cache-Control".to_string(), "no-store".to_string()),
        ],
        serde_json::to_vec(&value).expect("序列化 stub 响应"),
    )
}

fn error_resp(status: u16, code: &str) -> StubResponse {
    json_resp(
        status,
        json!({"error": {"code": code, "message": code}}),
    )
}

fn conflict_resp(current: Option<Head>) -> StubResponse {
    let payload = match current {
        Some(head) => json!({
            "error": {"code": "conflict", "message": "conflict"},
            "current": head,
        }),
        None => json!({
            "error": {"code": "conflict", "message": "conflict"},
            "current": null,
        }),
    };
    json_resp(409, payload)
}

fn authorized(state: &StubState, headers: &BTreeMap<String, String>) -> bool {
    let expected = format!("Bearer {}", state.config.connection_key);
    headers
        .get("authorization")
        .map(|value| value == &expected)
        .unwrap_or(false)
}

fn valid_object_envelope(kind: &str, sha: &str, bytes: &[u8]) -> bool {
    match kind {
        "o" => sha256_hex(bytes) == sha,
        "c" => {
            !bytes.is_empty()
                && bytes.len() as u64 <= CHUNK_SIZE_BYTES
                && sha256_hex(bytes) == sha
        }
        "i" => FileIndex::parse(bytes)
            .map(|index| index.canonical_bytes() == bytes && index.sha256 == sha)
            .unwrap_or(false),
        "t" => Tree::parse(bytes)
            .map(|tree| tree.canonical_bytes() == bytes && sha256_hex(bytes) == sha)
            .unwrap_or(false),
        "m" => Commit::parse(bytes)
            .map(|commit| commit.canonical_bytes() == bytes && sha256_hex(bytes) == sha)
            .unwrap_or(false),
        _ => false,
    }
}

fn build_response(
    state: &mut StubState,
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> StubResponse {
    let path = target.split('?').next().unwrap_or(target);
    if let Some(index) = state
        .overrides
        .iter()
        .position(|item| item.method == method && path.starts_with(&item.path_prefix))
    {
        let item = state.overrides.remove(index).unwrap();
        return (item.status, item.headers, item.body);
    }
    if path == "/v1/health" {
        if method != "GET" {
            return error_resp(405, "method_not_allowed");
        }
        return json_resp(
            200,
            json!({
                "ok": true,
                "service": state.config.service.clone(),
                "protocol": state.config.protocol.clone(),
                "storage": state.config.storage.clone(),
            }),
        );
    }
    if path == "/v1/setup" {
        if method != "POST" {
            return error_resp(405, "method_not_allowed");
        }
        let provided = headers
            .get("x-setup-token")
            .map(String::as_str)
            .unwrap_or("");
        if provided != state.config.setup_token {
            return error_resp(403, "forbidden");
        }
        if state.config.initialized {
            return error_resp(409, "already_initialized");
        }
        state.config.initialized = true;
        return json_resp(
            200,
            json!({"connection_key": state.config.connection_key.clone()}),
        );
    }
    if path == "/v1/pairing-codes" {
        if method != "POST" {
            return error_resp(405, "method_not_allowed");
        }
        if !authorized(state, headers) {
            return error_resp(401, "unauthorized");
        }
        let now = state.config.now_ms;
        let active = state
            .codes
            .values()
            .filter(|entry| !entry.used && entry.expires_at_ms > now)
            .count();
        if active >= state.config.max_active_codes {
            let mut response = json_resp(
                429,
                json!({
                    "error": {
                        "code": "too_many_pairing_codes",
                        "message": "too many pairing codes",
                        "retry_after_ms": 45_000,
                    }
                }),
            );
            response
                .1
                .push(("Retry-After".to_string(), "45".to_string()));
            return response;
        }
        state.code_counter += 1;
        let code = format!("qp_{:048x}", state.code_counter);
        let expires_at_ms = now + 600_000;
        state.codes.insert(
            code.clone(),
            CodeState {
                expires_at_ms,
                used: false,
            },
        );
        return json_resp(
            201,
            json!({"code": code, "expires_at_ms": expires_at_ms}),
        );
    }
    if path == "/v1/pair" {
        if method != "POST" {
            return error_resp(405, "method_not_allowed");
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
            return error_resp(400, "invalid_request");
        };
        let Some(code) = value.get("code").and_then(|item| item.as_str()) else {
            return error_resp(401, "pair_invalid");
        };
        if !code.starts_with("qp_") || code.len() < 20 {
            return error_resp(401, "pair_invalid");
        }
        if state.config.pair_unavailable {
            return error_resp(503, "pair_unavailable");
        }
        let Some(entry) = state.codes.get_mut(code) else {
            return error_resp(401, "pair_invalid");
        };
        if entry.used {
            return error_resp(401, "pair_invalid");
        }
        if state.config.now_ms > entry.expires_at_ms {
            return error_resp(401, "pair_expired");
        }
        entry.used = true;
        return json_resp(
            200,
            json!({"connection_key": state.config.connection_key.clone()}),
        );
    }
    if path == "/v1/head" {
        if !authorized(state, headers) {
            return error_resp(401, "unauthorized");
        }
        if method == "GET" {
            return match &state.head {
                Some(head) => json_resp(
                    200,
                    json!({"head": head.clone(), "etag": head.head_id.clone()}),
                ),
                None => error_resp(404, "no_head"),
            };
        }
        if method == "PUT" {
            return handle_head_put(state, body);
        }
        return error_resp(405, "method_not_allowed");
    }
    if let Some(rest) = path.strip_prefix("/v1/objects/") {
        if !authorized(state, headers) {
            return error_resp(401, "unauthorized");
        }
        let mut segments = rest.split('/');
        let kind = segments.next().unwrap_or("");
        let sha = segments.next().unwrap_or("");
        if segments.next().is_some()
            || !matches!(kind, "o" | "c" | "i" | "t" | "m")
            || !is_valid_sha256_hex(sha)
        {
            return error_resp(400, "invalid_object_key");
        }
        let key = format!("{kind}/{sha}");
        return match method {
            "HEAD" => match state.objects.get(&key) {
                Some(_) => (
                    200,
                    vec![("ETag".to_string(), format!("\"{sha}\""))],
                    vec![],
                ),
                None => (404, vec![], vec![]),
            },
            "GET" => match state.objects.get(&key) {
                Some(bytes) => (
                    200,
                    vec![(
                        "Content-Type".to_string(),
                        "application/octet-stream".to_string(),
                    )],
                    bytes.clone(),
                ),
                None => error_resp(404, "not_found"),
            },
            "DELETE" => {
                state.objects.remove(&key);
                json_resp(200, json!({"ok": true}))
            }
            "PUT" => {
                if body.len() > 32 * 1024 * 1024 {
                    return error_resp(413, "too_large");
                }
                if !valid_object_envelope(kind, sha, body) {
                    return error_resp(422, "invalid_object");
                }
                if state.objects.contains_key(&key) {
                    return json_resp(200, json!({"ok": true, "etag": sha}));
                }
                if let Some(limit) = state.config.quota_limit_bytes {
                    let used: u64 = state
                        .objects
                        .values()
                        .map(|bytes| bytes.len() as u64)
                        .sum();
                    if used.saturating_add(body.len() as u64) > limit {
                        return error_resp(507, "quota_exceeded");
                    }
                }
                state.objects.insert(key, body.to_vec());
                json_resp(201, json!({"ok": true, "etag": sha}))
            }
            _ => error_resp(405, "method_not_allowed"),
        };
    }
    error_resp(404, "not_found")
}

fn handle_head_put(state: &mut StubState, body: &[u8]) -> StubResponse {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return error_resp(400, "invalid_request");
    };
    let Some(head_value) = value.get("head") else {
        return error_resp(422, "invalid_head");
    };
    let Ok(head) = serde_json::from_value::<Head>(head_value.clone()) else {
        return error_resp(422, "invalid_head");
    };
    if head.validate().is_err() {
        return error_resp(422, "invalid_head");
    }
    let has_expected = value
        .as_object()
        .map(|object| object.contains_key("expected_etag"))
        .unwrap_or(false);
    let expected_value = value.get("expected_etag");
    match &state.head {
        None => {
            let expected_not_null = expected_value.is_some_and(|item| !item.is_null());
            if !has_expected || expected_not_null || head.seq != 1 {
                return conflict_resp(None);
            }
        }
        Some(current) => {
            let expected_matches = expected_value
                .and_then(|item| item.as_str())
                .map(|token| token == current.head_id)
                .unwrap_or(false);
            if !has_expected || !expected_matches || head.seq != current.seq + 1 {
                return conflict_resp(Some(current.clone()));
            }
        }
    }
    let Some(commit_bytes) = state.objects.get(&format!("m/{}", head.commit)) else {
        return error_resp(422, "invalid_head");
    };
    let Ok(commit) = Commit::parse(commit_bytes) else {
        return error_resp(422, "invalid_head");
    };
    if commit.seq != head.seq {
        return error_resp(422, "invalid_head");
    }
    let Some(tree_bytes) = state.objects.get(&format!("t/{}", commit.tree)) else {
        return error_resp(422, "invalid_head");
    };
    if Tree::parse(tree_bytes).is_err() {
        return error_resp(422, "invalid_head");
    }
    if let Some(current) = &state.head {
        if !commit.parents.iter().any(|parent| parent == &current.commit) {
            return error_resp(409, "invalid_parent");
        }
    }
    let etag = head.head_id.clone();
    state.head = Some(head);
    json_resp(200, json!({"etag": etag}))
}

// ---------------------------------------------------------------- 1. 配置/健康/鉴权

#[test]
fn sync_selfhost_connection_health_and_auth() {
    let invalid = [
        ("ftp://sync.example.com", "qk_valid_key"),
        ("https://alice:secret@sync.example.com", "qk_valid_key"),
        ("https://sync.example.com?x=1", "qk_valid_key"),
        ("https://sync.example.com#frag", "qk_valid_key"),
        ("not a url", "qk_valid_key"),
        ("", "qk_valid_key"),
        ("https://sync.example.com", "   "),
        ("https://sync.example.com", "qk_bad key"),
    ];
    for (url, key) in invalid {
        let error = SelfHostedRemote::new(SelfHostConfig {
            url: url.to_string(),
            connection_key: key.to_string(),
        })
        .unwrap_err();
        assert!(
            matches!(error.kind, RemoteErrorKind::Config(_)),
            "{url} / {key} 应判为 Config：{error:?}"
        );
    }

    let remote = SelfHostedRemote::new(SelfHostConfig {
        url: " https://sync.example.com/preview/ ".to_string(),
        connection_key: " qk_example_key ".to_string(),
    })
    .unwrap();
    assert_eq!(remote.config().url, "https://sync.example.com/preview");
    assert_eq!(remote.config().connection_key, "qk_example_key");
    let sha = sha256_hex(b"hello");
    assert_eq!(
        remote.object_url(&ObjectKey::Blob(sha.clone())).unwrap(),
        format!("https://sync.example.com/preview/v1/objects/o/{sha}")
    );
    assert!(matches!(
        remote
            .object_url(&ObjectKey::Blob("bad".to_string()))
            .unwrap_err()
            .kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert!(!format!("{remote:?}").contains("qk_example_key"));
    assert!(!format!("{:?}", remote.config()).contains("qk_example_key"));
    let unvalidated = SelfHostConfig {
        url: "https://alice:url-secret@sync.example.com".to_string(),
        connection_key: "qk_unvalidated_secret".to_string(),
    };
    let rendered = format!("{unvalidated:?}");
    assert!(!rendered.contains("url-secret"));
    assert!(!rendered.contains("qk_unvalidated_secret"));

    let stub = Stub::start(StubConfig::default());
    let key = stub.connection_key();
    let remote = stub.remote();
    let health = selfhost_health(&stub.base_url()).unwrap();
    assert_eq!(
        health,
        fullfold_core::sync::HealthInfo {
            ok: true,
            service: "fullfold-cloud-sync".to_string(),
            protocol: SELFHOST_PROTOCOL.to_string(),
            storage: "do".to_string(),
        }
    );
    remote.test_connection().unwrap();

    let requests = stub.requests();
    let health_request = requests
        .iter()
        .find(|request| request.method == "GET" && request.target == "/v1/health")
        .expect("应请求 /v1/health");
    assert!(!health_request.headers.contains_key("authorization"));
    let head_request = requests
        .iter()
        .find(|request| request.method == "GET" && request.target == "/v1/head")
        .expect("应请求 /v1/head");
    assert_eq!(
        head_request.headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {key}").as_str())
    );

    // 错误连接密钥 → Auth + SelfHosted 人话。
    let wrong = stub.remote_with_key("qk_wrong_key_example");
    let error = wrong.test_connection().unwrap_err();
    assert_eq!(error.kind, RemoteErrorKind::Auth);
    assert_eq!(
        error.human_message_for(SyncBackend::SelfHosted),
        "连接密钥无效，请重新复制。"
    );

    // 协议/服务不匹配 → Protocol。
    stub.set_protocol("fullfold-sync/2");
    assert!(matches!(
        selfhost_health(&stub.base_url()).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert!(matches!(
        remote.test_connection().unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    stub.set_protocol(SELFHOST_PROTOCOL);
    stub.set_service("other-service");
    assert!(matches!(
        selfhost_health(&stub.base_url()).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert!(matches!(
        remote.test_connection().unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    stub.set_service("fullfold-cloud-sync");
    remote.test_connection().unwrap();

    // 网络不可达 → Network。
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = listener.local_addr().unwrap().to_string();
    drop(listener);
    let closed_base = format!("http://{closed_addr}");
    assert_eq!(
        selfhost_health(&closed_base).unwrap_err().kind,
        RemoteErrorKind::Network
    );
    let unreachable = SelfHostedRemote::with_agent(
        SelfHostConfig {
            url: closed_base,
            connection_key: key,
        },
        direct_agent(),
    )
    .unwrap();
    assert_eq!(
        unreachable.test_connection().unwrap_err().kind,
        RemoteErrorKind::Network
    );
}

// ---------------------------------------------------------------- 2. 头部 CAS

#[test]
fn sync_selfhost_head_cas_and_conflict() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote();
    assert_eq!(remote.get_head().unwrap(), None);
    remote.test_connection().unwrap();

    let tree = Tree::new(vec![]).unwrap();
    let tree_bytes = tree.canonical_bytes();
    remote
        .put_object(&ObjectKey::Tree(tree.sha()), &tree_bytes)
        .unwrap();

    let commit1 = Commit::new(1, tree.sha(), vec![], "alice-device", "Alice", 1_000, "first");
    remote
        .put_object(&ObjectKey::Commit(commit1.sha()), &commit1.canonical_bytes())
        .unwrap();
    let head1 = Head::new(1, commit1.sha(), "head-1", 1_000, "alice-device");

    let reference1 = remote.put_head(None, &head1).unwrap();
    assert_eq!(reference1.head, head1);
    assert_eq!(reference1.token.as_deref(), Some("head-1"));
    let fetched = remote.get_head().unwrap().expect("应有 head");
    assert_eq!(fetched.head, head1);
    assert_eq!(fetched.token.as_deref(), Some("head-1"));
    remote.test_connection().unwrap();

    // 已存在 head 时 expected=None 必须冲突，并带回当前 head 与 token。
    let error = remote.put_head(None, &head1).unwrap_err();
    match error.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => {
            assert_eq!(current.head, head1);
            assert_eq!(current.token.as_deref(), Some("head-1"));
        }
        other => panic!("期望带 current 的 Conflict，实际 {other:?}"),
    }

    let commit2 = Commit::new(
        2,
        tree.sha(),
        vec![commit1.sha()],
        "alice-device",
        "Alice",
        2_000,
        "second",
    );
    remote
        .put_object(&ObjectKey::Commit(commit2.sha()), &commit2.canonical_bytes())
        .unwrap();
    let head2 = Head::new(2, commit2.sha(), "head-2", 2_000, "alice-device");
    let reference2 = remote.put_head(Some(&reference1), &head2).unwrap();
    assert_eq!(reference2.token.as_deref(), Some("head-2"));

    let commit3 = Commit::new(
        3,
        tree.sha(),
        vec![commit2.sha()],
        "alice-device",
        "Alice",
        3_000,
        "third",
    );
    remote
        .put_object(&ObjectKey::Commit(commit3.sha()), &commit3.canonical_bytes())
        .unwrap();
    let head3 = Head::new(3, commit3.sha(), "head-3", 3_000, "alice-device");

    // 陈旧 expected token → Conflict，current 为最新 head 且 token=head_id。
    let error = remote.put_head(Some(&reference1), &head3).unwrap_err();
    match error.kind {
        RemoteErrorKind::Conflict {
            current: Some(current),
        } => {
            assert_eq!(current.head, head2);
            assert_eq!(current.token.as_deref(), Some("head-2"));
        }
        other => panic!("期望带 current 的 Conflict，实际 {other:?}"),
    }
    assert_eq!(stub.head().unwrap(), head2);

    // 未基于当前 head 分叉 → 409 invalid_parent → Protocol。
    let orphan = Commit::new(
        3,
        tree.sha(),
        vec![commit1.sha()],
        "alice-device",
        "Alice",
        3_100,
        "orphan",
    );
    remote
        .put_object(&ObjectKey::Commit(orphan.sha()), &orphan.canonical_bytes())
        .unwrap();
    let orphan_head = Head::new(3, orphan.sha(), "head-orphan", 3_100, "alice-device");
    let error = remote.put_head(Some(&reference2), &orphan_head).unwrap_err();
    assert!(matches!(error.kind, RemoteErrorKind::Protocol(_)));

    // 提交对象缺失 → 422 invalid_head → Protocol。
    let missing_head = Head::new(
        3,
        sha256_hex(b"missing-commit-object"),
        "head-missing",
        3_200,
        "alice-device",
    );
    let error = remote.put_head(Some(&reference2), &missing_head).unwrap_err();
    assert!(matches!(error.kind, RemoteErrorKind::Protocol(_)));
    assert_eq!(stub.head().unwrap(), head2);

    // HeadRef.token 缺省时回退 expected.head.head_id。
    let no_token = HeadRef {
        head: head2.clone(),
        token: None,
    };
    let reference3 = remote.put_head(Some(&no_token), &head3).unwrap();
    assert_eq!(reference3.head, head3);
    assert_eq!(reference3.token.as_deref(), Some("head-3"));
    assert_eq!(stub.head().unwrap(), head3);

    let put_bodies: Vec<serde_json::Value> = stub
        .requests()
        .into_iter()
        .filter(|request| request.method == "PUT" && request.target == "/v1/head")
        .map(|request| serde_json::from_slice(&request.body).expect("PUT /v1/head JSON"))
        .collect();
    assert_eq!(put_bodies.len(), 7, "七次 PUT /v1/head（含冲突与校验失败）");
    assert!(put_bodies[0]["expected_etag"].is_null());
    assert!(put_bodies[1]["expected_etag"].is_null());
    assert_eq!(put_bodies[2]["expected_etag"], "head-1");
    assert_eq!(put_bodies[3]["expected_etag"], "head-1");
    assert_eq!(put_bodies[4]["expected_etag"], "head-2");
    assert_eq!(put_bodies[5]["expected_etag"], "head-2");
    assert_eq!(put_bodies[6]["expected_etag"], "head-2");
}

// ---------------------------------------------------------------- 3. 对象与错误映射

#[test]
fn sync_selfhost_object_roundtrip_limits_and_errors() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote();

    // put/get/head/delete 往返。
    let payload = b"hello fullfold selfhost";
    let key = ObjectKey::Blob(sha256_hex(payload));
    assert!(!remote.object_exists(&key).unwrap());
    assert_eq!(remote.get_object(&key).unwrap(), None);
    remote.put_object(&key, payload).unwrap();
    assert!(remote.object_exists(&key).unwrap());
    assert_eq!(remote.get_object(&key).unwrap(), Some(payload.to_vec()));
    assert_eq!(
        stub.object(&key.relative_path()).as_deref(),
        Some(payload.as_slice())
    );
    remote.delete_object(&key).unwrap();
    assert!(!remote.object_exists(&key).unwrap());
    remote.delete_object(&key).unwrap();
    assert_eq!(remote.get_object(&key).unwrap(), None);

    // FileIndex（键为整文件 sha，规范字节哈希不同）。
    let whole_sha = sha256_hex(b"whole-file-vector");
    let chunks = vec![
        ChunkSpec {
            sha: sha256_hex(b"chunk-1"),
            size: CHUNK_SIZE_BYTES,
        },
        ChunkSpec {
            sha: sha256_hex(b"chunk-2"),
            size: CHUNK_SIZE_BYTES,
        },
        ChunkSpec {
            sha: sha256_hex(b"chunk-3"),
            size: CHUNK_SIZE_BYTES,
        },
        ChunkSpec {
            sha: sha256_hex(b"chunk-4"),
            size: CHUNK_SIZE_BYTES,
        },
        ChunkSpec {
            sha: sha256_hex(b"chunk-tail"),
            size: 10,
        },
    ];
    let total_size = CHUNK_SIZE_BYTES * 4 + 10;
    let index = FileIndex::new(whole_sha.clone(), total_size, chunks).unwrap();
    let index_key = ObjectKey::FileIndex(whole_sha.clone());
    let index_bytes = index.canonical_bytes();
    assert_ne!(sha256_hex(&index_bytes), whole_sha);
    remote.put_object(&index_key, &index_bytes).unwrap();
    assert_eq!(
        remote.get_object(&index_key).unwrap(),
        Some(index_bytes.clone())
    );

    // Tree 对象往返。
    let tree = Tree::new(vec![TreeEntry {
        path: "notes/一.md".to_string(),
        sha: whole_sha.clone(),
        size: 3,
        chunked: false,
    }])
    .unwrap();
    let tree_key = ObjectKey::Tree(tree.sha());
    remote
        .put_object(&tree_key, &tree.canonical_bytes())
        .unwrap();
    assert_eq!(
        remote.get_object(&tree_key).unwrap(),
        Some(tree.canonical_bytes())
    );

    // 篡改字节读取 → Protocol。
    stub.tamper_object(&key.relative_path(), b"tampered-bytes".to_vec());
    assert!(matches!(
        remote.get_object(&key).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));

    // 本地拒绝（非法键/内容不匹配/超限）不得发任何请求。
    let before = stub.requests().len();
    let bad_key = ObjectKey::Blob("not-a-sha".to_string());
    assert!(matches!(
        remote.put_object(&bad_key, b"x").unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert!(matches!(
        remote.get_object(&bad_key).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let wrong_key = ObjectKey::Blob(sha256_hex(b"expected"));
    assert!(matches!(
        remote.put_object(&wrong_key, b"actual").unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let big_blob = vec![0u8; CHUNK_THRESHOLD_BYTES as usize + 1];
    let big_blob_key = ObjectKey::Blob(sha256_hex(&big_blob));
    assert!(matches!(
        remote.put_object(&big_blob_key, &big_blob).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let empty_chunk = ObjectKey::Chunk(sha256_hex(b""));
    assert!(matches!(
        remote.put_object(&empty_chunk, b"").unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    let big_chunk = vec![0u8; CHUNK_SIZE_BYTES as usize + 1];
    let big_chunk_key = ObjectKey::Chunk(sha256_hex(&big_chunk));
    assert!(matches!(
        remote.put_object(&big_chunk_key, &big_chunk).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert_eq!(stub.requests().len(), before, "本地校验失败不得发请求");

    // 507 配额 → QuotaExceeded。
    stub.set_quota(Some(4));
    let quota_key = ObjectKey::Blob(sha256_hex(b"12345"));
    let error = remote.put_object(&quota_key, b"12345").unwrap_err();
    assert_eq!(error.kind, RemoteErrorKind::QuotaExceeded);
    assert!(!error.is_retryable());
    assert_eq!(
        error.human_message_for(SyncBackend::SelfHosted),
        "服务器存储空间不足，请清理后重试。"
    );
    stub.set_quota(None);

    // 429 Retry-After 秒。
    stub.push_override(
        "GET",
        "/v1/head",
        429,
        vec![("Retry-After", "12")],
        serde_json::to_vec(&json!({"error": {"code": "too_many_pairing_codes", "message": "too many"}}))
            .unwrap(),
    );
    let error = remote.get_head().unwrap_err();
    assert_eq!(
        error.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(12))
        }
    );
    assert!(error.is_retryable());

    // 429 优先 retry_after_ms（毫秒），其次 Retry-After 头。
    stub.push_override(
        "GET",
        "/v1/head",
        429,
        vec![("Retry-After", "9")],
        serde_json::to_vec(&json!({
            "error": {
                "code": "too_many_pairing_codes",
                "message": "too many",
                "retry_after_ms": 1500
            }
        }))
        .unwrap(),
    );
    let error = remote.get_head().unwrap_err();
    assert_eq!(
        error.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_millis(1500))
        }
    );

    // 429 Retry-After HTTP-date（过去时间按 0 秒处理）。
    stub.push_override(
        "GET",
        "/v1/head",
        429,
        vec![("Retry-After", "Wed, 21 Oct 2015 07:28:10 GMT")],
        serde_json::to_vec(&json!({"error": {"code": "rate_limited", "message": "x"}})).unwrap(),
    );
    let error = remote.get_head().unwrap_err();
    assert_eq!(
        error.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::ZERO)
        }
    );

    // 503 带 Retry-After → RateLimited；无头 → Server{503} 可重试。
    stub.push_override(
        "GET",
        "/v1/head",
        503,
        vec![("Retry-After", "7")],
        serde_json::to_vec(&json!({"error": {"code": "setup_disabled", "message": "setup disabled"}}))
            .unwrap(),
    );
    let error = remote.get_head().unwrap_err();
    assert_eq!(
        error.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(7))
        }
    );
    stub.push_override(
        "GET",
        "/v1/head",
        503,
        vec![],
        serde_json::to_vec(&json!({"error": {"code": "setup_disabled", "message": "setup disabled"}}))
            .unwrap(),
    );
    let error = remote.get_head().unwrap_err();
    assert_eq!(error.kind, RemoteErrorKind::Server { status: 503 });
    assert!(error.is_retryable());
    assert_eq!(
        error.human_message_for(SyncBackend::SelfHosted),
        "服务器暂时不可用（HTTP 503），请稍后重试。"
    );

    // 413 too_large → Protocol。
    let too_large_key = ObjectKey::Blob(sha256_hex(b"will-413"));
    stub.push_override(
        "PUT",
        "/v1/objects/o/",
        413,
        vec![],
        serde_json::to_vec(&json!({"error": {"code": "too_large", "message": "too large"}})).unwrap(),
    );
    let error = remote.put_object(&too_large_key, b"will-413").unwrap_err();
    assert!(matches!(error.kind, RemoteErrorKind::Protocol(_)));

    // 422 invalid_object（Tree 键哈希与字节一致但不是合法规范 Tree）→ Protocol。
    let garbage = b"not-a-canonical-tree";
    let garbage_key = ObjectKey::Tree(sha256_hex(garbage));
    let error = remote.put_object(&garbage_key, garbage).unwrap_err();
    assert!(matches!(error.kind, RemoteErrorKind::Protocol(_)));

    // 401 错误密钥覆盖 对象 HEAD/GET/PUT。
    let wrong = stub.remote_with_key("qk_wrong_key_example");
    let auth_key = ObjectKey::Blob(sha256_hex(b"auth-probe"));
    assert_eq!(
        wrong.object_exists(&auth_key).unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    assert_eq!(
        wrong.get_object(&auth_key).unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    assert_eq!(
        wrong.put_object(&auth_key, b"auth-probe").unwrap_err().kind,
        RemoteErrorKind::Auth
    );
}

// ---------------------------------------------------------------- 4. 配对/初始化/脱敏

#[test]
fn sync_selfhost_pairing_setup_and_redaction() {
    let mut config = StubConfig::default();
    config.initialized = false;
    config.now_ms = 1_700_000_000_000;
    let setup_token = config.setup_token.clone();
    let stub = Stub::start(config);
    let base = stub.base_url();

    // 错误部署令牌 → Permission；空令牌本地拒绝。
    let error = selfhost_setup(&base, "wrong-setup-token").unwrap_err();
    assert_eq!(error.kind, RemoteErrorKind::Permission);
    assert!(matches!(
        selfhost_setup(&base, "   ").unwrap_err().kind,
        RemoteErrorKind::Config(_)
    ));

    // 首次部署成功并返回 qk_；二次部署 409 already_initialized → Permission。
    let connection_key = selfhost_setup(&base, &setup_token).unwrap();
    assert_eq!(connection_key, stub.connection_key());
    let error = selfhost_setup(&base, &setup_token).unwrap_err();
    assert_eq!(error.kind, RemoteErrorKind::Permission);
    assert!(!error.is_retryable());

    let remote = stub.remote_with_key(&connection_key);
    let started = now_real_ms();
    let pairing = remote.create_pairing_code().unwrap();
    let finished = now_real_ms();
    assert!(pairing.code.starts_with("qp_"));
    assert_eq!(pairing.expires_at_ms, 1_700_000_600_000);
    assert!(pairing.created_ms >= started && pairing.created_ms <= finished);
    assert!(!format!("{pairing:?}").contains(&pairing.code));
    assert!(!format!("{remote:?}").contains(&connection_key));
    assert!(!format!("{:?}", remote.config()).contains(&connection_key));

    // 配对成功 → 返回同一 qk_；重放 → Auth。
    let paired = selfhost_pair(&base, &pairing.code).unwrap();
    assert_eq!(paired, connection_key);
    let replay = selfhost_pair(&base, &pairing.code).unwrap_err();
    assert_eq!(replay.kind, RemoteErrorKind::Auth);
    assert_eq!(
        replay.human_message_for(SyncBackend::SelfHosted),
        "连接密钥无效，请重新复制。"
    );
    let unknown = selfhost_pair(&base, "qp_unknown_code_000000000000").unwrap_err();
    assert_eq!(unknown.kind, RemoteErrorKind::Auth);
    assert!(matches!(
        selfhost_pair(&base, "").unwrap_err().kind,
        RemoteErrorKind::Config(_)
    ));

    // 过期配对码 → Permission + 过期人话。
    let expired_code = remote.create_pairing_code().unwrap();
    stub.set_now(expired_code.expires_at_ms + 1_000);
    let expired = selfhost_pair(&base, &expired_code.code).unwrap_err();
    assert_eq!(expired.kind, RemoteErrorKind::Permission);
    assert_eq!(
        expired.human_message_for(SyncBackend::SelfHosted),
        "配对码已过期，请在已连接的电脑上重新生成。"
    );

    // 活跃配对码达到上限 → 429 RateLimited（优先 retry_after_ms）。
    // 保持当前时钟在过期码之后：已过期未使用码不占活跃名额。
    let mut last_code = String::new();
    for _ in 0..8 {
        last_code = remote.create_pairing_code().unwrap().code;
    }
    let limited = remote.create_pairing_code().unwrap_err();
    assert_eq!(
        limited.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(45))
        }
    );
    assert_eq!(
        limited.human_message_for(SyncBackend::SelfHosted),
        "请求过于频繁，请稍后再试。"
    );

    // 503 pair_unavailable → Server{503} 且不消耗配对码；恢复后可配对成功。
    stub.set_pair_unavailable(true);
    let unavailable = selfhost_pair(&base, &last_code).unwrap_err();
    assert_eq!(unavailable.kind, RemoteErrorKind::Server { status: 503 });
    stub.set_pair_unavailable(false);
    assert_eq!(selfhost_pair(&base, &last_code).unwrap(), connection_key);

    // 401 错误密钥生成配对码 → Auth。
    let wrong = stub.remote_with_key("qk_wrong_key_example");
    assert_eq!(
        wrong.create_pairing_code().unwrap_err().kind,
        RemoteErrorKind::Auth
    );

    // Debug / 错误文案绝不泄露 connection_key / pairing code / setup token。
    let secret_errors = vec![
        selfhost_setup(&base, &setup_token).unwrap_err(),
        selfhost_setup(&base, "wrong-setup-token-value").unwrap_err(),
        selfhost_pair(&base, &pairing.code).unwrap_err(),
        selfhost_pair(&base, &expired_code.code).unwrap_err(),
        selfhost_pair(&base, "qp_unknown_code_000000000000").unwrap_err(),
        wrong.create_pairing_code().unwrap_err(),
        wrong.test_connection().unwrap_err(),
    ];
    for error in secret_errors {
        let rendered = format!(
            "{error:?} {} {}",
            error.human_message(),
            error.human_message_for(SyncBackend::SelfHosted)
        );
        assert!(!rendered.contains(&connection_key), "泄漏 connection_key：{rendered}");
        assert!(!rendered.contains(&pairing.code), "泄漏 pairing code：{rendered}");
        assert!(!rendered.contains(&expired_code.code), "泄漏 pairing code：{rendered}");
        assert!(!rendered.contains(&setup_token), "泄漏 setup token：{rendered}");
        assert!(!rendered.contains("wrong-setup-token-value"), "泄漏 setup token：{rendered}");
    }
}

// ---------------------------------------------------------------- 5. 引擎往返

fn capture_article(backend: &Fullfold, title: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: Some("摘要".to_string()),
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<html><body><h1>{title}</h1><p>正文</p></body></html>"),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
        }),
        ..Default::default()
    };
    let report = backend
        .save_capture(&payload, &mut |_| {})
        .expect("捕获文章");
    assert!(report.failed.is_empty(), "捕获失败：{:?}", report.failed);
    report.items[0].clone()
}

fn find_item_dirs(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".fullfold" || name == ".tuxia" || name == "cache" || name == "staging" {
            continue;
        }
        if path.join("item.json").is_file() {
            out.push(path.clone());
        }
        find_item_dirs(&path, out);
    }
}

fn item_dir(root: &Path, id: &str) -> PathBuf {
    let mut dirs = Vec::new();
    find_item_dirs(root, &mut dirs);
    for dir in dirs {
        if let Ok(value) = read_json(&dir.join("item.json"))
            && value.get("id").and_then(|item| item.as_str()) == Some(id)
        {
            return dir;
        }
    }
    panic!("找不到条目目录 {id}");
}

fn read_json(path: &Path) -> serde_json::Result<serde_json::Value> {
    serde_json::from_slice(&fs::read(path).expect("读取 JSON 文件"))
}

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn clone_library_shell(from: &Path, to: &Path) {
    fs::create_dir_all(to.join(".fullfold")).unwrap();
    fs::copy(
        from.join(".fullfold").join("library.json"),
        to.join(".fullfold").join("library.json"),
    )
    .unwrap();
}

fn edit_article(root: &Path, id: &str, text: &str, updated_at: &str, rev: u64) {
    let dir = item_dir(root, id);
    fs::write(dir.join("files/content.md"), text.as_bytes()).unwrap();
    let path = dir.join("item.json");
    let mut value = read_json(&path).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert("updated_at".into(), serde_json::json!(updated_at));
    object.insert("rev".into(), serde_json::json!(rev));
    object.insert(
        "sha256".into(),
        serde_json::json!(sha256_hex(text.as_bytes())),
    );
    object.insert("bytes".into(), serde_json::json!(text.len() as u64));
    write_json(&path, &value);
}

#[test]
fn sync_selfhost_engine_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    let config_a = tmp.path().join("config_a");
    let config_b = tmp.path().join("config_b");
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote();
    const NOW: i64 = 1_800_000_000_000;
    const BASE_TEXT: &str = "P1\n\nP2\n\nP3\n\nP4\n";
    const EDITED_TEXT: &str = "P1 changed\n\nP2\n\nP3\n\nP4\n";

    let id = {
        let backend = Fullfold::open(&root_a).unwrap();
        capture_article(&backend, "同步文章", BASE_TEXT)
    };
    let engine_a = SyncEngine::open(&root_a, &config_a, "A 的电脑").unwrap();
    engine_a
        .start_sync_scope(fullfold_core::sync::SyncScope::default())
        .unwrap();
    let out_a1 = engine_a.sync_once(&remote, NOW).unwrap();
    assert_eq!(out_a1.status, SyncOutcomeStatus::Uploaded { seq: 1 });
    assert_eq!(stub.head().unwrap().seq, 1);

    clone_library_shell(&root_a, &root_b);
    let engine_b = SyncEngine::open(&root_b, &config_b, "B 的电脑").unwrap();
    engine_b
        .start_sync_scope(fullfold_core::sync::SyncScope::default())
        .unwrap();
    let out_b1 = engine_b.sync_once(&remote, NOW + 100).unwrap();
    assert_eq!(out_b1.status, SyncOutcomeStatus::Downloaded { seq: 1 });
    {
        let backend_b = Fullfold::open(&root_b).unwrap();
        let page = backend_b
            .query(&Filter::default(), Sort::AddedDesc, 0, 20)
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, id);
        assert_eq!(page.items[0].title, "同步文章");
    }
    assert_eq!(
        fs::read(item_dir(&root_b, &id).join("files/content.md")).unwrap(),
        BASE_TEXT.as_bytes()
    );

    edit_article(&root_a, &id, EDITED_TEXT, "2027-01-15T07:50:00.000Z", 2);
    let out_a2 = engine_a.sync_once(&remote, NOW + 200).unwrap();
    assert_eq!(out_a2.status, SyncOutcomeStatus::Uploaded { seq: 2 });
    assert_eq!(stub.head().unwrap().seq, 2);

    let out_b2 = engine_b.sync_once(&remote, NOW + 300).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::Downloaded { seq: 2 });
    assert_eq!(
        fs::read(item_dir(&root_b, &id).join("files/content.md")).unwrap(),
        EDITED_TEXT.as_bytes()
    );

    let out_b3 = engine_b.sync_once(&remote, NOW + 400).unwrap();
    assert_eq!(out_b3.status, SyncOutcomeStatus::UpToDate);
    let out_a3 = engine_a.sync_once(&remote, NOW + 500).unwrap();
    assert_eq!(out_a3.status, SyncOutcomeStatus::UpToDate);
    // 证明客户端上传的树/提交/对象都通过了服务端契约校验（head CAS 与信封）。
    assert!(stub.head().unwrap().seq == 2);
    assert!(!stub.requests().is_empty());
}

// ---------------------------------------------------------------- 6. 回环直连

#[test]
fn sync_selfhost_loopback_default_agent_bypasses_process_proxy() {
    // 死代理环境变量 + 进程代理设为 System：默认构造对回环 stub 仍必须直连。
    // 本文件其余用例都使用显式直连 Agent，避免进程级 env/config 竞态。
    let stub = Stub::start(StubConfig::default());
    let base = stub.base_url();
    let remote_config = stub.config();
    const NAMES: [&str; 6] = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ];
    let originals: Vec<(&str, Option<OsString>)> = NAMES
        .iter()
        .map(|name| (*name, std::env::var_os(name)))
        .collect();
    let original_proxy = proxy_config();
    // SAFETY: 本测试独占进程级环境变量的写入窗口；同文件其余用例只连回环地址且
    // 使用显式直连 Agent，不读取系统代理配置。
    unsafe {
        for name in NAMES {
            std::env::set_var(name, "http://127.0.0.1:9");
        }
    }
    set_proxy_config(ProxyConfig::from_settings("system", ""));

    let remote = SelfHostedRemote::new(remote_config);
    let get_head = remote.as_ref().map(|remote| remote.get_head());
    let test_connection = remote.as_ref().map(|remote| remote.test_connection());
    let health = selfhost_health(&base);

    for (name, value) in originals {
        // SAFETY: 同上，恢复原环境变量。
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
    set_proxy_config(original_proxy);

    assert_eq!(get_head.unwrap().unwrap(), None);
    test_connection.unwrap().unwrap();
    assert!(health.unwrap().ok);
}

// ---------------------------------------------------------------- 只读连接探测

#[test]
fn sync_selfhost_readonly_probe_uses_only_get_requests() {
    let stub = Stub::start(StubConfig::default());
    let remote = stub.remote();
    remote.test_connection_readonly().unwrap();

    let requests = stub.requests();
    assert!(requests.iter().all(|r| r.method == "GET"));
    assert!(requests
        .iter()
        .any(|r| r.target == "/v1/health" && !r.headers.contains_key("authorization")));
    let expected_auth = format!("Bearer {}", stub.connection_key());
    assert!(requests.iter().any(|r| {
        r.target == "/v1/head"
            && r.headers.get("authorization").map(String::as_str) == Some(expected_auth.as_str())
    }));
    assert!(!requests
        .iter()
        .any(|r| matches!(r.method.as_str(), "PUT" | "POST" | "DELETE")));
    assert!(stub.head().is_none());

    // 原入口行为不变：同样只有 GET /v1/health 与 GET /v1/head。
    let before = requests.len();
    remote.test_connection().unwrap();
    let after = stub.requests();
    assert_eq!(after.len(), before * 2);
    assert!(after[before..].iter().all(|r| r.method == "GET"));
    assert!(after[before..].iter().any(|r| r.target == "/v1/health"));
    assert!(after[before..].iter().any(|r| r.target == "/v1/head"));
}
