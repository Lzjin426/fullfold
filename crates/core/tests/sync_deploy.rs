//! M4b2b-core 集成回归：Cloudflare 一键自部署客户端（API 编排、内嵌 Worker
//! 模块上传、检查点续跑、暂停/取消与错误脱敏）。
//!
//! 全部用例只连 `127.0.0.1` 临时端口的本地 stub，不使用真实 Cloudflare 账号、
//! 令牌或域名；stub 同时扮演 Cloudflare 控制面（`/client/v4/...`）与部署后的
//! Worker 数据面（`/v1/health`、`/v1/setup`、`/v1/head`）。

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fullfold_core::sync::{
    cloudflare_deploy, cloudflare_deploy_resumable, embedded_worker_modules, generate_setup_token,
    CloudflareDeployConfig, DeployCheckpoint, DeployControl, DeployErrorKind, DeployOptions,
    DeployOutcome, DeployProgress, DeployStep, CLOUDFLARE_API_BASE,
    DEFAULT_COMPATIBILITY_DATE, DEFAULT_D1_NAME, DEFAULT_QUOTA_DO_BYTES, DEFAULT_QUOTA_R2_BYTES,
    DEFAULT_R2_BUCKET_NAME, DEFAULT_WORKER_NAME, DEFAULT_WORKER_SUBDOMAIN_PREFIX,
};
use serde_json::{json, Value};

const API_TOKEN: &str = "cf-token-example-not-real-0123456789abcdef";
const SETUP_TOKEN: &str = "setup-token-example-not-real-0123456789abcdef0123456789";
const CONNECTION_KEY: &str = "qk_example_not_real_0123456789abcdef0123456789abcdef";

// ---------------------------------------------------------------- loopback stub

#[derive(Clone, Copy, PartialEq, Eq)]
enum R2Mode {
    Available,
    ListForbidden,
    CreateForbidden,
    CreateServerError,
}

#[derive(Clone)]
struct StubConfig {
    api_token: String,
    setup_token: String,
    connection_key: String,
    accounts: Vec<(String, String)>,
    subdomain: Option<String>,
    d1_databases: Vec<(String, String)>,
    r2_buckets: Vec<String>,
    r2_mode: R2Mode,
    /// true 时 GET r2/buckets 返回旧式数组 result；默认返回真实 v4 的 result.buckets。
    r2_list_as_array: bool,
    health_ok: bool,
    service: String,
    protocol: String,
    storage: String,
    setup_initialized: bool,
    upload_workers_dev: bool,
    /// true 时首次携带 migrations 的 Worker 上传返回真实 CF 的 HTTP 412 / 10079，
    /// 用于回归「已存在的远端拒绝 migrations 时去迁移重试一次」。
    script_migrations_already_applied_once: bool,
}

impl Default for StubConfig {
    fn default() -> Self {
        Self {
            api_token: API_TOKEN.to_string(),
            setup_token: SETUP_TOKEN.to_string(),
            connection_key: CONNECTION_KEY.to_string(),
            accounts: vec![("acc-example-01".to_string(), "Example Account".to_string())],
            subdomain: None,
            d1_databases: Vec::new(),
            r2_buckets: Vec::new(),
            r2_mode: R2Mode::Available,
            r2_list_as_array: false,
            health_ok: true,
            service: "fullfold-cloud-sync".to_string(),
            protocol: "fullfold-sync/1".to_string(),
            storage: "do".to_string(),
            setup_initialized: false,
            upload_workers_dev: false,
            script_migrations_already_applied_once: false,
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
struct RecordedRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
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
    worker_uploaded: bool,
    worker_enabled: bool,
    setup_count: u32,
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
            worker_uploaded: false,
            worker_enabled: false,
            setup_count: 0,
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

    fn state(&self) -> MutexGuard<'_, StubState> {
        self.state.lock().unwrap()
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state().requests.clone()
    }

    fn cf_requests(&self) -> Vec<RecordedRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.path.starts_with("/client/v4/"))
            .collect()
    }

    fn worker_requests(&self) -> Vec<RecordedRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.path.starts_with("/v1/"))
            .collect()
    }

    /// 注入一次性的错误响应（按方法与路径前缀匹配，命中后消费）。
    fn push_fault(&self, method: &str, path_prefix: &str, status: u16, body: Value) {
        self.state().faults.push_back(Fault {
            method: method.to_string(),
            path_prefix: path_prefix.to_string(),
            kind: FaultKind::Respond {
                status,
                body: serde_json::to_vec(&body).unwrap(),
            },
        });
    }

    /// 注入一次性的原始非 JSON 响应体（模拟 Cloudflare 边缘传播期的 HTML 404/408）。
    fn push_raw_fault(&self, method: &str, path_prefix: &str, status: u16, body: &[u8]) {
        self.state().faults.push_back(Fault {
            method: method.to_string(),
            path_prefix: path_prefix.to_string(),
            kind: FaultKind::Respond {
                status,
                body: body.to_vec(),
            },
        });
    }

    /// 注入一次性的断连（接受连接后立刻关闭，不写响应）。
    fn push_drop_fault(&self, method: &str, path_prefix: &str) {
        self.state().faults.push_back(Fault {
            method: method.to_string(),
            path_prefix: path_prefix.to_string(),
            kind: FaultKind::Drop,
        });
    }

    fn setup_count(&self) -> u32 {
        self.state().setup_count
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
    if needle.is_empty() {
        return Some(0);
    }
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
    let path = target.split('?').next().unwrap_or(&target).to_string();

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
        // 断连故障：直接关闭连接，不写任何响应头。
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
        412 => "Precondition Failed",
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

fn worker_error(status: u16, code: &str) -> StubResponse {
    json_resp(
        status,
        json!({"error": {"code": code, "message": code}}),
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

fn parse_json_body(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

fn build_response(
    state: &mut StubState,
    method: &str,
    path: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> StubResponse {
    // ---- Worker 数据面（部署后可访问的 /v1/*）
    if path == "/v1/health" {
        if method != "GET" {
            return worker_error(405, "method_not_allowed");
        }
        if !state.config.health_ok {
            return worker_error(503, "storage_error");
        }
        return json_resp(
            200,
            json!({
                "ok": true,
                "service": state.config.service,
                "protocol": state.config.protocol,
                "storage": state.config.storage,
            }),
        );
    }
    if path == "/v1/setup" {
        if method != "POST" {
            return worker_error(405, "method_not_allowed");
        }
        state.setup_count += 1;
        let provided = headers
            .get("x-setup-token")
            .map(String::as_str)
            .unwrap_or("");
        if provided != state.config.setup_token {
            return worker_error(403, "forbidden");
        }
        if state.config.setup_initialized {
            return worker_error(409, "already_initialized");
        }
        state.config.setup_initialized = true;
        return json_resp(
            200,
            json!({"connection_key": state.config.connection_key}),
        );
    }
    if path == "/v1/head" {
        if method != "GET" {
            return worker_error(405, "method_not_allowed");
        }
        let expected = format!("Bearer {}", state.config.connection_key);
        if headers.get("authorization").map(String::as_str) != Some(expected.as_str()) {
            return worker_error(401, "unauthorized");
        }
        // 新部署固定没有 head：test_connection 允许 404 no_head。
        return worker_error(404, "no_head");
    }
    if path.starts_with("/v1/") {
        return worker_error(404, "not_found");
    }

    // ---- Cloudflare 控制面（/client/v4/*）
    if !path.starts_with("/client/v4/") {
        return worker_error(404, "not_found");
    }
    let expected_auth = format!("Bearer {}", state.config.api_token);
    let provided_auth = headers.get("authorization").cloned().unwrap_or_default();
    if provided_auth != expected_auth {
        let echo = provided_auth
            .strip_prefix("Bearer ")
            .unwrap_or(&provided_auth);
        // 故意把收到的令牌回显进错误消息：验证客户端绝不转发原始错误消息。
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
            match (method, rest) {
                ("GET", ["workers", "subdomain"]) => match &state.subdomain {
                    Some(subdomain) => cf_ok(json!({
                        "subdomain": subdomain,
                        "url": state.public_base,
                    })),
                    None => cf_err(404, 10007, "workers.dev subdomain not registered"),
                },
                ("POST", ["workers", "subdomain"]) => {
                    let payload = parse_json_body(body);
                    let subdomain = payload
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
                        "url": state.public_base,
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
                    let payload = parse_json_body(body);
                    let name = payload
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
                    let payload = parse_json_body(body);
                    let sql = payload.get("sql").and_then(Value::as_str).unwrap_or("");
                    if sql.trim().is_empty() {
                        return cf_err(400, 7400, "invalid sql");
                    }
                    cf_ok(json!([{"results": [], "success": true, "meta": {}}]))
                }
                ("GET", ["r2", "buckets"]) => {
                    if state.config.r2_mode == R2Mode::ListForbidden {
                        return cf_err(403, 10042, "R2 is not enabled for this account");
                    }
                    let items: Vec<Value> = state
                        .r2_buckets
                        .iter()
                        .map(|name| json!({"name": name}))
                        .collect();
                    if state.config.r2_list_as_array {
                        cf_list(Value::Array(items))
                    } else {
                        // 真实 Cloudflare v4 形状：result: { buckets: [...] }。
                        cf_list(json!({"buckets": items}))
                    }
                }
                ("POST", ["r2", "buckets"]) => match state.config.r2_mode {
                    R2Mode::ListForbidden | R2Mode::CreateForbidden => {
                        cf_err(403, 10042, "R2 is not enabled for this account")
                    }
                    R2Mode::CreateServerError => cf_err(502, 10013, "r2 create failed"),
                    R2Mode::Available => {
                        let payload = parse_json_body(body);
                        let name = payload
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
                    let has_migrations = body
                        .windows(b"\"migrations\":".len())
                        .any(|window| window == b"\"migrations\":");
                    if state.config.script_migrations_already_applied_once && has_migrations {
                        state.config.script_migrations_already_applied_once = false;
                        // 真实 CF 文案不含 already/exists/duplicate/applied 等匹配词，
                        // 只能凭错误码 10079 判定为「迁移已应用」。
                        return cf_err(
                            412,
                            10079,
                            "Migrations cannot be applied to an existing script",
                        );
                    }
                    state.worker_uploaded = true;
                    cf_ok(json!({
                        "id": _name,
                        "etag": "etag-example",
                        "workers_dev": state.config.upload_workers_dev,
                    }))
                }
                ("POST", ["workers", "scripts", _name, "subdomain"]) => {
                    let payload = parse_json_body(body);
                    if payload.get("enabled").and_then(Value::as_bool) != Some(true) {
                        return cf_err(400, 10034, "enabled must be true");
                    }
                    state.worker_enabled = true;
                    cf_ok(json!({
                        "enabled": true,
                        "previews_enabled": payload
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

// ---------------------------------------------------------------- helpers

fn deploy_config(stub: &Stub, enable_r2: bool) -> CloudflareDeployConfig {
    CloudflareDeployConfig {
        api_base: stub.base_url(),
        api_token: API_TOKEN.to_string(),
        worker_name: DEFAULT_WORKER_NAME.to_string(),
        d1_name: DEFAULT_D1_NAME.to_string(),
        r2_bucket_name: DEFAULT_R2_BUCKET_NAME.to_string(),
        compatibility_date: DEFAULT_COMPATIBILITY_DATE.to_string(),
        enable_r2,
    }
}

fn deploy_options(previous: Option<DeployCheckpoint>) -> DeployOptions {
    DeployOptions {
        previous,
        setup_token: SETUP_TOKEN.to_string(),
        now_ms: 1_760_000_000_000,
    }
}

fn deploy_with_progress(
    config: &CloudflareDeployConfig,
    options: &DeployOptions,
    control: &DeployControl,
) -> (Result<DeployOutcome, fullfold_core::sync::DeployFailure>, Vec<DeployProgress>) {
    let mut progress = Vec::new();
    let result = cloudflare_deploy_resumable(config, options, control, &mut |event| {
        progress.push(event);
    });
    (result, progress)
}

fn method_paths(requests: &[RecordedRequest]) -> Vec<(String, String)> {
    requests
        .iter()
        .map(|request| (request.method.clone(), request.path.clone()))
        .collect()
}

fn count_requests(requests: &[RecordedRequest], method: &str, path: &str) -> usize {
    requests
        .iter()
        .filter(|request| request.method == method && request.path == path)
        .count()
}

#[derive(Debug, Clone)]
struct MultipartPart {
    name: String,
    disposition: String,
    filename: Option<String>,
    content_type: String,
    body: Vec<u8>,
}

fn parse_multipart(content_type: &str, body: &[u8]) -> Vec<MultipartPart> {
    let boundary = content_type
        .split("boundary=")
        .nth(1)
        .expect("multipart 缺少 boundary")
        .trim()
        .trim_matches('"')
        .to_string();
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
        let mut disposition = String::new();
        let mut filename = None;
        let mut part_type = String::new();
        for line in header_text.split("\r\n") {
            let Some((header, value)) = line.split_once(':') else {
                continue;
            };
            let header = header.trim().to_ascii_lowercase();
            let value = value.trim();
            if header == "content-disposition" {
                disposition = value.to_string();
                if let Some(pos) = value.find("name=\"") {
                    let rest = &value[pos + 6..];
                    if let Some(end) = rest.find('"') {
                        name = rest[..end].to_string();
                    }
                }
                if let Some(pos) = value.find("filename=\"") {
                    let rest = &value[pos + 10..];
                    if let Some(end) = rest.find('"') {
                        filename = Some(rest[..end].to_string());
                    }
                }
            } else if header == "content-type" {
                part_type = value.to_string();
            }
        }
        parts.push(MultipartPart {
            name,
            disposition,
            filename,
            content_type: part_type,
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

fn find_script_put(requests: &[RecordedRequest]) -> Vec<&RecordedRequest> {
    requests
        .iter()
        .filter(|request| {
            request.method == "PUT"
                && request.path
                    == format!(
                        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"
                    )
        })
        .collect()
}

fn script_metadata(request: &RecordedRequest) -> (Value, Vec<MultipartPart>) {
    let content_type = request
        .headers
        .get("content-type")
        .expect("上传请求缺少 Content-Type");
    assert!(
        content_type.starts_with("multipart/form-data; boundary="),
        "Content-Type 应为 multipart：{content_type}"
    );
    let parts = parse_multipart(content_type, &request.body);
    let metadata_part = parts
        .iter()
        .find(|part| part.name == "metadata")
        .expect("缺少 metadata part");
    let metadata: Value = serde_json::from_slice(&metadata_part.body).expect("metadata 不是 JSON");
    (metadata, parts)
}

fn binding<'a>(metadata: &'a Value, name: &str) -> Option<&'a Value> {
    metadata
        .get("bindings")?
        .as_array()?
        .iter()
        .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
}

const PROTOCOL_IMPORT_LINE: &str =
    "import protocol from \"../shared/protocol.json\" with { type: \"json\" };";

/// 校验上传的 `src/constants.js`：仅把协议导入行替换为内联 JSON 字面量，
/// 且字面量与内嵌 `shared/protocol.json` 语义一致。
fn assert_constants_inlined(uploaded: &[u8], source: &[u8], protocol: &[u8]) {
    let uploaded_text = std::str::from_utf8(uploaded).expect("constants 上传内容应为 UTF-8");
    let source_text = std::str::from_utf8(source).expect("constants 源码应为 UTF-8");
    assert!(
        source_text.contains(PROTOCOL_IMPORT_LINE),
        "仓库 src/constants.js 应包含 protocol.json 导入行"
    );
    assert!(
        uploaded_text.contains("const protocol = "),
        "上传的 constants.js 应包含内联协议字面量"
    );
    assert!(
        !uploaded_text.contains(PROTOCOL_IMPORT_LINE) && !uploaded_text.contains("with { type: \"json\" }"),
        "上传的 constants.js 不得残留 protocol.json JSON 导入"
    );
    let start = uploaded_text.find("const protocol = ").unwrap() + "const protocol = ".len();
    let end = uploaded_text[start..]
        .find(";\n")
        .expect("内联字面量应以分号结尾")
        + start;
    let inline_literal = &uploaded_text[start..end];
    let inline_value: Value = serde_json::from_str(inline_literal).expect("内联字面量应为合法 JSON");
    let protocol_value: Value = serde_json::from_slice(protocol).expect("protocol.json 应合法");
    assert_eq!(
        inline_value, protocol_value,
        "内联协议 JSON 必须与内嵌 shared/protocol.json 一致"
    );
    let expected = source_text.replacen(
        PROTOCOL_IMPORT_LINE,
        &format!("const protocol = {inline_literal};"),
        1,
    );
    assert_eq!(
        uploaded_text, expected,
        "上传的 constants.js 应只替换协议导入行，其余源码保持不变"
    );
}

fn assert_no_secrets(rendered: &str, extra_secrets: &[&str]) {
    for secret in [
        API_TOKEN,
        SETUP_TOKEN,
        CONNECTION_KEY,
        "cf-wrong-token-example-0000",
        "example-server-setup-token-other",
    ] {
        assert!(
            !rendered.contains(secret),
            "敏感值泄漏（{secret}）：{rendered}"
        );
    }
    for secret in extra_secrets {
        if !secret.is_empty() {
            assert!(!rendered.contains(secret), "敏感值泄漏（{secret}）：{rendered}");
        }
    }
}

// ---------------------------------------------------------------- 1. 全流程（DO 模式）

#[test]
fn sync_deploy_full_flow_do_mode() {
    let stub = Stub::start(StubConfig::default());
    let config = deploy_config(&stub, false);
    let options = deploy_options(None);
    let control = DeployControl::new();

    // 默认配置常量对齐。
    let defaults = CloudflareDeployConfig::default();
    assert_eq!(defaults.api_base, CLOUDFLARE_API_BASE);
    assert_eq!(defaults.worker_name, DEFAULT_WORKER_NAME);
    assert_eq!(defaults.d1_name, DEFAULT_D1_NAME);
    assert_eq!(defaults.r2_bucket_name, DEFAULT_R2_BUCKET_NAME);
    assert_eq!(defaults.compatibility_date, DEFAULT_COMPATIBILITY_DATE);
    assert!(defaults.enable_r2);
    assert_eq!(DEFAULT_QUOTA_DO_BYTES, "4294967296");
    assert_eq!(DEFAULT_QUOTA_R2_BYTES, "9663676416");

    let mut progress = Vec::new();
    let outcome = cloudflare_deploy(&config, &options, &control, &mut |event| {
        progress.push(event);
    })
    .expect("DO 模式部署应成功");

    assert_eq!(outcome.storage, "do");
    assert_eq!(outcome.worker_url, stub.base_url());
    assert_eq!(outcome.connection_key, CONNECTION_KEY);
    let checkpoint = &outcome.checkpoint;
    assert_eq!(checkpoint.v, 1);
    assert_eq!(checkpoint.account_id.as_deref(), Some("acc-example-01"));
    assert_eq!(checkpoint.account_name.as_deref(), Some("Example Account"));
    let subdomain = checkpoint.subdomain.clone().expect("应生成子域");
    assert!(subdomain.starts_with(&format!("{DEFAULT_WORKER_SUBDOMAIN_PREFIX}-")));
    let suffix = &subdomain[DEFAULT_WORKER_SUBDOMAIN_PREFIX.len() + 1..];
    assert_eq!(suffix.len(), 8);
    assert!(suffix.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(checkpoint.worker_uploaded);
    assert!(checkpoint.worker_subdomain_enabled);
    assert!(checkpoint.d1_migrated);
    assert!(checkpoint.setup_done);
    assert!(checkpoint.r2_bucket.is_none());
    assert!(!checkpoint.r2_fallback);
    assert_eq!(checkpoint.worker_url.as_deref(), Some(stub.base_url().as_str()));
    assert_eq!(checkpoint.updated_ms, options.now_ms);
    let d1_uuid = checkpoint.d1_database_id.clone().expect("应创建 D1");

    // 阶段顺序：Verify → Provision → Connect。
    assert_eq!(progress.first().map(|event| event.step), Some(DeployStep::Verify));
    assert_eq!(progress.last().map(|event| event.step), Some(DeployStep::Connect));
    let mut last_rank = 0u8;
    for event in &progress {
        let rank = event.step as u8;
        assert!(rank >= last_rank, "阶段倒退：{event:?}");
        last_rank = rank;
        assert_no_secrets(&event.detail, &[]);
    }
    assert!(progress.iter().any(|event| event.step == DeployStep::Provision));

    // API 调用顺序（Cloudflare 控制面）。
    let cf = stub.cf_requests();
    let mut expected: Vec<(String, String)> = vec![
        ("GET".into(), "/client/v4/user/tokens/verify".into()),
        ("GET".into(), "/client/v4/accounts".into()),
        (
            "GET".into(),
            "/client/v4/accounts/acc-example-01/workers/subdomain".into(),
        ),
        (
            "POST".into(),
            "/client/v4/accounts/acc-example-01/workers/subdomain".into(),
        ),
        (
            "GET".into(),
            "/client/v4/accounts/acc-example-01/d1/database".into(),
        ),
        (
            "POST".into(),
            "/client/v4/accounts/acc-example-01/d1/database".into(),
        ),
    ];
    for _ in 0..4 {
        expected.push((
            "POST".into(),
            format!("/client/v4/accounts/acc-example-01/d1/database/{d1_uuid}/query"),
        ));
    }
    expected.push((
        "PUT".into(),
        format!("/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"),
    ));
    expected.push((
        "POST".into(),
        format!(
            "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}/subdomain"
        ),
    ));
    assert_eq!(method_paths(&cf), expected);
    // R2 禁用时不应触达任何 R2 端点。
    assert!(!cf.iter().any(|request| request.path.contains("/r2/")));

    // Worker 数据面调用顺序：健康 → setup → test_connection（health + head）。
    let worker = stub.worker_requests();
    assert_eq!(
        method_paths(&worker),
        vec![
            ("GET".to_string(), "/v1/health".to_string()),
            ("POST".to_string(), "/v1/setup".to_string()),
            ("GET".to_string(), "/v1/health".to_string()),
            ("GET".to_string(), "/v1/head".to_string()),
        ]
    );

    // 鉴权头。
    for request in &cf {
        assert_eq!(
            request.headers.get("authorization").map(String::as_str),
            Some(format!("Bearer {API_TOKEN}").as_str()),
            "控制面请求必须携带 API Token：{:?}",
            request.path
        );
    }
    let setup_req = worker
        .iter()
        .find(|request| request.path == "/v1/setup")
        .unwrap();
    assert_eq!(
        setup_req.headers.get("x-setup-token").map(String::as_str),
        Some(SETUP_TOKEN)
    );
    let head_req = worker
        .iter()
        .find(|request| request.path == "/v1/head")
        .unwrap();
    assert_eq!(
        head_req.headers.get("authorization").map(String::as_str),
        Some(format!("Bearer {CONNECTION_KEY}").as_str())
    );
    let create_subdomain = cf
        .iter()
        .find(|request| {
            request.method == "POST"
                && request.path == "/client/v4/accounts/acc-example-01/workers/subdomain"
        })
        .unwrap();
    let proposed: Value = serde_json::from_slice(&create_subdomain.body).unwrap();
    assert_eq!(
        proposed.get("subdomain").and_then(Value::as_str),
        Some(subdomain.as_str())
    );

    // D1 创建与迁移语句。
    let create_d1 = cf
        .iter()
        .find(|request| {
            request.method == "POST" && request.path == "/client/v4/accounts/acc-example-01/d1/database"
        })
        .unwrap();
    let d1_body: Value = serde_json::from_slice(&create_d1.body).unwrap();
    assert_eq!(
        d1_body.get("name").and_then(Value::as_str),
        Some(DEFAULT_D1_NAME)
    );
    let query_bodies: Vec<String> = cf
        .iter()
        .filter(|request| request.path.ends_with("/query"))
        .map(|request| {
            let value: Value = serde_json::from_slice(&request.body).unwrap();
            value.get("sql").and_then(Value::as_str).unwrap().to_string()
        })
        .collect();
    assert_eq!(query_bodies.len(), 4);
    assert!(query_bodies[0].contains("CREATE TABLE IF NOT EXISTS libraries"));
    assert!(query_bodies[1].contains("CREATE INDEX IF NOT EXISTS idx_libraries_account"));
    assert!(query_bodies[2].contains("CREATE TABLE IF NOT EXISTS commit_history"));
    assert!(query_bodies[3].contains("CREATE INDEX IF NOT EXISTS idx_commit_history_commit"));
    for sql in &query_bodies {
        assert!(!sql.contains("--"), "迁移语句不应残留 SQL 注释：{sql}");
    }

    // multipart metadata 与模块清单。
    let puts = find_script_put(&cf);
    assert_eq!(puts.len(), 1);
    let (metadata, parts) = script_metadata(puts[0]);
    assert_eq!(
        metadata.get("main_module").and_then(Value::as_str),
        Some("src/index.js")
    );
    assert_eq!(
        metadata.get("compatibility_date").and_then(Value::as_str),
        Some(DEFAULT_COMPATIBILITY_DATE)
    );
    assert_eq!(metadata.get("workers_dev").and_then(Value::as_bool), Some(true));
    let migrations = metadata
        .get("migrations")
        .expect("首次上传应携带 migrations");
    assert!(
        migrations.is_object(),
        "migrations 必须是单步对象（数组会被真实 API 400/10021 拒绝）：{migrations}"
    );
    assert_eq!(
        migrations,
        &json!({
            "new_tag": "v1",
            "new_sqlite_classes": ["LibraryDO", "AccountDO", "BlobsDO"]
        })
    );
    let d1_binding = binding(&metadata, "DB").expect("缺少 D1 绑定");
    assert_eq!(d1_binding.get("type").and_then(Value::as_str), Some("d1"));
    assert_eq!(d1_binding.get("id").and_then(Value::as_str), Some(d1_uuid.as_str()));
    for (name, class_name) in [
        ("LIBRARY", "LibraryDO"),
        ("ACCOUNT", "AccountDO"),
        ("BLOBS", "BlobsDO"),
    ] {
        let binding = binding(&metadata, name).expect("缺少 DO 绑定");
        assert_eq!(
            binding.get("type").and_then(Value::as_str),
            Some("durable_object_namespace")
        );
        assert_eq!(
            binding.get("class_name").and_then(Value::as_str),
            Some(class_name)
        );
    }
    assert_eq!(
        binding(&metadata, "QUOTA_DO_BYTES")
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str),
        Some(DEFAULT_QUOTA_DO_BYTES)
    );
    assert_eq!(
        binding(&metadata, "QUOTA_R2_BYTES")
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str),
        Some(DEFAULT_QUOTA_R2_BYTES)
    );
    assert!(binding(&metadata, "R2_BUCKET").is_none(), "DO 模式不应携带 R2 绑定");
    let secret = binding(&metadata, "SETUP_TOKEN").expect("缺少 SETUP_TOKEN 绑定");
    assert_eq!(secret.get("type").and_then(Value::as_str), Some("secret_text"));
    assert_eq!(secret.get("text").and_then(Value::as_str), Some(SETUP_TOKEN));

    // multipart 元数据 part 不带 filename；模块 part 一律带 filename="<模块路径>"。
    let metadata_part = parts
        .iter()
        .find(|part| part.name == "metadata")
        .expect("缺少 metadata part");
    assert!(
        metadata_part.filename.is_none(),
        "metadata part 不得带 filename：{}",
        metadata_part.disposition
    );
    assert!(!metadata_part.disposition.contains("filename"));
    let module_parts: BTreeSet<String> = parts
        .iter()
        .filter(|part| part.name != "metadata")
        .map(|part| part.name.clone())
        .collect();
    let embedded = embedded_worker_modules();
    let embedded_names: BTreeSet<String> = embedded
        .iter()
        .filter(|(name, _, _)| *name != "shared/protocol.json")
        .map(|(name, _, _)| (*name).to_string())
        .collect();
    assert_eq!(module_parts, embedded_names);
    assert!(
        !module_parts.contains("shared/protocol.json"),
        "shared/protocol.json 不得作为独立模块上传"
    );
    for part in parts.iter().filter(|part| part.name != "metadata") {
        assert_eq!(
            part.filename.as_deref(),
            Some(part.name.as_str()),
            "模块 part 必须带 filename 且等于模块路径：{}",
            part.disposition
        );
        assert!(part
            .disposition
            .contains(&format!("filename=\"{}\"", part.name)));
        assert_eq!(
            part.content_type, "application/javascript+module",
            "模块 {} 的 Content-Type 不符",
            part.name
        );
    }
    for (name, content_type, bytes) in &embedded {
        if *name == "shared/protocol.json" {
            continue;
        }
        let part = parts
            .iter()
            .find(|part| part.name == *name)
            .expect("缺少内嵌模块 part");
        assert_eq!(&part.content_type, content_type, "模块 {name} 的 Content-Type 不符");
        if *name == "src/constants.js" {
            let protocol_bytes = embedded
                .iter()
                .find(|(module, _, _)| *module == "shared/protocol.json")
                .expect("缺少内嵌 shared/protocol.json")
                .2;
            assert_constants_inlined(&part.body, *bytes, protocol_bytes);
        } else {
            assert_eq!(part.body.as_slice(), *bytes, "模块 {name} 字节不一致");
        }
    }
    assert_eq!(
        parts
            .iter()
            .find(|part| part.name == "src/index.js")
            .unwrap()
            .filename
            .as_deref(),
        Some("src/index.js")
    );

    // 启用 workers.dev 的请求体。
    let enable = cf
        .iter()
        .find(|request| {
            request.method == "POST"
                && request.path
                    == format!(
                        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}/subdomain"
                    )
        })
        .unwrap();
    let enable_body: Value = serde_json::from_slice(&enable.body).unwrap();
    assert_eq!(enable_body.get("enabled").and_then(Value::as_bool), Some(true));
    assert_eq!(
        enable_body.get("previews_enabled").and_then(Value::as_bool),
        Some(false)
    );

    // 检查点/结果/配置/选项 Debug 全部脱敏。
    let checkpoint_json = serde_json::to_string(&outcome.checkpoint).unwrap();
    assert_no_secrets(&checkpoint_json, &[]);
    assert_no_secrets(&format!("{:?}", outcome), &[]);
    assert_no_secrets(&format!("{:?}", config), &[]);
    assert_no_secrets(&format!("{:?}", options), &[]);
    assert_no_secrets(&format!("{:?}", progress), &[]);
    assert_eq!(stub.setup_count(), 1);
}

// ---------------------------------------------------------------- 2. R2 可用与回落

#[test]
fn sync_deploy_r2_available_and_fallback() {
    // A. R2 可用：创建并通过 R2 绑定。
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let options = deploy_options(None);
    let control = DeployControl::new();
    let (result, _progress) = deploy_with_progress(&config, &options, &control);
    let outcome = result.expect("R2 可用时部署应成功");
    assert_eq!(outcome.storage, "r2");
    assert_eq!(
        outcome.checkpoint.r2_bucket.as_deref(),
        Some(DEFAULT_R2_BUCKET_NAME)
    );
    assert!(!outcome.checkpoint.r2_fallback);
    let cf = stub.cf_requests();
    assert_eq!(
        count_requests(
            &cf,
            "GET",
            "/client/v4/accounts/acc-example-01/r2/buckets"
        ),
        1
    );
    assert_eq!(
        count_requests(
            &cf,
            "POST",
            "/client/v4/accounts/acc-example-01/r2/buckets"
        ),
        1
    );
    let puts = find_script_put(&cf);
    let (metadata, _parts) = script_metadata(puts[0]);
    let r2_binding = binding(&metadata, "R2_BUCKET").expect("R2 模式应有 R2 绑定");
    assert_eq!(r2_binding.get("type").and_then(Value::as_str), Some("r2_bucket"));
    assert_eq!(
        r2_binding.get("bucket_name").and_then(Value::as_str),
        Some(DEFAULT_R2_BUCKET_NAME)
    );
    assert_eq!(
        binding(&metadata, "QUOTA_R2_BYTES")
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str),
        Some(DEFAULT_QUOTA_R2_BYTES)
    );

    // B. R2 创建 403 → 回落 DO 且仍成功。
    let mut stub_config = StubConfig::default();
    stub_config.r2_mode = R2Mode::CreateForbidden;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let outcome = result.expect("R2 创建失败应回落 DO 并成功");
    assert_eq!(outcome.storage, "do");
    assert!(outcome.checkpoint.r2_fallback);
    assert!(outcome.checkpoint.r2_bucket.is_none());
    assert!(progress.iter().any(|event| event.detail.contains("Blobs DO")));
    let cf = stub.cf_requests();
    assert_eq!(
        count_requests(
            &cf,
            "POST",
            "/client/v4/accounts/acc-example-01/r2/buckets"
        ),
        1
    );
    let puts = find_script_put(&cf);
    let (metadata, _) = script_metadata(puts[0]);
    assert!(binding(&metadata, "R2_BUCKET").is_none());

    // C. R2 列表 403 → 回落 DO；不尝试创建。
    let mut stub_config = StubConfig::default();
    stub_config.r2_mode = R2Mode::ListForbidden;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let outcome = result.expect("R2 列表失败应回落 DO 并成功");
    assert_eq!(outcome.storage, "do");
    assert!(outcome.checkpoint.r2_fallback);
    assert!(progress.iter().any(|event| event.detail.contains("Blobs DO")));
    assert_eq!(
        count_requests(
            &stub.cf_requests(),
            "POST",
            "/client/v4/accounts/acc-example-01/r2/buckets"
        ),
        0
    );

    // D. R2 创建 5xx → 回落 DO。
    let mut stub_config = StubConfig::default();
    stub_config.r2_mode = R2Mode::CreateServerError;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let outcome = cloudflare_deploy(
        &config,
        &options,
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect("R2 5xx 应回落 DO 并成功");
    assert_eq!(outcome.storage, "do");
    assert!(outcome.checkpoint.r2_fallback);

    // E. 桶已存在（同名复用）→ 不再 POST 创建。
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    stub_config.r2_buckets = vec![DEFAULT_R2_BUCKET_NAME.to_string()];
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let outcome = cloudflare_deploy(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect("复用已有 R2 桶应成功");
    assert_eq!(outcome.storage, "r2");
    assert_eq!(
        outcome.checkpoint.r2_bucket.as_deref(),
        Some(DEFAULT_R2_BUCKET_NAME)
    );
    assert_eq!(
        count_requests(
            &stub.cf_requests(),
            "POST",
            "/client/v4/accounts/acc-example-01/r2/buckets"
        ),
        0
    );
}

// ---------------------------------------------------------------- 3. 幂等续跑

#[test]
fn sync_deploy_resume_after_worker_upload_is_idempotent() {
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let options = deploy_options(None);
    let enable_path = format!(
        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}/subdomain"
    );
    // 在 Worker 上传成功后、启用 workers.dev 时注入一次 500。
    stub.push_fault(
        "POST",
        &enable_path,
        500,
        json!({"success": false, "errors": [{"code": 10013, "message": "internal error"}]}),
    );
    let (result, _) = deploy_with_progress(&config, &options, &DeployControl::new());
    let failure = result.expect_err("首次部署应在启用子域时失败");
    assert_eq!(
        failure.error.kind,
        DeployErrorKind::Api {
            status: 500,
            code: Some(10013)
        }
    );
    assert!(failure.error.retryable());
    let first = &failure.checkpoint;
    assert_eq!(first.v, 1);
    assert_eq!(first.account_id.as_deref(), Some("acc-example-01"));
    assert!(first.subdomain.is_some());
    assert!(first.d1_migrated);
    assert!(first.d1_database_id.is_some());
    assert!(first.worker_uploaded);
    assert!(!first.worker_subdomain_enabled);
    assert!(!first.setup_done);
    assert_eq!(first.r2_bucket.as_deref(), Some(DEFAULT_R2_BUCKET_NAME));
    assert!(!first.r2_fallback);
    assert_no_secrets(&serde_json::to_string(first).unwrap(), &[]);
    assert_eq!(stub.setup_count(), 0);
    let d1_uuid = first.d1_database_id.clone().unwrap();

    let after_first = stub.cf_requests();
    assert_eq!(
        count_requests(&after_first, "GET", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1
    );
    assert_eq!(
        count_requests(&after_first, "POST", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1
    );
    assert_eq!(
        count_requests(&after_first, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1
    );
    assert_eq!(
        count_requests(&after_first, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1
    );
    assert_eq!(
        count_requests(
            &after_first,
            "POST",
            &format!("/client/v4/accounts/acc-example-01/d1/database/{d1_uuid}/query")
        ),
        4
    );
    assert_eq!(find_script_put(&after_first).len(), 1);

    // 续跑：不重复创建 D1/R2、不重复迁移、复用子域、重传 Worker 时不带迁移。
    let resume_options = deploy_options(Some(failure.checkpoint.clone()));
    let (resumed, resume_progress) = deploy_with_progress(&config, &resume_options, &DeployControl::new());
    let outcome = resumed.expect("续跑应成功");
    assert_eq!(outcome.storage, "r2");
    assert!(outcome.checkpoint.setup_done);
    assert_eq!(
        outcome.checkpoint.d1_database_id.as_deref(),
        Some(d1_uuid.as_str())
    );
    assert!(resume_progress.iter().any(|event| event.detail.contains("复用已有 workers.dev 子域")));
    assert!(resume_progress.iter().any(|event| event.detail.contains("复用已有 D1 数据库")));
    assert!(resume_progress.iter().any(|event| event.detail.contains("跳过已完成的 D1 初始化迁移")));

    let all = stub.cf_requests();
    assert_eq!(
        count_requests(&all, "GET", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1,
        "续跑不得重新查询子域"
    );
    assert_eq!(
        count_requests(&all, "POST", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1,
        "续跑不得重新创建子域"
    );
    assert_eq!(
        count_requests(&all, "GET", "/client/v4/user/tokens/verify"),
        1,
        "已有账号时续跑跳过令牌校验"
    );
    assert_eq!(
        count_requests(&all, "GET", "/client/v4/accounts"),
        1
    );
    assert_eq!(
        count_requests(&all, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1,
        "不得重复创建 D1"
    );
    assert_eq!(
        count_requests(
            &all,
            "POST",
            &format!("/client/v4/accounts/acc-example-01/d1/database/{d1_uuid}/query")
        ),
        4,
        "不得重复执行迁移"
    );
    assert_eq!(
        count_requests(&all, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1,
        "不得重复创建 R2 桶"
    );
    let puts = find_script_put(&all);
    assert_eq!(puts.len(), 2, "续跑以不带迁移的方式更新 Worker");
    let (first_meta, _) = script_metadata(puts[0]);
    let (second_meta, second_parts) = script_metadata(puts[1]);
    assert_eq!(
        first_meta.get("migrations"),
        Some(&json!({
            "new_tag": "v1",
            "new_sqlite_classes": ["LibraryDO", "AccountDO", "BlobsDO"]
        })),
        "首次上传应携带单步对象 migrations"
    );
    assert!(
        second_meta.get("migrations").is_none(),
        "续跑重传不得携带 migrations"
    );
    assert_eq!(
        second_meta.get("workers_dev").and_then(Value::as_bool),
        Some(true)
    );
    assert!(binding(&second_meta, "DB").is_some());
    assert!(binding(&second_meta, "R2_BUCKET").is_some());
    assert_eq!(
        binding(&second_meta, "SETUP_TOKEN")
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str),
        Some(SETUP_TOKEN)
    );
    let expected_js_modules = embedded_worker_modules()
        .iter()
        .filter(|(name, _, _)| *name != "shared/protocol.json")
        .count();
    assert_eq!(
        second_parts.len(),
        expected_js_modules + 1,
        "metadata + 全部 JS 模块（不含 protocol.json）"
    );
    assert!(second_parts.iter().all(|part| part.name != "shared/protocol.json"));
    assert_eq!(stub.setup_count(), 1);
    assert_no_secrets(&serde_json::to_string(&outcome.checkpoint).unwrap(), &[]);
    assert_no_secrets(&format!("{:?}", outcome), &[]);
}

#[test]
fn sync_deploy_existing_resources_are_reused() {
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    stub_config.subdomain = Some("fullfold-sync-existing".to_string());
    stub_config.d1_databases = vec![("d1-uuid-existing".to_string(), DEFAULT_D1_NAME.to_string())];
    stub_config.r2_buckets = vec![DEFAULT_R2_BUCKET_NAME.to_string()];
    // 上传响应明确 workers_dev: true 时不再调用 subdomain 启用端点。
    stub_config.upload_workers_dev = true;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let options = deploy_options(None);
    let control = DeployControl::new();
    let outcome = cloudflare_deploy(&config, &options, &control, &mut |_| {})
        .expect("已有资源应全部复用并成功");
    assert_eq!(outcome.storage, "r2");
    assert_eq!(
        outcome.checkpoint.subdomain.as_deref(),
        Some("fullfold-sync-existing")
    );
    assert_eq!(
        outcome.checkpoint.d1_database_id.as_deref(),
        Some("d1-uuid-existing")
    );
    assert_eq!(
        outcome.checkpoint.r2_bucket.as_deref(),
        Some(DEFAULT_R2_BUCKET_NAME)
    );
    let cf = stub.cf_requests();
    assert_eq!(
        count_requests(&cf, "GET", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1
    );
    assert_eq!(
        count_requests(&cf, "POST", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        0,
        "已存在子域不应再 POST"
    );
    assert_eq!(
        count_requests(&cf, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        0,
        "已存在 D1 不应再 POST"
    );
    assert_eq!(
        count_requests(&cf, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        0,
        "已存在 R2 桶不应再 POST"
    );
    assert_eq!(
        count_requests(
            &cf,
            "POST",
            &format!(
                "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}/subdomain"
            )
        ),
        0,
        "上传响应已确认 workers_dev 时不重复启用子域"
    );
    // 首次上传仍携带迁移（单步对象）。
    let puts = find_script_put(&cf);
    let (metadata, _) = script_metadata(puts[0]);
    assert_eq!(
        metadata.get("migrations"),
        Some(&json!({
            "new_tag": "v1",
            "new_sqlite_classes": ["LibraryDO", "AccountDO", "BlobsDO"]
        }))
    );
    assert_eq!(
        binding(&metadata, "DB")
            .and_then(|item| item.get("id"))
            .and_then(Value::as_str),
        Some("d1-uuid-existing")
    );
    // 迁移仍按幂等重放到已有 D1。
    assert_eq!(
        count_requests(
            &cf,
            "POST",
            "/client/v4/accounts/acc-example-01/d1/database/d1-uuid-existing/query"
        ),
        4
    );
}

// ---------------------------------------------------------------- 4. 暂停 / 取消

#[test]
fn sync_deploy_pause_resume_and_cancel() {
    // A. 开始前暂停，边界立即返回 Paused 且不触达网络；同一控制对象续跑成功。
    let stub = Stub::start(StubConfig::default());
    let mut config = deploy_config(&stub, false);
    let options = deploy_options(None);
    let control = DeployControl::new();
    control.request_pause();
    assert!(control.is_paused());
    let (result, progress) = deploy_with_progress(&config, &options, &control);
    let failure = result.expect_err("应在首个安全边界暂停");
    assert_eq!(failure.error.kind, DeployErrorKind::Paused);
    assert_eq!(failure.error.human_message(), "部署已暂停，可稍后继续。");
    assert!(failure.error.retryable());
    assert_eq!(failure.checkpoint.v, 1);
    assert!(!failure.checkpoint.setup_done);
    assert!(failure.checkpoint.account_id.is_none());
    assert!(stub.requests().is_empty(), "暂停前不应发出任何请求");
    assert!(progress.is_empty());
    assert!(control.take_pause_ack(), "暂停应被确认");
    assert!(!control.is_paused(), "暂停请求被边界消费后应清除");
    assert!(!control.take_pause_ack());
    let outcome = cloudflare_deploy(
        &config,
        &deploy_options(Some(failure.checkpoint)),
        &control,
        &mut |_| {},
    )
    .expect("解除暂停后应成功");
    assert!(outcome.checkpoint.setup_done);

    // B. 中途暂停（迁移完成后、R2/Worker 之前），携带检查点续跑成功。
    let stub = Stub::start(StubConfig::default());
    config = deploy_config(&stub, false);
    let control = DeployControl::new();
    let mut progress = Vec::new();
    let control_ref = &control;
    let result = cloudflare_deploy_resumable(&config, &options, control_ref, &mut |event| {
        if event.detail == "D1 初始化迁移已完成" {
            control_ref.request_pause();
        }
        progress.push(event);
    });
    let failure = result.expect_err("应在迁移完成后的安全边界暂停");
    assert_eq!(failure.error.kind, DeployErrorKind::Paused);
    assert!(control.take_pause_ack());
    assert!(!control.is_paused());
    let paused = failure.checkpoint.clone();
    assert!(paused.d1_migrated);
    assert!(paused.d1_database_id.is_some());
    assert!(paused.subdomain.is_some());
    assert!(paused.worker_url.is_some());
    assert!(!paused.worker_uploaded);
    assert!(!paused.setup_done);
    assert!(paused.r2_bucket.is_none());
    assert!(!stub
        .cf_requests()
        .iter()
        .any(|request| request.path.contains("/workers/scripts/")));
    let paused_requests = stub.requests();
    let d1_url = paused.d1_database_id.clone().unwrap();
    assert_eq!(
        count_requests(&paused_requests, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1
    );
    assert_eq!(
        count_requests(
            &paused_requests,
            "POST",
            &format!("/client/v4/accounts/acc-example-01/d1/database/{d1_url}/query")
        ),
        4
    );
    assert_eq!(stub.setup_count(), 0);

    let mut resume_progress = Vec::new();
    let resume_control = DeployControl::new();
    let outcome = cloudflare_deploy(
        &config,
        &deploy_options(Some(paused)),
        &resume_control,
        &mut |event| resume_progress.push(event),
    )
    .expect("从暂停检查点续跑应成功");
    assert!(outcome.checkpoint.setup_done);
    assert!(resume_progress.iter().any(|event| event.detail.contains("复用已有 workers.dev 子域")));
    assert!(resume_progress.iter().any(|event| event.detail.contains("跳过已完成的 D1 初始化迁移")));
    let all = stub.cf_requests();
    assert_eq!(
        count_requests(&all, "POST", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1
    );
    assert_eq!(
        count_requests(&all, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1
    );
    assert_eq!(
        count_requests(
            &all,
            "POST",
            &format!("/client/v4/accounts/acc-example-01/d1/database/{d1_url}/query")
        ),
        4,
        "续跑不得重放迁移"
    );
    assert_eq!(
        count_requests(&all, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        0,
        "DO 模式不应触达 R2"
    );
    assert_eq!(find_script_put(&all).len(), 1);

    // C. 取消返回 Cancelled 且不触达网络；暂停与取消并存时取消优先。
    let stub = Stub::start(StubConfig::default());
    let config = deploy_config(&stub, false);
    let control = DeployControl::new();
    control.request_cancel();
    let (result, _) = deploy_with_progress(&config, &options, &control);
    let failure = result.expect_err("应返回取消");
    assert_eq!(failure.error.kind, DeployErrorKind::Cancelled);
    assert_eq!(failure.error.human_message(), "部署已取消。");
    assert!(!failure.error.retryable());
    assert!(!control.take_pause_ack());
    assert!(stub.requests().is_empty());
    let control = DeployControl::new();
    control.request_pause();
    control.request_cancel();
    assert!(control.is_cancelled());
    assert!(!control.is_paused());
    let (result, _) = deploy_with_progress(&config, &options, &control);
    assert_eq!(result.unwrap_err().error.kind, DeployErrorKind::Cancelled);
    assert!(stub.requests().is_empty());
}

// ---------------------------------------------------------------- 5. 错误分类与脱敏

#[test]
fn sync_deploy_error_classification_and_redaction() {
    // A. 401 令牌错误（stub 回显令牌）→ TokenInvalid + 固定人话 + 不泄漏。
    let wrong_token = "cf-wrong-token-example-0000";
    let stub = Stub::start(StubConfig::default());
    let mut config = deploy_config(&stub, false);
    config.api_token = wrong_token.to_string();
    let options = deploy_options(None);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let failure = result.expect_err("错误令牌应失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert_eq!(failure.error.human_message(), "令牌无效，请重新生成。");
    assert!(!failure.error.retryable());
    let rendered = format!(
        "{:?} {} {} {:?}",
        failure.error, failure.error, failure.error.detail, failure.error.kind
    );
    assert_no_secrets(&rendered, &[]);
    assert_no_secrets(&format!("{progress:?}"), &[]);
    assert_no_secrets(&serde_json::to_string(&failure.checkpoint).unwrap(), &[]);
    assert!(failure.error.detail.contains("401"));
    let _ = failure.error.to_string();

    // B. 403 令牌错误 → TokenInvalid。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "GET",
        "/client/v4/user/tokens/verify",
        403,
        json!({"success": false, "errors": [{"code": 10000, "message": "Authentication error"}]}),
    );
    let config = deploy_config(&stub, false);
    let failure = cloudflare_deploy_resumable(
        &config,
        &options,
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect_err("403 应失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert_eq!(failure.error.human_message(), "令牌无效，请重新生成。");

    // C. 网络断连 → Network，“部署中断，请检查网络后重试。”且可重试。
    let stub = Stub::start(StubConfig::default());
    stub.push_drop_fault("GET", "/client/v4/user/tokens/verify");
    let config = deploy_config(&stub, false);
    let failure = cloudflare_deploy_resumable(
        &config,
        &options,
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect_err("断连应失败");
    assert_eq!(failure.error.kind, DeployErrorKind::Network);
    assert_eq!(failure.error.human_message(), "部署中断，请检查网络后重试。");
    assert!(failure.error.retryable());
    assert_no_secrets(&format!("{:?}", failure.error), &[]);
    // 一次性故障消费后重试应成功。
    let outcome = cloudflare_deploy(
        &config,
        &options,
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect("网络恢复后重试应成功");
    assert!(outcome.checkpoint.setup_done);

    // D. 308 重定向与 503 服务端错误 → Api 可重试。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault("GET", "/client/v4/accounts", 308, Value::Null);
    let config = deploy_config(&stub, false);
    let failure = cloudflare_deploy_resumable(
        &config,
        &options,
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect_err("308 应失败");
    assert_eq!(
        failure.error.kind,
        DeployErrorKind::Api {
            status: 308,
            code: None
        }
    );
    assert!(failure.error.retryable());
    assert!(failure.error.human_message().contains("HTTP 308"));
    stub.push_fault(
        "GET",
        "/client/v4/accounts",
        503,
        json!({"success": false, "errors": [{"code": 10013, "message": "service unavailable"}]}),
    );
    let failure = cloudflare_deploy_resumable(
        &config,
        &options,
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect_err("503 应失败");
    assert_eq!(
        failure.error.kind,
        DeployErrorKind::Api {
            status: 503,
            code: Some(10013)
        }
    );
    assert!(failure.error.retryable());
    assert!(failure.error.human_message().contains("HTTP 503"));
    assert!(failure.error.human_message().contains("请稍后重试"));
    let outcome = cloudflare_deploy(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect("故障消费后应成功");
    assert!(outcome.checkpoint.setup_done);

    // E. /v1/setup 返回 409 already_initialized → 明确错误，不伪造 qk_，不标记 setup_done。
    let mut stub_config = StubConfig::default();
    stub_config.setup_initialized = true;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, false);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let failure = result.expect_err("已初始化应失败");
    assert_eq!(
        failure.error.kind,
        DeployErrorKind::Protocol("already_initialized".to_string())
    );
    assert!(failure.error.detail.contains("already_initialized"));
    assert!(failure.error.human_message().contains("已有连接密钥"));
    assert!(!failure.error.retryable());
    assert!(!failure.checkpoint.setup_done);
    assert_eq!(stub.setup_count(), 1);
    let rendered = format!(
        "{:?} {} {}",
        failure.error,
        failure.error.human_message(),
        serde_json::to_string(&failure.checkpoint).unwrap()
    );
    assert_no_secrets(&rendered, &[]);
    assert!(!rendered.contains("qp_"));
    assert_no_secrets(&format!("{progress:?}"), &[]);

    // F. setup 403 forbidden（部署令牌与服务端不一致）→ TokenInvalid 且不泄漏令牌。
    let mut stub_config = StubConfig::default();
    stub_config.setup_token = "example-server-setup-token-other".to_string();
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, false);
    let (result, _) = deploy_with_progress(&config, &options, &DeployControl::new());
    let failure = result.expect_err("部署令牌错误应失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert!(failure.error.detail.contains("forbidden"));
    assert_eq!(failure.error.human_message(), "令牌无效，请重新生成。");
    assert!(!failure.checkpoint.setup_done);
    assert_no_secrets(
        &format!(
            "{:?} {} {}",
            failure.error,
            failure.error,
            serde_json::to_string(&failure.checkpoint).unwrap()
        ),
        &[],
    );

    // G. Worker 上传错误体回显密钥 → 错误/进度/检查点一律不泄漏。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "PUT",
        &format!("/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"),
        400,
        json!({
            "success": false,
            "errors": [{
                "code": 1234,
                "message": format!("echo token={API_TOKEN} setup={SETUP_TOKEN}")
            }]
        }),
    );
    let config = deploy_config(&stub, false);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let failure = result.expect_err("Worker 上传 400 应失败");
    assert_eq!(
        failure.error.kind,
        DeployErrorKind::Api {
            status: 400,
            code: Some(1234)
        }
    );
    assert!(!failure.error.retryable());
    let rendered = format!(
        "{:?} {} {} {:?}",
        failure.error,
        failure.error.human_message(),
        failure.error.detail,
        failure.error.kind
    );
    assert_no_secrets(&rendered, &[]);
    assert_no_secrets(&format!("{progress:?}"), &[]);
    assert_no_secrets(&serde_json::to_string(&failure.checkpoint).unwrap(), &[]);
}

// ---------------------------------------------------------------- 6. 内嵌模块表一致性

#[test]
fn sync_deploy_embedded_modules_match_repo() {
    let worker_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../services/cloud-sync-worker");
    let mut expected_names = Vec::new();
    for entry in fs::read_dir(worker_root.join("src")).expect("读取 worker src 目录") {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name.ends_with(".js") {
            expected_names.push(format!("src/{name}"));
        }
    }
    expected_names.push("shared/protocol.json".to_string());
    expected_names.sort();

    let embedded = embedded_worker_modules();
    let mut embedded_names: Vec<String> = embedded
        .iter()
        .map(|(name, _, _)| (*name).to_string())
        .collect();
    embedded_names.sort();
    assert_eq!(
        embedded_names, expected_names,
        "内嵌 Worker 模块表必须与 services/cloud-sync-worker/src/*.js + shared/protocol.json 完全一致"
    );
    assert!(embedded_names.contains(&"src/index.js".to_string()));
    assert!(embedded_names.contains(&"shared/protocol.json".to_string()));

    for (name, content_type, bytes) in &embedded {
        let path = worker_root.join(name);
        let disk = fs::read(&path).unwrap_or_else(|error| panic!("读取 {name} 失败：{error}"));
        assert_eq!(*bytes, disk.as_slice(), "内嵌模块 {name} 与仓库文件不一致");
        assert!(!bytes.is_empty(), "内嵌模块 {name} 为空");
        if name.ends_with(".json") {
            assert_eq!(*content_type, "application/json");
            let protocol: Value = serde_json::from_slice(bytes).expect("protocol.json 应合法");
            assert_eq!(protocol.get("protocol").and_then(Value::as_str), Some("fullfold-sync/1"));
            assert_eq!(
                protocol.get("service").and_then(Value::as_str),
                Some("fullfold-cloud-sync")
            );
        } else {
            assert_eq!(*content_type, "application/javascript+module");
            assert!(
                std::str::from_utf8(bytes).is_ok(),
                "模块 {name} 应为 UTF-8 JS"
            );
        }
    }
    // 内嵌协议 JSON 与 constants.js 导入行是上传打包内联的源真相：
    // 两者都内嵌且 constants.js 含唯一导入行，上传时由它替换为 JSON 字面量并跳过独立 JSON 模块。
    let constants = embedded
        .iter()
        .find(|(name, _, _)| *name == "src/constants.js")
        .expect("缺少 src/constants.js")
        .2;
    let constants_text = std::str::from_utf8(constants).expect("constants.js 应为 UTF-8");
    assert_eq!(
        constants_text.matches(PROTOCOL_IMPORT_LINE).count(),
        1,
        "src/constants.js 应恰好包含一条 protocol.json 导入行"
    );
    assert!(
        !constants_text.contains("const protocol = "),
        "原仓库 constants.js 不应预先内联协议 JSON"
    );
}

// ---------------------------------------------------------------- 7. 令牌生成与检查点兼容

#[test]
fn sync_deploy_checkpoint_unknown_fields_and_token_generation() {
    let first = generate_setup_token();
    let second = generate_setup_token();
    assert_eq!(first.len(), 64, "应为 32 字节 hex");
    assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(first.bytes().all(|byte| !byte.is_ascii_uppercase()));
    assert_ne!(first, second);
    assert_ne!(first, SETUP_TOKEN);

    // 未知字段反序列化保留、缺失字段按默认值填充。
    let raw = json!({
        "v": 1,
        "account_id": "acc-example-01",
        "worker_uploaded": true,
        "future_field": {"nested": [1, 2, 3]},
        "updated_ms": 1_760_000_000_000i64
    });
    let checkpoint: DeployCheckpoint = serde_json::from_value(raw).expect("应容忍未知字段");
    assert_eq!(checkpoint.v, 1);
    assert_eq!(checkpoint.account_id.as_deref(), Some("acc-example-01"));
    assert!(checkpoint.worker_uploaded);
    assert!(!checkpoint.setup_done);
    assert!(checkpoint.d1_database_id.is_none());
    assert_eq!(
        checkpoint.extra.get("future_field"),
        Some(&json!({"nested": [1, 2, 3]}))
    );
    let roundtrip = serde_json::to_value(&checkpoint).unwrap();
    assert_eq!(
        roundtrip.get("future_field"),
        Some(&json!({"nested": [1, 2, 3]}))
    );

    // 携带未知扩展字段的实际部署仍保留该字段。
    let stub = Stub::start(StubConfig::default());
    let config = deploy_config(&stub, false);
    let options = deploy_options(Some(checkpoint));
    let outcome = cloudflare_deploy(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect("携带未知字段的检查点应可续跑");
    assert_eq!(
        outcome.checkpoint.extra.get("future_field"),
        Some(&json!({"nested": [1, 2, 3]}))
    );
    assert!(outcome.checkpoint.worker_uploaded);
    assert!(outcome.checkpoint.setup_done);
    assert_no_secrets(&serde_json::to_string(&outcome.checkpoint).unwrap(), &[]);
}

// ---------------------------------------------------------------- 8. 盲审回归：检查点 Worker 地址预检

#[test]
fn sync_deploy_resume_rejects_unsafe_worker_url_without_network() {
    let stub = Stub::start(StubConfig::default());
    let config = deploy_config(&stub, false);

    for (worker_url, expected_hint) in [
        ("http://example.com", "HTTPS"),
        ("https://example.com/prefix", "路径"),
        ("https://user:pass@example.com", "用户名"),
        ("https://example.com/?x=1", "查询"),
    ] {
        let mut checkpoint = DeployCheckpoint::default();
        checkpoint.v = 1;
        checkpoint.account_id = Some("acc-example-01".to_string());
        checkpoint.subdomain = Some("fullfold-sync-existing".to_string());
        checkpoint.worker_url = Some(worker_url.to_string());
        let (result, progress) = deploy_with_progress(
            &config,
            &deploy_options(Some(checkpoint)),
            &DeployControl::new(),
        );
        let failure = result.expect_err("非法检查点 worker_url 必须拒绝");
        assert!(
            matches!(failure.error.kind, DeployErrorKind::InvalidConfig(_)),
            "{worker_url} 应归为 InvalidConfig：{:?}",
            failure.error
        );
        assert!(
            failure.error.human_message().contains(expected_hint),
            "{worker_url} 错误人话缺少 {expected_hint}：{}",
            failure.error.human_message()
        );
        assert!(!failure.error.retryable());
        assert!(
            stub.requests().is_empty(),
            "非法检查点不得发起任何网络请求：{worker_url}"
        );
        assert!(progress.is_empty());
        assert_eq!(
            failure.checkpoint.subdomain.as_deref(),
            Some("fullfold-sync-existing")
        );
        assert_no_secrets(
            &format!("{:?} {}", failure.error, failure.error.human_message()),
            &[],
        );
    }

    // 无 account_id 时也必须先预检：绝不先调用 verify/accounts。
    let mut checkpoint = DeployCheckpoint::default();
    checkpoint.v = 1;
    checkpoint.subdomain = Some("fullfold-sync-existing".to_string());
    checkpoint.worker_url = Some("http://example.com".to_string());
    let failure = cloudflare_deploy_resumable(
        &config,
        &deploy_options(Some(checkpoint)),
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect_err("缺少 account_id 时也应在预检阶段拒绝");
    assert!(matches!(failure.error.kind, DeployErrorKind::InvalidConfig(_)));
    assert!(failure.error.human_message().contains("HTTPS"));
    assert!(stub.requests().is_empty());

    // 回环 http 仍允许（尾部斜杠归一化），并复用已有子域、正常走完初始化。
    let mut checkpoint = DeployCheckpoint::default();
    checkpoint.v = 1;
    checkpoint.subdomain = Some("fullfold-sync-existing".to_string());
    checkpoint.worker_url = Some(format!("{}/", stub.base_url()));
    let (result, _) = deploy_with_progress(
        &config,
        &deploy_options(Some(checkpoint)),
        &DeployControl::new(),
    );
    let outcome = result.expect("回环 http 检查点应允许并成功");
    assert_eq!(outcome.worker_url, stub.base_url());
    assert_eq!(
        outcome.checkpoint.worker_url.as_deref(),
        Some(stub.base_url().as_str())
    );
    let cf = stub.cf_requests();
    assert_eq!(
        count_requests(
            &cf,
            "GET",
            "/client/v4/accounts/acc-example-01/workers/subdomain"
        ),
        0,
        "复用检查点子域时不得查询子域端点"
    );
    assert_eq!(
        count_requests(
            &cf,
            "POST",
            "/client/v4/accounts/acc-example-01/workers/subdomain"
        ),
        0,
        "复用检查点子域时不得创建子域"
    );
    assert_eq!(stub.setup_count(), 1);
    assert_no_secrets(&format!("{:?}", outcome), &[]);
}

// ---------------------------------------------------------------- 9. 盲审回归：R2 列表形状与认证失败

#[test]
fn sync_deploy_r2_buckets_object_and_array_shapes_reuse_existing() {
    // 真实 v4 形状：result: { buckets: [...] }，桶已存在 → 零 POST 创建。
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    stub_config.r2_buckets = vec![DEFAULT_R2_BUCKET_NAME.to_string()];
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let options = deploy_options(None);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let outcome = result.expect("result.buckets 形状应复用已有桶");
    assert_eq!(outcome.storage, "r2");
    assert_eq!(
        outcome.checkpoint.r2_bucket.as_deref(),
        Some(DEFAULT_R2_BUCKET_NAME)
    );
    assert!(!outcome.checkpoint.r2_fallback);
    assert!(progress
        .iter()
        .any(|event| event.detail.contains("复用已有 R2 存储桶")));
    let cf = stub.cf_requests();
    assert_eq!(
        count_requests(&cf, "GET", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1
    );
    assert_eq!(
        count_requests(&cf, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        0,
        "桶已存在时不得 POST 创建（result.buckets 形状）"
    );
    let puts = find_script_put(&cf);
    let (metadata, _) = script_metadata(puts[0]);
    assert!(binding(&metadata, "R2_BUCKET").is_some());

    // 兼容旧式数组形状。
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    stub_config.r2_buckets = vec![DEFAULT_R2_BUCKET_NAME.to_string()];
    stub_config.r2_list_as_array = true;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, true);
    let outcome = cloudflare_deploy(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect("数组形状也应复用已有桶");
    assert_eq!(outcome.storage, "r2");
    assert_eq!(
        outcome.checkpoint.r2_bucket.as_deref(),
        Some(DEFAULT_R2_BUCKET_NAME)
    );
    assert_eq!(
        count_requests(
            &stub.cf_requests(),
            "POST",
            "/client/v4/accounts/acc-example-01/r2/buckets"
        ),
        0,
        "桶已存在时不得 POST 创建（数组形状）"
    );
}

#[test]
fn sync_deploy_r2_auth_errors_fail_without_fallback_or_setup() {
    let r2_list = "/client/v4/accounts/acc-example-01/r2/buckets";
    let options = deploy_options(None);

    // A. 列表 HTTP 401 → TokenInvalid；不回落、不上传 Worker、不调用 setup。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "GET",
        r2_list,
        401,
        json!({
            "success": false,
            "errors": [{"code": 1000, "message": format!("Invalid API Token: {API_TOKEN}")}],
            "messages": [],
            "result": null
        }),
    );
    let config = deploy_config(&stub, true);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let failure = result.expect_err("R2 列表 401 必须失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert_eq!(failure.error.human_message(), "令牌无效，请重新生成。");
    assert!(!failure.error.retryable());
    assert!(!failure.checkpoint.r2_fallback, "认证失败不得标记回落");
    assert!(failure.checkpoint.r2_bucket.is_none());
    assert_eq!(stub.setup_count(), 0, "认证失败不得继续 setup");
    assert!(
        stub.worker_requests().is_empty(),
        "认证失败不得触达 Worker 数据面"
    );
    assert!(find_script_put(&stub.cf_requests()).is_empty());
    assert_no_secrets(
        &format!(
            "{:?} {} {:?}",
            failure.error,
            failure.error.human_message(),
            progress
        ),
        &[],
    );

    // B. 列表 HTTP 200 success:false + 令牌错误码 10000 → TokenInvalid。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "GET",
        r2_list,
        200,
        json!({
            "success": false,
            "errors": [{"code": 10000, "message": "Authentication error"}],
            "messages": [],
            "result": null
        }),
    );
    let config = deploy_config(&stub, true);
    let failure = cloudflare_deploy_resumable(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect_err("R2 列表认证错误码必须失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert!(!failure.checkpoint.r2_fallback);
    assert_eq!(stub.setup_count(), 0);
    assert!(stub.worker_requests().is_empty());

    // C. 创建 HTTP 401 → TokenInvalid；不回落、不 setup。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "POST",
        r2_list,
        401,
        json!({
            "success": false,
            "errors": [{"code": 1000, "message": "Invalid API Token"}],
            "messages": [],
            "result": null
        }),
    );
    let config = deploy_config(&stub, true);
    let failure = cloudflare_deploy_resumable(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect_err("R2 创建 401 必须失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert!(!failure.checkpoint.r2_fallback);
    assert!(failure.checkpoint.r2_bucket.is_none());
    assert_eq!(stub.setup_count(), 0);
    assert!(stub.worker_requests().is_empty());
    assert!(find_script_put(&stub.cf_requests()).is_empty());

    // D. 创建 HTTP 400 + 令牌错误码 9109 → TokenInvalid。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "POST",
        r2_list,
        400,
        json!({
            "success": false,
            "errors": [{"code": 9109, "message": "Invalid access token"}],
            "messages": [],
            "result": null
        }),
    );
    let config = deploy_config(&stub, true);
    let failure = cloudflare_deploy_resumable(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect_err("R2 创建令牌错误码必须失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert!(!failure.checkpoint.r2_fallback);
    assert!(failure.checkpoint.r2_bucket.is_none());
    assert_eq!(stub.setup_count(), 0);

    // E. 已有 previous 桶 + 列表 401 → 失败且不沿用 R2 继续 setup。
    let mut stub_config = StubConfig::default();
    stub_config.storage = "r2".to_string();
    stub_config.d1_databases =
        vec![("d1-uuid-existing".to_string(), DEFAULT_D1_NAME.to_string())];
    let stub = Stub::start(stub_config);
    stub.push_fault(
        "GET",
        r2_list,
        401,
        json!({
            "success": false,
            "errors": [{"code": 1000, "message": "Invalid API Token"}],
            "messages": [],
            "result": null
        }),
    );
    let config = deploy_config(&stub, true);
    let mut checkpoint = DeployCheckpoint::default();
    checkpoint.v = 1;
    checkpoint.account_id = Some("acc-example-01".to_string());
    checkpoint.account_name = Some("Example Account".to_string());
    checkpoint.subdomain = Some("fullfold-sync-existing".to_string());
    checkpoint.worker_url = Some(stub.base_url());
    checkpoint.d1_database_id = Some("d1-uuid-existing".to_string());
    checkpoint.d1_migrated = true;
    checkpoint.r2_bucket = Some(DEFAULT_R2_BUCKET_NAME.to_string());
    let failure = cloudflare_deploy_resumable(
        &config,
        &deploy_options(Some(checkpoint)),
        &DeployControl::new(),
        &mut |_| {},
    )
    .expect_err("已有 previous 桶时列表 401 也必须失败");
    assert_eq!(failure.error.kind, DeployErrorKind::TokenInvalid);
    assert!(!failure.checkpoint.r2_fallback);
    assert_eq!(stub.setup_count(), 0, "不得沿用 previous 桶继续 setup");
    assert!(stub.worker_requests().is_empty());
    assert!(find_script_put(&stub.cf_requests()).is_empty());
    assert!(!stub
        .cf_requests()
        .iter()
        .any(|request| request.path.contains("/workers/subdomain")));

    // F. 非认证的 403（R2 未开通）仍回落 DO 并成功。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "GET",
        r2_list,
        403,
        json!({
            "success": false,
            "errors": [{"code": 10042, "message": "R2 is not enabled"}],
            "messages": [],
            "result": null
        }),
    );
    let config = deploy_config(&stub, true);
    let outcome = cloudflare_deploy(&config, &options, &DeployControl::new(), &mut |_| {})
        .expect("非认证 403 应回落 DO 并成功");
    assert_eq!(outcome.storage, "do");
    assert!(outcome.checkpoint.r2_fallback);
    assert_eq!(stub.setup_count(), 1);
}

#[test]
fn sync_deploy_retries_without_migrations_on_412_10079() {
    let mut stub_config = StubConfig::default();
    stub_config.script_migrations_already_applied_once = true;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, false);
    let options = deploy_options(None);
    let (result, progress) = deploy_with_progress(&config, &options, &DeployControl::new());
    let outcome = result.expect("真实 CF 的 412/10079 应触发去 migrations 重试一次并成功");
    assert!(outcome.checkpoint.setup_done);
    assert!(outcome.checkpoint.worker_uploaded);
    assert!(outcome.checkpoint.worker_subdomain_enabled);
    assert_eq!(outcome.storage, "do");
    assert_eq!(stub.setup_count(), 1);

    let cf = stub.cf_requests();
    let puts = find_script_put(&cf);
    assert_eq!(puts.len(), 2, "首次带迁移被 412/10079 拒绝后应去迁移重试一次");
    let (first_meta, _) = script_metadata(puts[0]);
    let (second_meta, second_parts) = script_metadata(puts[1]);
    assert_eq!(
        first_meta.get("migrations"),
        Some(&json!({
            "new_tag": "v1",
            "new_sqlite_classes": ["LibraryDO", "AccountDO", "BlobsDO"]
        })),
        "首次上传应携带单步对象 migrations"
    );
    assert!(
        second_meta.get("migrations").is_none(),
        "412/10079 后的重试上传不得携带 migrations"
    );
    let expected_js_modules = embedded_worker_modules()
        .iter()
        .filter(|(name, _, _)| *name != "shared/protocol.json")
        .count();
    assert_eq!(
        second_parts.len(),
        expected_js_modules + 1,
        "metadata + 全部 JS 模块（不含 protocol.json）"
    );
    assert!(
        progress
            .iter()
            .all(|event| !event.detail.contains("existing script")),
        "远端错误文案不得进入进度事件"
    );
    assert_no_secrets(&serde_json::to_string(&outcome.checkpoint).unwrap(), &[]);
    assert_no_secrets(&format!("{:?}", outcome), &[]);
}

#[test]
fn sync_deploy_setup_retries_non_json_404_then_succeeds() {
    let stub = Stub::start(StubConfig::default());
    stub.push_raw_fault("POST", "/v1/setup", 404, b"<html>404 Not Found</html>");
    let config = deploy_config(&stub, false);
    let (result, progress) = deploy_with_progress(&config, &deploy_options(None), &DeployControl::new());
    let outcome = result.expect("setup 首次非 JSON 404 为传播瞬态，重试后应成功");
    assert!(outcome.checkpoint.setup_done);
    assert_eq!(stub.setup_count(), 1, "仅在重试成功时进入 setup 处理一次");
    let setup_calls = stub
        .worker_requests()
        .iter()
        .filter(|request| request.method == "POST" && request.path == "/v1/setup")
        .count();
    assert_eq!(setup_calls, 2, "首次非 JSON 404 + 一次成功补发");
    assert_no_secrets(&serde_json::to_string(&outcome.checkpoint).unwrap(), &[]);
    assert_no_secrets(&format!("{progress:?}"), &[]);

    // 首次 setup 成功时绝不重复调用。
    let stub = Stub::start(StubConfig::default());
    let config = deploy_config(&stub, false);
    let outcome = cloudflare_deploy(&config, &deploy_options(None), &DeployControl::new(), &mut |_| {})
        .expect("首次 setup 成功应一次通过");
    assert!(outcome.checkpoint.setup_done);
    assert_eq!(stub.setup_count(), 1, "首次成功不得重复调用 setup");
}

#[test]
fn sync_deploy_connect_retries_non_json_404_then_succeeds() {
    let stub = Stub::start(StubConfig::default());
    // wait_worker_ready 已确认 health 200；首次 test_connection 的 /v1/head 收到边缘 HTML 404。
    stub.push_raw_fault("GET", "/v1/head", 404, b"<html>404 Not Found</html>");
    let config = deploy_config(&stub, false);
    let (result, progress) = deploy_with_progress(&config, &deploy_options(None), &DeployControl::new());
    let outcome = result.expect("test_connection 首次非 JSON 404 应重试后成功");
    assert!(outcome.checkpoint.setup_done);
    assert_eq!(stub.setup_count(), 1);
    let head_calls = stub
        .worker_requests()
        .iter()
        .filter(|request| request.method == "GET" && request.path == "/v1/head")
        .count();
    assert_eq!(head_calls, 2, "连接校验应重试一次 head 请求");
    assert_no_secrets(&format!("{progress:?}"), &[]);
}

#[test]
fn sync_deploy_json_setup_and_connect_errors_fail_without_retry() {
    // 409 already_initialized → 首次即失败，不重试。
    let mut stub_config = StubConfig::default();
    stub_config.setup_initialized = true;
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, false);
    let started = Instant::now();
    let failure = cloudflare_deploy(&config, &deploy_options(None), &DeployControl::new(), &mut |_| {})
        .expect_err("already_initialized 应失败");
    assert_eq!(
        failure.kind,
        DeployErrorKind::Protocol("already_initialized".to_string())
    );
    assert_eq!(stub.setup_count(), 1, "JSON 409 不得重试");
    assert!(started.elapsed() < Duration::from_millis(1500));

    // 403 forbidden（JSON 4xx）→ 首次即失败，不重试。
    let mut stub_config = StubConfig::default();
    stub_config.setup_token = "example-server-setup-token-other".to_string();
    let stub = Stub::start(stub_config);
    let config = deploy_config(&stub, false);
    let started = Instant::now();
    let failure = cloudflare_deploy(&config, &deploy_options(None), &DeployControl::new(), &mut |_| {})
        .expect_err("forbidden 应失败");
    assert_eq!(failure.kind, DeployErrorKind::TokenInvalid);
    assert_eq!(stub.setup_count(), 1, "JSON 403 不得重试");
    assert!(started.elapsed() < Duration::from_millis(1500));

    // test_connection 的 JSON 404（带错误码）→ 首次即失败，不重试。
    let stub = Stub::start(StubConfig::default());
    stub.push_fault(
        "GET",
        "/v1/head",
        404,
        json!({"error": {"code": "not_found", "message": "not_found"}}),
    );
    let config = deploy_config(&stub, false);
    let failure = cloudflare_deploy(&config, &deploy_options(None), &DeployControl::new(), &mut |_| {})
        .expect_err("JSON 404 连接校验应失败");
    assert_eq!(
        failure.kind,
        DeployErrorKind::Protocol("connection_check_failed".to_string())
    );
    let head_calls = stub
        .worker_requests()
        .iter()
        .filter(|request| request.method == "GET" && request.path == "/v1/head")
        .count();
    assert_eq!(head_calls, 1, "带 JSON 错误码的 404 不得重试");
}
