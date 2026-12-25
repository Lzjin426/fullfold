//! 自部署云同步服务端的最小 loopback HTTP stub（对齐 `services/cloud-sync-worker/shared/protocol.json`）。
//!
//! 仅监听 `127.0.0.1` 临时端口，覆盖 health / setup / pair / pairing-codes / head CAS /
//! objects；所有密钥均为测试内占位值，不访问外网。

#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fullfold_core::sync::{
    is_valid_sha256_hex, sha256_hex, Commit, FileIndex, Head, Tree, CHUNK_SIZE_BYTES,
    SELFHOST_PROTOCOL,
};
use serde_json::json;

/// Stub 行为配置。
#[derive(Clone)]
pub struct StubConfig {
    pub setup_token: String,
    pub connection_key: String,
    pub initialized: bool,
    pub now_ms: i64,
    pub max_active_codes: usize,
    pub pair_unavailable: bool,
    pub setup_disabled: bool,
    /// 为 true 时 `/v1/setup` 接受任意非空部署令牌（一键部署测试的随机 SETUP_TOKEN 用）。
    pub accept_any_setup_token: bool,
    pub quota_limit_bytes: Option<u64>,
    /// 让 `/v1/head` 延迟响应（模拟长同步占住串行 lane，验证控制类任务不排队）。
    pub head_delay_ms: u64,
    pub service: String,
    pub protocol: String,
    pub storage: String,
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
            setup_disabled: false,
            accept_any_setup_token: false,
            quota_limit_bytes: None,
            head_delay_ms: 0,
            service: "fullfold-cloud-sync".to_string(),
            protocol: SELFHOST_PROTOCOL.to_string(),
            storage: "do".to_string(),
        }
    }
}

struct Override {
    method: String,
    path_prefix: String,
    status: u16,
    headers: Vec<(String, String)>,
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
    setup_tokens: Vec<String>,
    overrides: VecDeque<Override>,
}

/// 运行中的 loopback stub；Drop 时停止监听线程。
pub struct Stub {
    addr: String,
    state: Arc<Mutex<StubState>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

type StubResponse = (u16, Vec<(String, String)>, Vec<u8>);

impl Stub {
    /// 启动 stub（`initialized` 等行为由 `config` 决定）。
    pub fn start(config: StubConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定 loopback");
        listener.set_nonblocking(true).expect("非阻塞监听");
        let addr = listener.local_addr().expect("本地地址").to_string();
        let state = Arc::new(Mutex::new(StubState {
            config,
            head: None,
            objects: BTreeMap::new(),
            codes: BTreeMap::new(),
            code_counter: 0,
            setup_tokens: Vec::new(),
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

    /// `http://127.0.0.1:<port>` 根地址。
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// 当前允许的连接密钥。
    pub fn connection_key(&self) -> String {
        self.state.lock().unwrap().config.connection_key.clone()
    }

    pub fn set_now(&self, now_ms: i64) {
        self.state.lock().unwrap().config.now_ms = now_ms;
    }

    pub fn set_initialized(&self, value: bool) {
        self.state.lock().unwrap().config.initialized = value;
    }

    pub fn set_pair_unavailable(&self, value: bool) {
        self.state.lock().unwrap().config.pair_unavailable = value;
    }

    pub fn set_setup_disabled(&self, value: bool) {
        self.state.lock().unwrap().config.setup_disabled = value;
    }

    /// 接受任意非空部署令牌（一键部署测试用；默认关闭以保留旧严格校验）。
    pub fn set_accept_any_setup_token(&self, value: bool) {
        self.state.lock().unwrap().config.accept_any_setup_token = value;
    }

    /// 收到的 `/v1/setup` 部署令牌（仅测试内存核对，不落盘/不打印）。
    pub fn setup_tokens(&self) -> Vec<String> {
        self.state.lock().unwrap().setup_tokens.clone()
    }

    /// `/v1/setup` 调用次数。
    pub fn setup_count(&self) -> usize {
        self.state.lock().unwrap().setup_tokens.len()
    }

    pub fn set_protocol(&self, protocol: &str) {
        self.state.lock().unwrap().config.protocol = protocol.to_string();
    }

    pub fn set_service(&self, service: &str) {
        self.state.lock().unwrap().config.service = service.to_string();
    }

    pub fn set_quota(&self, limit: Option<u64>) {
        self.state.lock().unwrap().config.quota_limit_bytes = limit;
    }

    /// 让 `/v1/head` 延迟指定毫秒响应。
    pub fn set_head_delay_ms(&self, delay_ms: u64) {
        self.state.lock().unwrap().config.head_delay_ms = delay_ms;
    }

    /// 当前远端头部。
    pub fn head(&self) -> Option<Head> {
        self.state.lock().unwrap().head.clone()
    }

    /// 已存储对象是否存在（相对键 `o/<sha>` 等）。
    pub fn has_object(&self, relative: &str) -> bool {
        self.state.lock().unwrap().objects.contains_key(relative)
    }

    /// 读取已存储对象字节（相对键 `o/<sha>` 等）。
    pub fn object(&self, relative: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().objects.get(relative).cloned()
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

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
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
    let head_delay_ms = state.lock().unwrap().config.head_delay_ms;
    if head_delay_ms > 0 && target.starts_with("/v1/head") {
        thread::sleep(Duration::from_millis(head_delay_ms));
    }

    let (status, extra_headers, response_body) = {
        let mut guard = state.lock().unwrap();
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
    json_resp(status, json!({"error": {"code": code, "message": code}}))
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
        state.setup_tokens.push(provided.to_string());
        if state.config.accept_any_setup_token {
            if provided.trim().is_empty() {
                return error_resp(403, "forbidden");
            }
        } else if provided != state.config.setup_token {
            return error_resp(403, "forbidden");
        }
        if state.config.setup_disabled {
            return error_resp(503, "setup_disabled");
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
