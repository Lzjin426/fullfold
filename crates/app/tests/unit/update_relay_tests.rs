//! 更新检查中转优先 + 失败自动静默回退 GitHub 的 mock HTTP 测试（由 `crates/app/src/update.rs` 内嵌挂载）。

use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
struct Route {
    status: u16,
    body: Vec<u8>,
}

impl Route {
    fn ok(body: String) -> Self {
        Self {
            status: 200,
            body: body.into_bytes(),
        }
    }
    fn status(code: u16, body: &str) -> Self {
        Self {
            status: code,
            body: body.as_bytes().to_vec(),
        }
    }
}

#[derive(Clone)]
struct Captured {
    path: String,
    headers: HashMap<String, String>,
}

struct MockServer {
    port: u16,
    stop: Arc<AtomicBool>,
    captured: Arc<std::sync::Mutex<Vec<Captured>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(build: F) -> Self
    where
        F: FnOnce(u16) -> Vec<(String, Route)> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("mock 绑定失败");
        let port = listener.local_addr().unwrap().port();
        let routes = build(port);
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured_thread = captured.clone();
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut request_line = String::new();
                        if reader.read_line(&mut request_line).is_err() {
                            continue;
                        }
                        let path = request_line
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/")
                            .to_string();
                        let mut headers = HashMap::new();
                        loop {
                            let mut line = String::new();
                            match reader.read_line(&mut line) {
                                Ok(0) => break,
                                Ok(_) if line == "\r\n" || line == "\n" => break,
                                Ok(_) => {
                                    if let Some((name, value)) = line.split_once(':') {
                                        headers.insert(
                                            name.trim().to_ascii_lowercase(),
                                            value.trim().to_string(),
                                        );
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        captured_thread.lock().unwrap().push(Captured {
                            path: path.clone(),
                            headers,
                        });
                        let route = routes.iter().find(|(p, _)| *p == path).map(|(_, r)| r);
                        let (status, body) = route
                            .map(|r| (r.status, r.body.as_slice()))
                            .unwrap_or((404, b"not found".as_slice()));
                        let reason = match status {
                            200 => "200 OK",
                            500 => "500 Internal Server Error",
                            _ => "404 Not Found",
                        };
                        let head = format!(
                            "HTTP/1.1 {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body);
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            stop,
            captured,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn captured(&self) -> Vec<Captured> {
        self.captured.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn release_body(port: u16, tag: &str) -> String {
    format!(
        r#"{{"tag_name":"{tag}","html_url":"https://example.invalid/releases/{tag}","body":"notes","published_at":"2026-12-01T00:00:00Z","assets":[{{"name":"Fullfold-{tag}-windows-x64-setup.exe","browser_download_url":"http://127.0.0.1:{port}/download/setup.exe","size":100}},{{"name":"SHA256SUMS.txt","browser_download_url":"http://127.0.0.1:{port}/download/SHA256SUMS.txt","size":64}}]}}"#
    )
}

fn dead_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}/dead")
}

#[test]
fn relay_headers_are_minimal_and_deterministic() {
    let headers = relay_headers("0.1.1", Target::MacosArm64);
    let map: HashMap<&str, &str> = headers
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect();
    assert_eq!(map.get("X-Fullfold-Version"), Some(&"0.1.1"));
    assert_eq!(map.get("X-Fullfold-OS"), Some(&"macos"));
    assert_eq!(map.get("X-Fullfold-Arch"), Some(&"aarch64"));

    let headers = relay_headers("0.1.1", Target::WindowsX64);
    let map: HashMap<&str, &str> = headers
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect();
    assert_eq!(map.get("X-Fullfold-OS"), Some(&"windows"));
    assert_eq!(map.get("X-Fullfold-Arch"), Some(&"x86_64"));
    assert_eq!(headers.len(), 3, "只发版本/系统/架构三个头，绝不含 install_id");
}

#[test]
fn relay_success_returns_directly_without_fallback() {
    let server = MockServer::start(|port| {
        vec![
            ("/relay".into(), Route::ok(release_body(port, "v9.9.9"))),
            ("/fallback".into(), Route::ok(release_body(port, "v8.8.8"))),
        ]
    });
    let offer = check_with_fallback(
        &server.url("/relay"),
        &server.url("/fallback"),
        "0.1.0",
        Target::WindowsX64,
    )
    .expect("中转成功应返回结果")
    .expect("应发现新版本");
    assert_eq!(offer.version, "9.9.9");
    let requests = server.captured();
    assert_eq!(requests.len(), 1, "中转成功不得请求回退地址");
    assert_eq!(requests[0].path, "/relay");
    assert_eq!(requests[0].headers.get("x-fullfold-version").map(String::as_str), Some("0.1.0"));
    assert_eq!(requests[0].headers.get("x-fullfold-os").map(String::as_str), Some("windows"));
    assert_eq!(requests[0].headers.get("x-fullfold-arch").map(String::as_str), Some("x86_64"));
    assert!(
        !requests[0].headers.keys().any(|name| name.contains("install")),
        "中转请求头不得出现 install_id：{:?}",
        requests[0].headers
    );
}

#[test]
fn relay_500_bad_json_or_unreachable_falls_back_to_github() {
    // 中转 500 → 回退成功。
    let server = MockServer::start(|port| {
        vec![
            ("/relay".into(), Route::status(500, "upstream down")),
            ("/fallback".into(), Route::ok(release_body(port, "v8.8.8"))),
        ]
    });
    let offer = check_with_fallback(
        &server.url("/relay"),
        &server.url("/fallback"),
        "0.1.0",
        Target::WindowsX64,
    )
    .expect("回退应成功")
    .expect("应发现新版本");
    assert_eq!(offer.version, "8.8.8");
    let paths: Vec<String> = server.captured().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/relay", "/fallback"]);

    // 中转返回非法 JSON → 回退成功。
    let server = MockServer::start(|port| {
        vec![
            ("/relay".into(), Route::ok("<html>not json</html>".into())),
            ("/fallback".into(), Route::ok(release_body(port, "v8.8.8"))),
        ]
    });
    let offer = check_with_fallback(
        &server.url("/relay"),
        &server.url("/fallback"),
        "0.1.0",
        Target::WindowsX64,
    )
    .expect("坏 JSON 应回退成功")
    .expect("应发现新版本");
    assert_eq!(offer.version, "8.8.8");

    // 中转返回 JSON 但缺少必需字段（非法 release）→ 回退成功。
    let server = MockServer::start(|port| {
        vec![
            ("/relay".into(), Route::ok(r#"{"assets":[]}"#.into())),
            ("/fallback".into(), Route::ok(release_body(port, "v8.8.8"))),
        ]
    });
    let offer = check_with_fallback(
        &server.url("/relay"),
        &server.url("/fallback"),
        "0.1.0",
        Target::WindowsX64,
    )
    .expect("非法 release 应回退成功")
    .expect("应发现新版本");
    assert_eq!(offer.version, "8.8.8");

    // 中转连接失败（端口不可达）→ 回退成功。
    let server = MockServer::start(|port| {
        vec![("/fallback".into(), Route::ok(release_body(port, "v8.8.8")))]
    });
    let offer = check_with_fallback(
        &dead_url(),
        &server.url("/fallback"),
        "0.1.0",
        Target::WindowsX64,
    )
    .expect("中转断网应回退成功")
    .expect("应发现新版本");
    assert_eq!(offer.version, "8.8.8");
}

#[test]
fn both_relay_and_github_down_fail_gracefully() {
    let err = check_with_fallback(
        &dead_url(),
        &dead_url(),
        "0.1.0",
        Target::WindowsX64,
    )
    .expect_err("两边都断网应优雅返回错误而不是崩溃");
    assert!(!err.trim().is_empty());

    // 中转 500 + 回退坏 JSON 同样优雅失败（不会 panic）。
    let server = MockServer::start(|_| {
        vec![
            ("/relay".into(), Route::status(500, "down")),
            ("/fallback".into(), Route::ok("not json".into())),
        ]
    });
    assert!(check_with_fallback(
        &server.url("/relay"),
        &server.url("/fallback"),
        "0.1.0",
        Target::WindowsX64,
    )
    .is_err());
    // 手动检查失败时用户能看到错误，自动检查由调用方静默降级为 Idle。
}
