//! HTTP/1.1 阻塞服务与路由。

use std::io::{BufReader, Read, Write};
use std::collections::HashMap;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::extension_reports::{normalize_browser_id, sanitize_version, ExtensionRegistry};
use crate::pair_request::{
    PairRequestCreate, PairRequestError, PairRequestPoll, PairRequestSink, PairRequestState,
};
use crate::pairing::{PairCheck, PairState};
use crate::token::{TokenStore, generate_token};
use crate::video::{self, VideoCaptureSink, VideoSessionSlot, VideoWireError};
use crate::wire::{self, WireError};
use crate::{
    CaptureReport, CaptureRequest, MAX_BODY_BYTES, OpenItemHandler, PROTOCOL_VERSION,
    StatusProvider,
};

const MAX_HEADER_BYTES: usize = 64 * 1024;
pub(crate) const CAPTURE_REPLY_TIMEOUT: Duration = Duration::from_secs(90);
/// 单个捕获任务的最终完成等待上限（覆盖前端超时后的续跑）；完成结果短期缓存供同 ID 重试取回。
const CAPTURE_JOB_LIFETIME: Duration = Duration::from_secs(600);
const CAPTURE_JOB_CACHE_LIMIT: usize = 128;

#[derive(Default)]
enum CaptureJobState {
    #[default]
    Pending,
    Done(Result<CaptureReport, String>),
}

/// 带稳定请求号的捕获任务：同一请求 ID 的并发/重试共享同一执行结果，不会重复入库。
#[derive(Default)]
pub(crate) struct CaptureJob {
    state: Mutex<CaptureJobState>,
    ready: Condvar,
}

impl CaptureJob {
    fn complete(&self, result: Result<CaptureReport, String>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = CaptureJobState::Done(result);
        self.ready.notify_all();
    }

    fn is_done(&self) -> bool {
        matches!(
            *self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
            CaptureJobState::Done(_)
        )
    }

    fn wait(&self, timeout: Duration) -> Result<CaptureReport, String> {
        let deadline = Instant::now() + timeout;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            match &*state {
                CaptureJobState::Done(result) => return result.clone(),
                CaptureJobState::Pending => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("timeout".to_string());
            }
            let (guard, wait) = self
                .ready
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
            if wait.timed_out() && matches!(*state, CaptureJobState::Pending) {
                return Err("timeout".to_string());
            }
        }
    }
}

fn valid_capture_request_id(value: &str) -> bool {
    let value = value.trim();
    (8..=96).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}
/// 插件版本头：`X-Fullfold-Extension: <manifest version>`。
const EXTENSION_VERSION_HEADER: &str = "x-fullfold-extension";
/// 浏览器标识头：`X-Fullfold-Browser: chrome|edge|firefox|safari|ego`；旧插件没有该头。
const EXTENSION_BROWSER_HEADER: &str = "x-fullfold-browser";

#[derive(Clone)]
pub(crate) struct ServerState {
    pub pair: Arc<Mutex<PairState>>,
    pub tokens: Arc<TokenStore>,
    pub status: Arc<dyn StatusProvider>,
    pub capture_tx: Sender<CaptureRequest>,
    /// 带稳定请求号的捕获任务去重表：并发/重试复用同一结果。
    pub capture_jobs: Arc<Mutex<HashMap<String, Arc<CaptureJob>>>>,
    pub edition: String,
    /// 软件内置的最新插件版本；`/v1/health` 暴露给插件判断是否落后。
    pub extension_version: Option<String>,
    /// 仍兼容的最低插件版本；低于它才算不兼容，需要提示升级。
    pub min_extension_version: Option<String>,
    pub extension: Arc<Mutex<ExtensionRegistry>>,
    /// 视频捕获请求的消费者（未注入时为内置回执桩）。
    pub video_sink: Arc<dyn VideoCaptureSink>,
    /// 按平台暂存的登录态会话槽；只有内存、TTL 到期自动清空。
    pub video_session: Arc<VideoSessionSlot>,
    /// `POST /open-item` 的桌面端处理器（未注入时该端点 503）。
    pub open_item: Option<Arc<dyn OpenItemHandler>>,
    /// 方案 A 自动配对请求状态。
    pub pair_requests: Arc<Mutex<PairRequestState>>,
    /// 自动配对请求有效期（供响应里的 `expires_in`）。
    pub pair_request_ttl: Duration,
    /// 新自动配对请求回调（桌面端确认条）。
    pub pair_request_sink: Option<Arc<dyn PairRequestSink>>,
}

pub(crate) fn serve(listener: TcpListener, state: ServerState, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let state = state.clone();
                let _ = thread::Builder::new()
                    .name("fullfold-bridge-conn".to_string())
                    .spawn(move || {
                        let _ = handle_connection(stream, state);
                    });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// 请求行与 header；body 由路由决定怎么读。
struct RequestHead {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

enum HeadOutcome {
    Head(RequestHead),
    Empty,
    BadRequest,
}

enum ReadOutcome {
    Request(Request),
    BadRequest,
    TooLarge,
}

fn handle_connection(mut stream: TcpStream, state: ServerState) -> std::io::Result<()> {
    // macOS/BSD 与 Windows 上 accept 出来的 socket 都会继承 listener 的非阻塞标志；
    // 连接线程必须改回阻塞。
    stream.set_nonblocking(false)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let reader_stream = stream.try_clone()?;
    let mut reader = BufReader::new(reader_stream);
    let head = match read_head(&mut reader) {
        HeadOutcome::Head(head) => head,
        HeadOutcome::Empty => return Ok(()),
        HeadOutcome::BadRequest => {
            return write_json(&mut stream, 400, &json!({"error": "bad_request"}));
        }
    };
    let request = match read_body(&mut reader, head) {
        ReadOutcome::Request(request) => request,
        ReadOutcome::BadRequest => {
            return write_json(&mut stream, 400, &json!({"error": "bad_request"}));
        }
        ReadOutcome::TooLarge => {
            return write_json(&mut stream, 413, &json!({"error": "too_large"}));
        }
    };

    let (path, query) = match request.path.split_once('?') {
        Some((p, q)) => (p.to_string(), Some(q.to_string())),
        None => (request.path.clone(), None),
    };
    if request.method == "OPTIONS" {
        return write_no_content(&mut stream);
    }
    let peer_loopback = stream
        .peer_addr()
        .map(|addr| addr.ip().is_loopback())
        .unwrap_or(false);
    match (request.method.as_str(), path.as_str()) {
        ("GET", "/v1/health") => handle_health(&mut stream, &state),
        ("POST", "/v1/pair") => {
            handle_pair(&mut stream, &state, &request.headers, &request.body)
        }
        ("POST", "/v1/pair/request") => handle_pair_request_create(
            &mut stream,
            &state,
            &request.headers,
            peer_loopback,
            &request.body,
        ),
        ("GET", p) if p.starts_with("/v1/pair/request/") => {
            if !peer_loopback || !is_extension_caller(&request.headers) {
                return write_json(&mut stream, 403, &json!({"error": "forbidden_origin"}));
            }
            let request_id = &p["/v1/pair/request/".len()..];
            handle_pair_request_poll(&mut stream, &state, request_id)
        }
        ("GET", "/v1/status") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            record_extension(&request.headers, &state);
            handle_status(&mut stream, &state);
            Ok(())
        }
        ("GET", "/v1/check") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            record_extension(&request.headers, &state);
            handle_check(&mut stream, &state, query.as_deref())
        }
        ("POST", "/v1/capture") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            record_extension(&request.headers, &state);
            if let Some(min) = extension_below_minimum(&request.headers, &state) {
                return write_extension_incompatible(&mut stream, &min);
            }
            handle_capture(&mut stream, &state, &request.headers, &request.body)
        }
        ("POST", "/v1/capture/video") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            record_extension(&request.headers, &state);
            if let Some(min) = extension_below_minimum(&request.headers, &state) {
                return write_extension_incompatible(&mut stream, &min);
            }
            handle_video_capture(&mut stream, &state, &request.body)
        }
        ("POST", "/v1/video/session-cookies") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            record_extension(&request.headers, &state);
            handle_video_session(&mut stream, &state, &request.body)
        }
        ("POST", "/open-item") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            record_extension(&request.headers, &state);
            handle_open_item(&mut stream, &state, &request.body)
        }
        ("POST", "/v1/disconnect") => {
            if !authorized(&request.headers, &state.tokens) {
                return write_json(&mut stream, 401, &json!({"error": "bad_token"}));
            }
            handle_disconnect(&mut stream, &state, &request.headers)
        }
        (_, "/v1/health")
        | (_, "/v1/pair")
        | (_, "/v1/pair/request")
        | (_, "/v1/status")
        | (_, "/v1/check")
        | (_, "/v1/capture")
        | (_, "/v1/capture/video")
        | (_, "/v1/video/session-cookies")
        | (_, "/open-item")
        | (_, "/v1/disconnect") => {
            write_json(&mut stream, 405, &json!({"error": "method_not_allowed"}))
        }
        (_, p) if p.starts_with("/v1/pair/request/") => {
            write_json(&mut stream, 405, &json!({"error": "method_not_allowed"}))
        }
        _ => write_json(&mut stream, 404, &json!({"error": "not_found"})),
    }
}

/// 方案 A 允许的调用方：带标准扩展 Origin；或非浏览器客户端（测试 / 本地工具）
/// 显式携带 `X-Fullfold-Client: extension`。
///
/// 关键安全边界：只要请求带了 `Origin`，就必须是扩展协议——普通网页（`https://…`）
/// 即使伪造自定义请求头也会被拒绝，无法偷偷创建或轮询配对请求。
fn is_extension_caller(headers: &[(String, String)]) -> bool {
    match header(headers, "origin") {
        Some(origin) => is_extension_origin(origin),
        None => header(headers, "x-fullfold-client")
            .is_some_and(|value| value.eq_ignore_ascii_case("extension")),
    }
}

fn is_extension_origin(origin: &str) -> bool {
    let origin = origin.trim().to_ascii_lowercase();
    [
        "chrome-extension://",
        "moz-extension://",
        "safari-web-extension://",
        "extension://",
    ]
    .iter()
    .any(|prefix| origin.starts_with(prefix))
}

#[derive(Deserialize)]
struct PairRequestBody {
    request_id: String,
    browser: String,
    #[serde(default)]
    extension_version: Option<String>,
}

/// 请求体上限：自动配对请求只有几十字节元数据，2KB 足够并拦住异常载荷。
const MAX_PAIR_REQUEST_BODY_BYTES: usize = 2048;

fn valid_request_id(value: &str) -> bool {
    (8..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn handle_pair_request_create(
    stream: &mut TcpStream,
    state: &ServerState,
    headers: &[(String, String)],
    peer_loopback: bool,
    body: &[u8],
) -> std::io::Result<()> {
    if !peer_loopback || !is_extension_caller(headers) {
        return write_json(stream, 403, &json!({"error": "forbidden_origin"}));
    }
    if body.len() > MAX_PAIR_REQUEST_BODY_BYTES {
        return write_json(stream, 413, &json!({"error": "too_large"}));
    }
    let parsed: PairRequestBody = match serde_json::from_slice(body) {
        Ok(parsed) => parsed,
        Err(_) => return write_json(stream, 400, &json!({"error": "bad_request"})),
    };
    if !valid_request_id(&parsed.request_id) {
        return write_json(stream, 400, &json!({"error": "bad_request_id"}));
    }
    let Some(browser) = normalize_browser_id(&parsed.browser) else {
        return write_json(stream, 400, &json!({"error": "bad_browser"}));
    };
    let extension_version = parsed.extension_version.as_deref().and_then(sanitize_version);

    let outcome = {
        let mut requests = state
            .pair_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outcome = requests.create(&parsed.request_id, &browser, extension_version);
        // 覆盖或过期清理出的未领取凭据在此定向撤销（即使本次创建被限流也清理）。
        crate::drain_request_orphan_tokens(&mut requests, state.tokens.as_ref());
        outcome
    };
    match outcome {
        Ok((kind, info)) => {
            if kind == PairRequestCreate::Created {
                if let Some(sink) = &state.pair_request_sink {
                    sink.on_pair_request(&info);
                }
            }
            write_json(
                stream,
                202,
                &json!({
                    "request_id": info.request_id,
                    "status": "pending",
                    "expires_in": state.pair_request_ttl.as_secs(),
                }),
            )
        }
        Err(PairRequestError::Pending) => {
            write_json(stream, 409, &json!({"error": "pair_request_pending"}))
        }
        Err(PairRequestError::RateLimited) => {
            write_json(stream, 429, &json!({"error": "rate_limited"}))
        }
        Err(_) => write_json(stream, 400, &json!({"error": "bad_request"})),
    }
}

fn handle_pair_request_poll(
    stream: &mut TcpStream,
    state: &ServerState,
    request_id: &str,
) -> std::io::Result<()> {
    if !valid_request_id(request_id) {
        return write_json(stream, 404, &json!({"error": "not_found"}));
    }
    let outcome = {
        let mut requests = state
            .pair_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outcome = requests.poll(request_id);
        crate::drain_request_orphan_tokens(&mut requests, state.tokens.as_ref());
        outcome
    };
    match outcome {
        PairRequestPoll::Pending => write_json(stream, 200, &json!({"status": "pending"})),
        PairRequestPoll::Approved(token) => {
            write_json(stream, 200, &json!({"status": "approved", "token": token}))
        }
        PairRequestPoll::Rejected => write_json(stream, 200, &json!({"status": "rejected"})),
        PairRequestPoll::Expired => write_json(stream, 200, &json!({"status": "expired"})),
        PairRequestPoll::NotFound => write_json(stream, 404, &json!({"error": "not_found"})),
    }
}

fn handle_health(stream: &mut TcpStream, state: &ServerState) -> std::io::Result<()> {
    let status = state.status.status();
    write_json(
        stream,
        200,
        &json!({
            "app": "fullfold",
            "protocol": PROTOCOL_VERSION,
            "edition": state.edition,
            "extension_version": state.extension_version,
            "min_extension_version": state.min_extension_version,
            "library": status.library,
            "inbox": status.inbox,
            // 旧桌面端没有这些字段：扩展据此决定是否显示「存视频」菜单、是否拖拽松手后自动下载，
            // 以及能否接收「原图 + 独立预览」以保留 AVIF/HEIC 原件（不支持时扩展转码并明确提示降级）。
            "capabilities": {
                "video_capture": true,
                "video_drag_download": true,
                "original_preview": true,
                // 方案 A 自动连接（POST /v1/pair/request）。老桌面端可能没有该位；
                // 扩展在缺失时仍会实际尝试一次端点，仅明确 404 才判断为过旧。
                "auto_pair": true,
            },
        }),
    )
}

fn handle_status(stream: &mut TcpStream, state: &ServerState) {
    let status = state.status.status();
    let _ = write_json(
        stream,
        200,
        &json!({
            "library": status.library,
            "inbox": status.inbox,
            "version": env!("CARGO_PKG_VERSION"),
            "folders": status.folders,
            "tags": status.tags,
        }),
    );
}

fn handle_check(
    stream: &mut TcpStream,
    state: &ServerState,
    query: Option<&str>,
) -> std::io::Result<()> {
    let url = query
        .and_then(|q| {
            q.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == "url").then(|| percent_decode(v))
            })
        })
        .unwrap_or_default();
    if url.trim().is_empty() {
        return write_json(stream, 400, &json!({"error": "bad_request"}));
    }
    let id = state.status.check_url(&url);
    write_json(
        stream,
        200,
        &json!({
            "saved": id.is_some(),
            "id": id,
        }),
    )
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Deserialize)]
struct PairBody {
    code: String,
    /// 新版扩展附带浏览器标识，便于桌面端按浏览器单独断开；旧版缺省。
    #[serde(default)]
    browser: Option<String>,
}

fn handle_pair(
    stream: &mut TcpStream,
    state: &ServerState,
    headers: &[(String, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let body: PairBody = match serde_json::from_slice(body) {
        Ok(body) => body,
        Err(_) => return write_json(stream, 400, &json!({"error": "bad_request"})),
    };
    let browser = body
        .browser
        .as_deref()
        .and_then(normalize_browser_id)
        .or_else(|| header(headers, EXTENSION_BROWSER_HEADER).and_then(normalize_browser_id))
        .or_else(|| header(headers, "user-agent").and_then(browser_from_ua));
    // 全局锁顺序 pair → tokens：与清除全部（pair → requests → extension → tokens）
    // 一致；失败时不得留下孤儿 token 或与清除交错。
    let mut pair = state
        .pair
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match pair.check(&body.code) {
        PairCheck::BadCode => {
            return write_json(stream, 401, &json!({"error": "bad_code"}));
        }
        PairCheck::Ok => {}
    }
    let token = generate_token();
    let added = match browser.as_deref() {
        Some(browser) => state.tokens.add_for_browser(&token, browser),
        None => state.tokens.add(&token),
    };
    if added.is_err() {
        return write_json(stream, 500, &json!({"error": "internal"}));
    }
    pair.mark_used();
    write_json(stream, 200, &json!({"token": token}))
}

/// `POST /v1/disconnect`：浏览器扩展本地断开前的最尽力通知，只吊销当前出示的 token。
/// 桌面端不可达时扩展仍会清空本地 token；该端点失败不影响本地断开。
fn handle_disconnect(
    stream: &mut TcpStream,
    state: &ServerState,
    headers: &[(String, String)],
) -> std::io::Result<()> {
    let Some(token) = authorized_token(headers, &state.tokens) else {
        return write_json(stream, 401, &json!({"error": "bad_token"}));
    };
    // 锁顺序与清除全部/自动审批一致：pair → requests → tokens。
    let mut pair = state
        .pair
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _requests = state
        .pair_requests
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match state.tokens.remove(&token) {
        Ok(removed) => {
            // 只吊销了当前浏览器：只要配对码仍在有效期内就复位「已使用」，
            // 让双浏览器断开其一时无需手动重设配对码即可重连。
            if removed && !pair.is_expired() {
                pair.reset_used();
            }
            write_no_content(stream)
        }
        Err(_) => write_json(stream, 500, &json!({"error": "internal"})),
    }
}

fn handle_capture(
    stream: &mut TcpStream,
    state: &ServerState,
    headers: &[(String, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let status = state.status.status();
    let Some(library_id) = status.library else {
        return write_json(stream, 409, &json!({"error": "no_library"}));
    };
    let payload = match wire::parse_capture(body) {
        Ok(payload) => payload,
        Err(WireError::BadRequest(error)) => {
            return write_json(stream, 400, &json!({"error": error}));
        }
        Err(WireError::Unsupported) => {
            return write_json(stream, 422, &json!({"error": "unsupported_type"}));
        }
        Err(WireError::TooLarge(error)) => {
            return write_json(stream, 413, &json!({"error": error}));
        }
    };
    let request_id = header(headers, "x-fullfold-capture-id")
        .map(str::trim)
        .filter(|value| valid_capture_request_id(value))
        .map(str::to_string);
    let Some(request_id) = request_id else {
        let (reply, response) = mpsc::sync_channel(1);
        if state
            .capture_tx
            .send(CaptureRequest { payload, reply })
            .is_err()
        {
            return write_json(stream, 500, &json!({"error": "internal"}));
        }
        return match response.recv_timeout(CAPTURE_REPLY_TIMEOUT) {
            Ok(Ok(report)) => write_json(stream, 200, &report_json(&report)),
            Ok(Err(detail)) => {
                write_json(stream, 500, &json!({"error": "internal", "detail": detail}))
            }
            Err(_) => write_json(stream, 500, &json!({"error": "internal"})),
        };
    };
    let key = format!("{library_id}:{request_id}");
    let job = {
        let mut jobs = state
            .capture_jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = jobs.get(&key).cloned() {
            existing
        } else {
            if jobs.len() >= CAPTURE_JOB_CACHE_LIMIT
                && let Some(done_key) = jobs
                    .iter()
                    .find(|(_, job)| job.is_done())
                    .map(|(key, _)| key.clone())
            {
                jobs.remove(&done_key);
            }
            let (reply, response) = mpsc::sync_channel(1);
            if state
                .capture_tx
                .send(CaptureRequest { payload, reply })
                .is_err()
            {
                return write_json(stream, 500, &json!({"error": "internal"}));
            }
            let job = Arc::new(CaptureJob::default());
            let job_done = job.clone();
            let failed_job = job.clone();
            let cache = state.capture_jobs.clone();
            let failed_key = key.clone();
            // 完成线程独立于 HTTP 连接：浏览器超时断开后任务仍会继续并把结果留给同 ID 重试。
            let _ = thread::Builder::new()
                .name("fullfold-capture-job".to_string())
                .spawn(move || {
                    let result = match response.recv_timeout(CAPTURE_JOB_LIFETIME) {
                        Ok(result) => result,
                        Err(_) => Err("timeout".to_string()),
                    };
                    // 失败结果不得作为永久幂等缓存：先移除失败任务，再唤醒等待者，重试会重新执行。
                    if result.is_err() {
                        let mut jobs = cache
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if jobs
                            .get(&failed_key)
                            .is_some_and(|existing| Arc::ptr_eq(existing, &failed_job))
                        {
                            jobs.remove(&failed_key);
                        }
                    }
                    job_done.complete(result);
                });
            jobs.insert(key.clone(), job.clone());
            job
        }
    };
    match job.wait(CAPTURE_REPLY_TIMEOUT) {
        Ok(report) => write_json(stream, 200, &report_json(&report)),
        Err(detail) => {
            // 仅兜底核销「已完成但失败」的任务；仍在途的 HTTP 等待超时保留缓存供同 ID 重试等待。
            if job.is_done() {
                let mut jobs = state
                    .capture_jobs
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if jobs
                    .get(&key)
                    .is_some_and(|existing| Arc::ptr_eq(existing, &job))
                {
                    jobs.remove(&key);
                }
            }
            write_json(stream, 500, &json!({"error": "internal", "detail": detail}))
        }
    }
}

/// `POST /v1/capture/video`：只收元数据（<16KB），校验后交给视频队列，返回 202 语义。
fn handle_video_capture(
    stream: &mut TcpStream,
    state: &ServerState,
    body: &[u8],
) -> std::io::Result<()> {
    if state.status.status().library.is_none() {
        return write_json(stream, 409, &json!({"error": "no_library"}));
    }
    let request = match video::parse_video_capture(body) {
        Ok(request) => request,
        Err(VideoWireError::BadRequest(error)) => {
            return write_json(stream, 400, &json!({"error": error}));
        }
        Err(VideoWireError::TooLarge) => {
            return write_json(stream, 413, &json!({"error": "too_large"}));
        }
    };
    // 回执日志只含平台与任务号：不打印页面 URL / 标题，避免日志夹带用户内容。
    let platform = format!("{:?}", request.platform).to_ascii_lowercase();
    match state.video_sink.submit(request) {
        Ok(outcome) => {
            eprintln!(
                "[bridge] video accepted job={} platform={platform}",
                outcome.job_id
            );
            let mut response = json!({"job_id": outcome.job_id});
            if let Some(platform) = outcome.need_session {
                response["need_session"] = json!(platform);
            }
            write_json(stream, 202, &response)
        }
        Err(_detail) => write_json(stream, 503, &json!({"error": "video_unavailable"})),
    }
}

/// `POST /v1/video/session-cookies`：一次性登录态转交，只进内存、不回显。
fn handle_video_session(
    stream: &mut TcpStream,
    state: &ServerState,
    body: &[u8],
) -> std::io::Result<()> {
    let session = match video::parse_video_session(body) {
        Ok(session) => session,
        Err(VideoWireError::BadRequest(error)) => {
            return write_json(stream, 400, &json!({"error": error}));
        }
        Err(VideoWireError::TooLarge) => {
            return write_json(stream, 413, &json!({"error": "too_large"}));
        }
    };
    // 只记平台与条目数；Cookie 内容绝不进日志、不落盘，等待 video-core 取走。
    eprintln!(
        "[bridge] video session accepted platform={} cookies={} header_bytes={}",
        session.platform,
        session.cookies.len(),
        session.cookie_header.as_deref().map(str::len).unwrap_or(0)
    );
    state.video_session.store(session);
    write_no_content(stream)
}

/// `POST /open-item`：扩展一键「在 Fullfold 中打开」某个刚保存的条目。
fn handle_open_item(
    stream: &mut TcpStream,
    state: &ServerState,
    body: &[u8],
) -> std::io::Result<()> {
    /// 请求体只有条目 ID；1KB 足够防御异常载荷。
    const MAX_OPEN_ITEM_BYTES: usize = 1024;
    if body.len() > MAX_OPEN_ITEM_BYTES {
        return write_json(stream, 413, &json!({"error": "too_large"}));
    }
    #[derive(Deserialize)]
    struct OpenItemBody {
        id: String,
    }
    let Ok(parsed) = serde_json::from_slice::<OpenItemBody>(body) else {
        return write_json(stream, 400, &json!({"error": "bad_request"}));
    };
    let id = parsed.id.trim();
    if id.is_empty() || id.chars().count() > 128 || id.chars().any(char::is_control) {
        return write_json(stream, 400, &json!({"error": "bad_request"}));
    }
    if state.status.status().library.is_none() {
        return write_json(stream, 409, &json!({"error": "no_library"}));
    }
    let Some(handler) = &state.open_item else {
        return write_json(stream, 503, &json!({"error": "unavailable"}));
    };
    match handler.open(id) {
        Ok(()) => write_no_content(stream),
        Err(_) => write_json(stream, 500, &json!({"error": "open_failed"})),
    }
}

/// `CaptureReport` 的 JSON 形态；`/v1/capture` 专用。
pub(crate) fn report_json(report: &CaptureReport) -> Value {
    json!({
        "accepted": report.accepted,
        "duplicates": report.duplicates,
        "duplicate_skipped": report.duplicate_skipped,
        "failed": report.failed.iter().map(|(url, reason)| {
            json!({"url": url, "reason": reason})
        }).collect::<Vec<_>>(),
        "items": report.items,
        "warnings": report.warnings,
    })
}

/// 取第一个同名 header（名字已小写）。
pub(crate) fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

pub(crate) fn authorized(headers: &[(String, String)], tokens: &TokenStore) -> bool {
    authorized_token(headers, tokens).is_some()
}

/// 从 `Authorization: Bearer <token>` 取出仍有效的 token 原文。
pub(crate) fn authorized_token(
    headers: &[(String, String)],
    tokens: &TokenStore,
) -> Option<String> {
    let value = header(headers, "authorization")?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    if scheme.eq_ignore_ascii_case("bearer") && tokens.contains(token) {
        Some(token.to_string())
    } else {
        None
    }
}

/// 捕获类请求携带的插件版本是否低于最低兼容版本；返回需要提示的最低版本。
///
/// `/v1/status`、`/v1/health`、`/v1/pair*` 仍放行：旧插件必须先能读取真实状态和
/// 更新自己的版本上报，不能用断开配对或封死检测来逼用户升级。
fn extension_below_minimum(
    headers: &[(String, String)],
    state: &ServerState,
) -> Option<String> {
    let min = state.min_extension_version.as_deref()?;
    let version = header(headers, EXTENSION_VERSION_HEADER).and_then(sanitize_version);
    crate::extension_reports::extension_version_incompatible(version.as_deref(), Some(min))
        .then(|| min.to_string())
}

fn write_extension_incompatible(stream: &mut TcpStream, min: &str) -> std::io::Result<()> {
    write_json(
        stream,
        426,
        &json!({
            "error": "extension_incompatible",
            "min_extension_version": min,
        }),
    )
}

/// 记录扩展上报的插件版本与浏览器；没有版本头（旧扩展）时保留该浏览器之前的版本。
///
/// 持记录锁时复核 token 仍有效：清除全部之后，已撤销或仍在途的旧请求不能把
/// 刚清掉的浏览器记录重新回填进来；仍持有效 token 的活跃浏览器可正常重新上报。
/// 旧版未归属 token 首次带浏览器标识请求时顺带补写归属，供按浏览器单独断开。
fn record_extension(headers: &[(String, String)], state: &ServerState) {
    let version = header(headers, EXTENSION_VERSION_HEADER).and_then(sanitize_version);
    let browser = browser_of(headers);
    let mut registry = state
        .extension
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(token) = authorized_token(headers, &state.tokens) else {
        return;
    };
    let _ = state.tokens.bind_browser(&token, &browser);
    registry.record(&browser, version.as_deref(), std::time::SystemTime::now());
}

/// 浏览器标识：优先扩展自带的 `X-Fullfold-Browser`，缺失时按 User-Agent 归类，
/// 都识别不了时记为 `other`（仍会出现在设置页，不丢失连接记录）。
fn browser_of(headers: &[(String, String)]) -> String {
    header(headers, EXTENSION_BROWSER_HEADER)
        .and_then(normalize_browser_id)
        .or_else(|| header(headers, "user-agent").and_then(browser_from_ua))
        .unwrap_or_else(|| "other".to_string())
}

/// 从 User-Agent 识别浏览器；Edge/Opera 等 Chromium 内核浏览器的 UA 也含 `Chrome/`，
/// 因此必须先匹配各自特征再落到 Chrome，Safari 最后兜底。
fn browser_from_ua(ua: &str) -> Option<String> {
    let ua = ua.to_ascii_lowercase();
    let id = if ua.contains("ego/") {
        "ego"
    } else if ua.contains("edg/") || ua.contains("edga/") || ua.contains("edgios/") {
        "edge"
    } else if ua.contains("firefox/") {
        "firefox"
    } else if ua.contains("opr/") {
        "opera"
    } else if ua.contains("chrome/") || ua.contains("chromium/") {
        "chrome"
    } else if ua.contains("safari/") {
        "safari"
    } else {
        return None;
    };
    Some(id.to_string())
}

/// 读请求行与 header；任何路由都拒绝 `Transfer-Encoding`（只支持 `Content-Length`）。
fn read_head(reader: &mut BufReader<TcpStream>) -> HeadOutcome {
    let Ok(Some(request_line)) = read_line(reader, 8192) else {
        return HeadOutcome::BadRequest;
    };
    if request_line.is_empty() {
        return HeadOutcome::Empty;
    }
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return HeadOutcome::BadRequest;
    };
    let Ok(headers) = read_headers(reader) else {
        return HeadOutcome::BadRequest;
    };
    if headers.iter().any(|(name, _)| name == "transfer-encoding") {
        return HeadOutcome::BadRequest;
    }
    HeadOutcome::Head(RequestHead {
        method: method.to_ascii_uppercase(),
        path: path.to_string(),
        headers,
    })
}

/// 普通路由：按 `Content-Length` 把整个 body 读进内存（上限 64MB）。
fn read_body(reader: &mut BufReader<TcpStream>, head: RequestHead) -> ReadOutcome {
    let RequestHead {
        method,
        path,
        headers,
    } = head;
    let content_length = header(&headers, "content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return ReadOutcome::TooLarge;
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return ReadOutcome::BadRequest;
    }
    ReadOutcome::Request(Request {
        method,
        path,
        headers,
        body,
    })
}

fn read_headers(reader: &mut BufReader<TcpStream>) -> Result<Vec<(String, String)>, ()> {
    let mut headers = Vec::new();
    let mut total = 0usize;
    loop {
        let Ok(Some(line)) = read_line(reader, MAX_HEADER_BYTES) else {
            return Err(());
        };
        if line.is_empty() {
            break;
        }
        total += line.len() + 2;
        if total > MAX_HEADER_BYTES {
            return Err(());
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(());
        };
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    Ok(headers)
}

fn read_line(reader: &mut BufReader<TcpStream>, max: usize) -> std::io::Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        let read = reader.read(&mut byte)?;
        if read == 0 {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        if bytes.len() >= max {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "line too long",
            ));
        }
        bytes.push(byte[0]);
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "not utf-8"))
}

pub(crate) fn write_json(stream: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{\"error\":\"internal\"}".to_vec());
    let header = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
        reason(status),
        cors_headers(),
        bytes.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()
}

fn write_no_content(stream: &mut TcpStream) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 204 No Content\r\n{}Content-Length: 0\r\nConnection: close\r\n\r\n",
        cors_headers()
    );
    stream.write_all(header.as_bytes())?;
    stream.flush()
}

fn cors_headers() -> &'static str {
    "Access-Control-Allow-Origin: *\r\n\
     Access-Control-Allow-Headers: Authorization, Content-Type, X-Fullfold-Meta, X-Fullfold-Extension, X-Fullfold-Browser, X-Fullfold-Client\r\n\
     Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
     Access-Control-Allow-Private-Network: true\r\n\
     Cache-Control: no-store\r\n"
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
        (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    const EDGE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
        (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
    const FIREFOX_UA: &str =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0";
    const SAFARI_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";

    #[test]
    fn explicit_browser_header_wins_and_is_normalized() {
        let h = headers(&[("x-fullfold-browser", " Chrome "), ("user-agent", EDGE_UA)]);
        assert_eq!(browser_of(&h), "chrome");
        let h = headers(&[("x-fullfold-browser", "ego")]);
        assert_eq!(browser_of(&h), "ego");
        // 非法标识不采信，回退 UA。
        let h = headers(&[("x-fullfold-browser", "../evil"), ("user-agent", FIREFOX_UA)]);
        assert_eq!(browser_of(&h), "firefox");
    }

    #[test]
    fn user_agent_fallback_recognizes_known_browsers() {
        assert_eq!(browser_from_ua(CHROME_UA).as_deref(), Some("chrome"));
        assert_eq!(browser_from_ua(EDGE_UA).as_deref(), Some("edge"));
        assert_eq!(browser_from_ua(FIREFOX_UA).as_deref(), Some("firefox"));
        assert_eq!(browser_from_ua(SAFARI_UA).as_deref(), Some("safari"));
        assert_eq!(
            browser_from_ua("Mozilla/5.0 Ego/1.2 Chrome/131.0.0.0").as_deref(),
            Some("ego")
        );
        assert_eq!(browser_from_ua("curl/8.0"), None);
        assert_eq!(browser_of(&headers(&[("user-agent", "curl/8.0")])), "other");
        assert_eq!(browser_of(&[]), "other");
    }

    #[test]
    fn version_header_is_trimmed_and_bounded() {
        assert_eq!(sanitize_version(" 0.2.1 "), Some("0.2.1".to_string()));
        assert_eq!(sanitize_version("   "), None);
        assert_eq!(sanitize_version(&"9".repeat(33)), None);
    }

    #[test]
    fn revoked_token_request_cannot_backfill_extension_record() {
        let (tx, _rx) = mpsc::channel();
        let status: Arc<dyn StatusProvider> = Arc::new(|| crate::BridgeStatus::default());
        let state = ServerState {
            pair: Arc::new(Mutex::new(PairState::new("123456", Duration::from_secs(60)))),
            tokens: Arc::new(TokenStore::load(None).expect("内存 token 存储")),
            status,
            capture_tx: tx,
            capture_jobs: Arc::new(Mutex::new(HashMap::new())),
            edition: "release".to_string(),
            extension_version: None,
            min_extension_version: None,
            extension: Arc::new(Mutex::new(ExtensionRegistry::load(None))),
            video_sink: Arc::new(video::ReceiptVideoSink::new()),
            video_session: Arc::new(VideoSessionSlot::default()),
            open_item: None,
            pair_requests: Arc::new(Mutex::new(PairRequestState::new(
                Duration::from_secs(60),
                Duration::from_millis(10),
            ))),
            pair_request_ttl: Duration::from_secs(60),
            pair_request_sink: None,
        };
        let token = "a".repeat(64);
        state.tokens.add(&token).expect("签发内存 token");
        let auth = format!("Bearer {token}");
        let h = headers(&[
            ("authorization", &auth),
            ("x-fullfold-browser", "safari"),
            ("x-fullfold-extension", "0.2.6"),
        ]);
        record_extension(&h, &state);
        assert_eq!(state.extension.lock().unwrap().info().browsers.len(), 1);

        // 清除全部：撤销全部 token 并清空记录。
        state.tokens.revoke_all().expect("撤销 token");
        state.extension.lock().unwrap().clear().expect("清空记录");
        // 清除前已在途的旧请求随后尝试上报：token 已失效，不得回填记录。
        record_extension(&h, &state);
        assert!(
            state.extension.lock().unwrap().info().browsers.is_empty(),
            "已撤销 token 的旧请求不能回填浏览器记录"
        );
    }
}
