//! 插件版本头上报：`X-Fullfold-Extension` 的桥侧记录与向后兼容。

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use fullfold_bridge::{CaptureReport, CaptureRequest};
use serde_json::json;

use common::{start_bridge, token};

/// 原始 HTTP 请求：支持附加自定义请求头，返回完整响应文本。
fn raw_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(token) = token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    for (name, value) in extra_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let body = body.unwrap_or(&[]);
    if method == "POST" {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("Content-Type: application/json\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    if !body.is_empty() {
        stream.write_all(body).unwrap();
    }
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    String::from_utf8_lossy(&response).into_owned()
}

fn status_code(response: &str) -> u16 {
    response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

#[test]
fn records_extension_version_header_across_routes() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);

    // 只有旧插件（不带版本头）连接过：未知，不冒充任何版本。
    let info = handle.extension_info();
    assert_eq!(info.version, None);
    assert_eq!(info.seen_at, None);
    let response = raw_request(addr, "GET", "/v1/status", Some(&token), &[], None);
    assert_eq!(status_code(&response), 200);
    assert_eq!(
        handle.extension_info().version,
        None,
        "旧插件不带头时保持未知"
    );
    assert!(handle.extension_info().seen_at.is_none());

    // /v1/status 带头：记录版本与时间。
    let response = raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(&token),
        &[("X-Fullfold-Extension", "0.2.0")],
        None,
    );
    assert_eq!(status_code(&response), 200);
    let info = handle.extension_info();
    assert_eq!(info.version.as_deref(), Some("0.2.0"));
    assert!(info.seen_at.is_some());

    // /v1/check 换成新版本：更新为最新一次上报。
    let response = raw_request(
        addr,
        "GET",
        "/v1/check?url=https%3A%2F%2Fexample.com%2Fpost",
        Some(&token),
        &[("X-Fullfold-Extension", "0.2.1")],
        None,
    );
    assert_eq!(status_code(&response), 200);
    assert_eq!(handle.extension_info().version.as_deref(), Some("0.2.1"));

    // /v1/capture 同样记录（捕获请求由 app 侧线程回执）。
    let worker_rx = rx;
    let worker = thread::spawn(move || {
        let CaptureRequest { payload: _, reply } =
            worker_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        reply
            .send(Ok(CaptureReport {
                accepted: 1,
                duplicates: 0,
                failed: vec![],
                items: vec![],
            }))
            .unwrap();
    });
    let payload = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://example.com/post", "title": "t", "site": "example.com"},
        "images": [{"url": "https://example.com/a.jpg", "alt": "A", "width": 10, "height": 20}]
    }))
    .unwrap();
    let response = raw_request(
        addr,
        "POST",
        "/v1/capture",
        Some(&token),
        &[("X-Fullfold-Extension", "0.2.2")],
        Some(&payload),
    );
    assert_eq!(status_code(&response), 200);
    worker.join().unwrap();
    assert_eq!(handle.extension_info().version.as_deref(), Some("0.2.2"));

    // 之后旧插件不带头再来：保留最近一次已知版本，不清空。
    let response = raw_request(addr, "GET", "/v1/status", Some(&token), &[], None);
    assert_eq!(status_code(&response), 200);
    assert_eq!(handle.extension_info().version.as_deref(), Some("0.2.2"));
}

#[test]
fn cors_preflight_allows_extension_version_header() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let response = raw_request(
        handle.addr(),
        "OPTIONS",
        "/v1/status",
        None,
        &[
            ("Origin", "chrome-extension://abcdefghijklmnop"),
            ("Access-Control-Request-Method", "GET"),
            (
                "Access-Control-Request-Headers",
                "authorization, x-fullfold-extension",
            ),
        ],
        None,
    );
    assert_eq!(status_code(&response), 204);
    assert!(
        response
            .to_ascii_lowercase()
            .contains("x-fullfold-extension"),
        "预检必须放行 X-Fullfold-Extension，否则浏览器会拦掉状态请求：{response}"
    );
}
