//! HTTP/1.1 阻塞服务与路由。

use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::pairing::{PairCheck, PairState};
use crate::token::{TokenStore, generate_token};
use crate::wire::{self, WireError};
use crate::{
    CaptureReport, CaptureRequest, ExtensionInfo, MAX_BODY_BYTES, PROTOCOL_VERSION, StatusProvider,
};

const MAX_HEADER_BYTES: usize = 64 * 1024;
pub(crate) const CAPTURE_REPLY_TIMEOUT: Duration = Duration::from_secs(90);
/// 插件版本头：`X-Fullfold-Extension: <manifest version>`。
const EXTENSION_VERSION_HEADER: &str = "x-fullfold-extension";
/// 版本串长度上限：正常是 `0.2.1` 这类短串，超长按异常忽略。
const MAX_EXTENSION_VERSION_LEN: usize = 32;

#[derive(Clone)]
pub(crate) struct ServerState {
    pub pair: Arc<Mutex<PairState>>,
    pub tokens: Arc<TokenStore>,
    pub status: Arc<dyn StatusProvider>,
    pub capture_tx: Sender<CaptureRequest>,
    pub edition: String,
    pub extension: Arc<Mutex<ExtensionInfo>>,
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
    // Windows 上 accept 出来的 socket 会继承 listener 的非阻塞标志；连接线程必须改回阻塞。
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
    match (request.method.as_str(), path.as_str()) {
        ("GET", "/v1/health") => handle_health(&mut stream, &state),
        ("POST", "/v1/pair") => handle_pair(&mut stream, &state, &request.body),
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
            handle_capture(&mut stream, &state, &request.body)
        }
        (_, "/v1/health")
        | (_, "/v1/pair")
        | (_, "/v1/status")
        | (_, "/v1/check")
        | (_, "/v1/capture") => {
            write_json(&mut stream, 405, &json!({"error": "method_not_allowed"}))
        }
        _ => write_json(&mut stream, 404, &json!({"error": "not_found"})),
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
            "library": status.library,
            "inbox": status.inbox,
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
}

fn handle_pair(stream: &mut TcpStream, state: &ServerState, body: &[u8]) -> std::io::Result<()> {
    let body: PairBody = match serde_json::from_slice(body) {
        Ok(body) => body,
        Err(_) => return write_json(stream, 400, &json!({"error": "bad_request"})),
    };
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
    if state.tokens.add(&token).is_err() {
        return write_json(stream, 500, &json!({"error": "internal"}));
    }
    pair.mark_used();
    write_json(stream, 200, &json!({"token": token}))
}

fn handle_capture(stream: &mut TcpStream, state: &ServerState, body: &[u8]) -> std::io::Result<()> {
    if state.status.status().library.is_none() {
        return write_json(stream, 409, &json!({"error": "no_library"}));
    }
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
    let (reply, response) = mpsc::sync_channel(1);
    if state
        .capture_tx
        .send(CaptureRequest { payload, reply })
        .is_err()
    {
        return write_json(stream, 500, &json!({"error": "internal"}));
    }
    match response.recv_timeout(CAPTURE_REPLY_TIMEOUT) {
        Ok(Ok(report)) => write_json(stream, 200, &report_json(&report)),
        Ok(Err(detail)) => write_json(stream, 500, &json!({"error": "internal", "detail": detail})),
        Err(_) => write_json(stream, 500, &json!({"error": "internal"})),
    }
}

/// `CaptureReport` 的 JSON 形态；`/v1/capture` 专用。
pub(crate) fn report_json(report: &CaptureReport) -> Value {
    json!({
        "accepted": report.accepted,
        "duplicates": report.duplicates,
        "failed": report.failed.iter().map(|(url, reason)| {
            json!({"url": url, "reason": reason})
        }).collect::<Vec<_>>(),
        "items": report.items,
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
    let Some(value) = header(headers, "authorization") else {
        return false;
    };
    let Some((scheme, token)) = value.split_once(' ') else {
        return false;
    };
    scheme.eq_ignore_ascii_case("bearer") && tokens.contains(token.trim())
}

/// 记录扩展在请求头里上报的插件版本；没有该头（旧扩展）时保留上一次的值。
fn record_extension(headers: &[(String, String)], state: &ServerState) {
    let Some(version) = header(headers, EXTENSION_VERSION_HEADER) else {
        return;
    };
    let version = version.trim();
    if version.is_empty() || version.len() > MAX_EXTENSION_VERSION_LEN {
        return;
    }
    let mut info = state
        .extension
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    info.version = Some(version.to_string());
    info.seen_at = Some(std::time::SystemTime::now());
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
     Access-Control-Allow-Headers: Authorization, Content-Type, X-Fullfold-Meta, X-Fullfold-Extension\r\n\
     Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
     Access-Control-Allow-Private-Network: true\r\n\
     Cache-Control: no-store\r\n"
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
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
        _ => "Error",
    }
}
