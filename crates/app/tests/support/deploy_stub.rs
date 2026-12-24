//! 一键自部署测试用 Cloudflare 控制面 loopback stub（仅测试；不访问外网/真实账号）。
//!
//! 覆盖令牌校验、账号、workers.dev 子域、D1 创建/迁移、R2 桶与 Worker 上传；Worker 数据面
//! 由 `selfhost_stub` 承担（子域响应里的 `url` 指向它）。支持一次性故障注入与确定性
//! `hold`（用于在请求在飞时注入 Pause/Cancel）。

#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum R2Mode {
    Available,
    CreateForbidden,
}

#[derive(Clone)]
pub struct StubConfig {
    pub api_token: String,
    pub accounts: Vec<(String, String)>,
    pub subdomain: Option<String>,
    pub d1_databases: Vec<(String, String)>,
    pub r2_buckets: Vec<String>,
    pub r2_mode: R2Mode,
    /// 子域响应中的 Worker 根地址；None 时指向本 stub 自身。
    pub worker_base_url: Option<String>,
    /// 上传响应是否直接声明 workers_dev 已启用（默认 false 以走启用端点）。
    pub upload_workers_dev: bool,
}

impl Default for StubConfig {
    fn default() -> Self {
        Self {
            api_token: "cf-token-example-not-real-0123456789abcdef".to_string(),
            accounts: vec![("acc-example-01".to_string(), "Example Account".to_string())],
            subdomain: None,
            d1_databases: Vec::new(),
            r2_buckets: Vec::new(),
            r2_mode: R2Mode::Available,
            worker_base_url: None,
            upload_workers_dev: false,
        }
    }
}

enum FaultKind {
    Respond { status: u16, body: Vec<u8> },
    Drop,
}

struct Fault {
    method: String,
    path_prefix: String,
    kind: FaultKind,
}

#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

struct StubState {
    config: StubConfig,
    public_base: String,
    requests: Vec<RecordedRequest>,
    faults: VecDeque<Fault>,
    subdomain: Option<String>,
    d1_databases: Vec<(String, String)>,
    d1_next: u32,
    r2_buckets: Vec<String>,
    upload_count: u32,
    upload_metadata: Vec<Value>,
    uploaded_setup_token: Option<String>,
}

type StubResponse = (u16, Vec<(String, String)>, Vec<u8>);

#[derive(Default)]
struct HoldState {
    armed: Option<(String, String)>,
    arrived: bool,
    released: bool,
}

struct HoldGate {
    state: Mutex<HoldState>,
    cv: Condvar,
}

impl HoldGate {
    fn new() -> Self {
        Self {
            state: Mutex::new(HoldState::default()),
            cv: Condvar::new(),
        }
    }
}

pub struct Stub {
    addr: String,
    state: Arc<Mutex<StubState>>,
    hold: Arc<HoldGate>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Stub {
    pub fn start(config: StubConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let public_base = format!("http://{addr}");
        let state = Arc::new(Mutex::new(StubState {
            subdomain: config.subdomain.clone(),
            d1_databases: config.d1_databases.clone(),
            r2_buckets: config.r2_buckets.clone(),
            config,
            public_base,
            requests: Vec::new(),
            faults: VecDeque::new(),
            d1_next: 0,
            upload_count: 0,
            upload_metadata: Vec::new(),
            uploaded_setup_token: None,
        }));
        let hold = Arc::new(HoldGate::new());
        let stop = Arc::new(AtomicBool::new(false));
        let join = {
            let state = state.clone();
            let hold = hold.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let state = state.clone();
                            let hold = hold.clone();
                            thread::spawn(move || handle_connection(stream, &state, &hold));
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
            hold,
            stop,
            join: Some(join),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }

    pub fn cf_requests(&self) -> Vec<RecordedRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.path.starts_with("/client/v4/"))
            .collect()
    }

    pub fn upload_count(&self) -> u32 {
        self.state.lock().unwrap().upload_count
    }

    pub fn upload_metadata(&self) -> Vec<Value> {
        self.state.lock().unwrap().upload_metadata.clone()
    }

    pub fn uploaded_setup_token(&self) -> Option<String> {
        self.state.lock().unwrap().uploaded_setup_token.clone()
    }

    pub fn r2_bucket_count(&self) -> usize {
        self.state.lock().unwrap().r2_buckets.len()
    }

    pub fn d1_count(&self) -> usize {
        self.state.lock().unwrap().d1_databases.len()
    }

    pub fn push_fault(&self, method: &str, path_prefix: &str, status: u16, body: Value) {
        self.state.lock().unwrap().faults.push_back(Fault {
            method: method.to_string(),
            path_prefix: path_prefix.to_string(),
            kind: FaultKind::Respond {
                status,
                body: serde_json::to_vec(&body).unwrap(),
            },
        });
    }

    pub fn push_drop_fault(&self, method: &str, path_prefix: &str) {
        self.state.lock().unwrap().faults.push_back(Fault {
            method: method.to_string(),
            path_prefix: path_prefix.to_string(),
            kind: FaultKind::Drop,
        });
    }

    /// 在下一个匹配请求响应前按住它，直到 [`Stub::release_hold`]。
    pub fn hold_next(&self, method: &str, path_prefix: &str) {
        let mut guard = self.hold.state.lock().unwrap();
        guard.armed = Some((method.to_string(), path_prefix.to_string()));
        guard.arrived = false;
        guard.released = false;
    }

    pub fn wait_held(&self, timeout: Duration) -> bool {
        let mut guard = self.hold.state.lock().unwrap();
        let deadline = Instant::now() + timeout;
        while !guard.arrived {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, _) = self.hold.cv.wait_timeout(guard, remaining).unwrap();
            guard = next;
        }
        true
    }

    pub fn release_hold(&self) {
        let mut guard = self.hold.state.lock().unwrap();
        guard.released = true;
        self.hold.cv.notify_all();
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.release_hold();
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
    if needle.is_empty() {
        return Some(0);
    }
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

fn maybe_hold(hold: &HoldGate, method: &str, path: &str) {
    let mut guard = hold.state.lock().unwrap();
    let matches = guard
        .armed
        .as_ref()
        .is_some_and(|(m, prefix)| m == method && path.starts_with(prefix.as_str()));
    if !matches {
        return;
    }
    guard.armed = None;
    guard.arrived = true;
    hold.cv.notify_all();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !guard.released {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (next, _) = hold.cv.wait_timeout(guard, remaining).unwrap();
        guard = next;
    }
    guard.arrived = false;
    guard.released = false;
}

fn handle_connection(
    mut stream: TcpStream,
    state: &Arc<Mutex<StubState>>,
    hold: &Arc<HoldGate>,
) {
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
    let path = target.split('?').next().unwrap_or(&target).to_string();

    maybe_hold(hold, &method, &path);

    let action = {
        let mut guard = state.lock().unwrap();
        guard.requests.push(RecordedRequest {
            method: method.clone(),
            path: path.clone(),
            headers: headers.clone(),
            body: body.clone(),
        });
        if let Some(index) = guard
            .faults
            .iter()
            .position(|fault| fault.method == method && path.starts_with(&fault.path_prefix))
        {
            let fault = guard.faults.remove(index).unwrap();
            match fault.kind {
                FaultKind::Drop => None,
                FaultKind::Respond {
                    status,
                    body: fault_body,
                } => Some((
                    status,
                    vec![(
                        "Content-Type".to_string(),
                        "application/json; charset=utf-8".to_string(),
                    )],
                    fault_body,
                )),
            }
        } else {
            Some(build_response(&mut guard, &method, &path, &headers, &body))
        }
    };
    let Some((status, extra_headers, response_body)) = action else {
        return;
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
        308 => "Permanent Redirect",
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
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
        _ => "Status",
    }
}

fn json_resp(status: u16, value: Value) -> StubResponse {
    (
        status,
        vec![(
            "Content-Type".to_string(),
            "application/json; charset=utf-8".to_string(),
        )],
        serde_json::to_vec(&value).expect("序列化 stub 响应"),
    )
}

fn cf_ok(result: Value) -> StubResponse {
    json_resp(
        200,
        json!({"success": true, "errors": [], "messages": [], "result": result}),
    )
}

fn cf_list(result: Value) -> StubResponse {
    json_resp(
        200,
        json!({
            "success": true,
            "errors": [],
            "messages": [],
            "result": result,
            "result_info": {"page": 1, "per_page": 50, "total_pages": 1},
        }),
    )
}

fn cf_err(status: u16, code: u32, message: &str) -> StubResponse {
    json_resp(
        status,
        json!({
            "success": false,
            "errors": [{"code": code, "message": message}],
            "messages": [],
            "result": null,
        }),
    )
}

struct MultipartPart {
    name: String,
    body: Vec<u8>,
}

fn parse_multipart(content_type: &str, body: &[u8]) -> Vec<MultipartPart> {
    let Some(boundary) = content_type.split("boundary=").nth(1) else {
        return Vec::new();
    };
    let boundary = boundary.trim().trim_matches('"').to_string();
    let marker = format!("--{boundary}");
    let end_marker = format!("\r\n--{boundary}");
    let mut parts = Vec::new();
    let Some(mut start) = find_subslice(body, format!("{marker}\r\n").as_bytes()) else {
        return parts;
    };
    loop {
        let after = start + marker.len() + 2;
        let Some(header_rel) = find_subslice(&body[after..], b"\r\n\r\n") else {
            break;
        };
        let header_text = String::from_utf8_lossy(&body[after..after + header_rel]).to_string();
        let data_start = after + header_rel + 4;
        let Some(end_rel) = find_subslice(&body[data_start..], end_marker.as_bytes()) else {
            break;
        };
        let data_end = data_start + end_rel;
        let mut name = String::new();
        for line in header_text.split("\r\n") {
            let Some((header, value)) = line.split_once(':') else {
                continue;
            };
            if header.trim().eq_ignore_ascii_case("content-disposition") {
                if let Some(pos) = value.find("name=\"") {
                    let rest = &value[pos + 6..];
                    if let Some(end) = rest.find('"') {
                        name = rest[..end].to_string();
                    }
                }
            }
        }
        parts.push(MultipartPart {
            name,
            body: body[data_start..data_end].to_vec(),
        });
        let next_boundary = data_end + 2;
        if body[next_boundary..].starts_with(format!("{marker}--").as_bytes()) {
            break;
        }
        start = next_boundary;
    }
    parts
}

fn build_response(
    state: &mut StubState,
    method: &str,
    path: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> StubResponse {
    if !path.starts_with("/client/v4/") {
        return cf_err(404, 7003, "Could not route to requested resource");
    }
    let expected_auth = format!("Bearer {}", state.config.api_token);
    let provided_auth = headers.get("authorization").cloned().unwrap_or_default();
    if provided_auth != expected_auth {
        let echo = provided_auth.strip_prefix("Bearer ").unwrap_or(&provided_auth);
        return cf_err(401, 1000, &format!("Invalid API Token: {echo}"));
    }
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    match (method, segments.as_slice()) {
        ("GET", ["client", "v4", "user", "tokens", "verify"]) => {
            cf_ok(json!({"id": "token-example", "status": "active"}))
        }
        ("GET", ["client", "v4", "accounts"]) => {
            let items: Vec<Value> = state
                .config
                .accounts
                .iter()
                .map(|(id, name)| json!({"id": id, "name": name}))
                .collect();
            cf_list(Value::Array(items))
        }
        (_, ["client", "v4", "accounts", account_id, rest @ ..]) => {
            if !state.config.accounts.iter().any(|(id, _)| id == account_id) {
                return cf_err(404, 10000, "account not found");
            }
            let worker_base = state
                .config
                .worker_base_url
                .clone()
                .unwrap_or_else(|| state.public_base.clone());
            match (method, rest) {
                ("GET", ["workers", "subdomain"]) => match &state.subdomain {
                    Some(subdomain) => cf_ok(json!({
                        "subdomain": subdomain,
                        "url": worker_base,
                    })),
                    None => cf_err(404, 10007, "workers.dev subdomain not registered"),
                },
                ("POST", ["workers", "subdomain"]) => {
                    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                    let subdomain = value
                        .get("subdomain")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if subdomain.is_empty() {
                        return cf_err(400, 10021, "invalid subdomain");
                    }
                    state.subdomain = Some(subdomain.clone());
                    cf_ok(json!({
                        "subdomain": subdomain,
                        "url": worker_base,
                    }))
                }
                ("GET", ["d1", "database"]) => {
                    let items: Vec<Value> = state
                        .d1_databases
                        .iter()
                        .map(|(uuid, name)| json!({"uuid": uuid, "name": name}))
                        .collect();
                    cf_list(Value::Array(items))
                }
                ("POST", ["d1", "database"]) => {
                    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                    let name = value
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if name.is_empty() {
                        return cf_err(400, 10004, "invalid database name");
                    }
                    state.d1_next += 1;
                    let uuid = format!("d1-uuid-example-{:04}", state.d1_next);
                    state.d1_databases.push((uuid.clone(), name.clone()));
                    cf_ok(json!({"uuid": uuid, "name": name}))
                }
                ("POST", ["d1", "database", uuid, "query"]) => {
                    if !state.d1_databases.iter().any(|(id, _)| id == uuid) {
                        return cf_err(404, 10000, "database not found");
                    }
                    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                    let sql = value.get("sql").and_then(Value::as_str).unwrap_or("");
                    if sql.trim().is_empty() {
                        return cf_err(400, 7400, "invalid sql");
                    }
                    cf_ok(json!([{"results": [], "success": true, "meta": {}}]))
                }
                ("GET", ["r2", "buckets"]) => {
                    let items: Vec<Value> = state
                        .r2_buckets
                        .iter()
                        .map(|name| json!({"name": name}))
                        .collect();
                    cf_list(json!({"buckets": items}))
                }
                ("POST", ["r2", "buckets"]) => match state.config.r2_mode {
                    R2Mode::CreateForbidden => {
                        cf_err(403, 10042, "R2 is not enabled for this account")
                    }
                    R2Mode::Available => {
                        let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                        let name = value
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if name.is_empty() {
                            return cf_err(400, 10004, "invalid bucket name");
                        }
                        if state.r2_buckets.iter().any(|existing| existing == &name) {
                            return cf_err(409, 10004, "bucket already exists");
                        }
                        state.r2_buckets.push(name.clone());
                        cf_ok(json!({"name": name}))
                    }
                },
                ("PUT", ["workers", "scripts", _name]) => {
                    let content_type = headers.get("content-type").cloned().unwrap_or_default();
                    let parts = parse_multipart(&content_type, body);
                    let metadata: Value = parts
                        .iter()
                        .find(|part| part.name == "metadata")
                        .and_then(|part| serde_json::from_slice(&part.body).ok())
                        .unwrap_or(Value::Null);
                    let setup_token = metadata
                        .get("bindings")
                        .and_then(Value::as_array)
                        .and_then(|bindings| {
                            bindings.iter().find(|binding| {
                                binding.get("name").and_then(Value::as_str)
                                    == Some("SETUP_TOKEN")
                            })
                        })
                        .and_then(|binding| binding.get("text"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    state.upload_count += 1;
                    state.upload_metadata.push(metadata);
                    if let Some(token) = setup_token {
                        state.uploaded_setup_token = Some(token);
                    }
                    cf_ok(json!({
                        "id": _name,
                        "etag": "etag-example",
                        "workers_dev": state.config.upload_workers_dev,
                    }))
                }
                ("POST", ["workers", "scripts", _name, "subdomain"]) => {
                    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                    if value.get("enabled").and_then(Value::as_bool) != Some(true) {
                        return cf_err(400, 10034, "enabled must be true");
                    }
                    cf_ok(json!({
                        "enabled": true,
                        "previews_enabled": value
                            .get("previews_enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    }))
                }
                _ => cf_err(404, 7003, "Could not route to requested resource"),
            }
        }
        _ => cf_err(404, 7003, "Could not route to requested resource"),
    }
}
