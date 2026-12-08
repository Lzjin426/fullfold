mod common;

use std::fs;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use fullfold_bridge::{BridgeConfig, BridgeStatus, StatusProvider, start, token_path_for};

use common::{pair, request, start_bridge, token};

#[test]
fn health_pair_status_and_persistence() {
    let tmp = tempfile::tempdir().unwrap();
    let path = token_path_for(tmp.path());
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), Some(path.clone()), tx, None);
    let addr = handle.addr();

    let (status, body) = request(addr, "GET", "/v1/health", None, None);
    assert_eq!(status, 200);
    assert_eq!(body["app"], "fullfold");
    assert_eq!(body["protocol"], 3);
    assert_eq!(body["library"], "lib1");
    assert_eq!(body["inbox"], 12);
    // 默认关闭：扩展据此零开销门控。
    assert_eq!(body["video_capture_enabled"], false);

    let (status, body) = request(addr, "GET", "/v1/status", Some("deadbeef"), None);
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_token");

    let (status, body) = pair(addr, "000000");
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_code");

    let token = token(addr);
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(path.is_file());
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(
        saved["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == &json!(token))
    );

    let (status, body) = request(addr, "GET", "/v1/status", Some(&token), None);
    assert_eq!(status, 200);
    assert_eq!(body["library"], "lib1");
    assert_eq!(body["inbox"], 12);
    assert_eq!(body["video_capture_enabled"], false);
    assert!(body["version"].is_string());

    // 配对码一次性。
    let (status, body) = pair(addr, "123456");
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_code");

    // 刷新配对码后，新码可再次配对。
    let new_code = handle.refresh_pair_code();
    assert_eq!(new_code.len(), 6);
    let (status, _) = pair(addr, &new_code);
    assert_eq!(status, 200);

    drop(handle);
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), Some(path), tx, None);
    let (status, body) = request(handle.addr(), "GET", "/v1/status", Some(&token), None);
    assert_eq!(status, 200, "重启后旧 token 仍有效：{body}");
}

#[test]
fn pair_code_expiration() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, Some(Duration::from_millis(30)));
    thread::sleep(Duration::from_millis(80));
    let (status, body) = pair(handle.addr(), "123456");
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_code");
}

#[test]
fn no_library_health_status_and_capture() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(None, None, tx, None);
    let addr = handle.addr();
    let (status, body) = request(addr, "GET", "/v1/health", None, None);
    assert_eq!(status, 200);
    assert!(body["library"].is_null());

    let token = token(addr);
    let (status, body) = request(addr, "GET", "/v1/status", Some(&token), None);
    assert_eq!(status, 200);
    assert!(body["library"].is_null());

    let body = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://example.com", "title": "x"},
        "images": []
    }))
    .unwrap();
    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 409);
    assert_eq!(body["error"], "no_library");
    assert!(rx.try_recv().is_err(), "无库时不应向 app 发捕获请求");
}

#[test]
fn default_bind_uses_documented_port_range() {
    let (tx, _rx) = mpsc::channel();
    let status: Arc<dyn StatusProvider> = Arc::new(|| BridgeStatus::default());
    let handle = start(BridgeConfig::new("123456", tx, status)).unwrap();
    let port = handle.addr().port();
    assert!(
        (fullfold_bridge::PORT_RANGE_START..=fullfold_bridge::PORT_RANGE_END).contains(&port),
        "实际端口 {port} 不在 47800–47809"
    );
}
