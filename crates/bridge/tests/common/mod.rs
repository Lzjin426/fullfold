#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde_json::{Value, json};
use fullfold_bridge::{
    BridgeConfig, BridgeHandle, BridgeStatus, CaptureRequest, StatusProvider, start,
};

pub fn start_bridge(
    library: Option<&str>,
    token_path: Option<PathBuf>,
    capture_tx: Sender<CaptureRequest>,
    ttl: Option<Duration>,
) -> BridgeHandle {
    start_bridge_with_edition(library, token_path, capture_tx, ttl, None)
}

pub fn start_bridge_with_edition(
    library: Option<&str>,
    token_path: Option<PathBuf>,
    capture_tx: Sender<CaptureRequest>,
    ttl: Option<Duration>,
    edition: Option<&str>,
) -> BridgeHandle {
    let library = library.map(ToOwned::to_owned);
    let status: Arc<dyn StatusProvider> = Arc::new(move || BridgeStatus {
        library: library.clone(),
        inbox: 12,
        ..Default::default()
    });
    let mut config = BridgeConfig::new("123456", capture_tx, status)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)));
    if let Some(path) = token_path {
        config = config.with_token_path(path);
    }
    if let Some(ttl) = ttl {
        config = config.with_pair_code_ttl(ttl);
    }
    if let Some(edition) = edition {
        config = config.with_edition(edition);
    }
    start(config).unwrap()
}

pub fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&[u8]>,
) -> (u16, Value) {
    let (status, _, body) = request_with_headers(addr, method, path, token, body);
    (status, body)
}

pub fn request_with_headers(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&[u8]>,
) -> (u16, Vec<(String, String)>, Value) {
    request_declared_with_headers(
        addr,
        method,
        path,
        token,
        body.map(|body| body.len()).unwrap_or(0),
        body.unwrap_or(&[]),
    )
}

#[allow(dead_code)]
pub fn request_declared(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    content_length: usize,
    body: &[u8],
) -> (u16, Value) {
    let (status, _, body) =
        request_declared_with_headers(addr, method, path, token, content_length, body);
    (status, body)
}

pub fn request_declared_with_headers(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    content_length: usize,
    body: &[u8],
) -> (u16, Vec<(String, String)>, Value) {
    let mut stream = TcpStream::connect(addr).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(token) = token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if method == "POST" {
        head.push_str(&format!("Content-Length: {content_length}\r\n"));
    }
    head.push_str("Content-Type: application/json\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    if !body.is_empty() {
        stream.write_all(body).unwrap();
    }
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let value = serde_json::from_str(body).unwrap_or(Value::Null);
    (status, headers, value)
}

pub fn pair(addr: SocketAddr, code: &str) -> (u16, Value) {
    let body = serde_json::to_vec(&json!({"code": code})).unwrap();
    request(addr, "POST", "/v1/pair", None, Some(&body))
}

pub fn token(addr: SocketAddr) -> String {
    let (status, body) = pair(addr, "123456");
    assert_eq!(status, 200, "{body}");
    body["token"].as_str().unwrap().to_string()
}

/// 带任意额外请求头的最小请求；用于 Origin / X-Fullfold-Client 等安全头回归。
pub fn request_with_extra_headers(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    for (name, value) in extra_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if method == "POST" {
        let body = body.unwrap_or(&[]);
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("Content-Type: application/json\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    if let Some(body) = body {
        stream.write_all(body).unwrap();
    }
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let value = serde_json::from_str(body).unwrap_or(Value::Null);
    (status, value)
}
