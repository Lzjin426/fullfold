mod common;

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::json;

use common::{pair, request, request_with_headers, start_bridge, start_bridge_with_lockout, token};

fn header<'a>(headers: &'a [(String, String)], name: &str) -> &'a str {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .unwrap_or_else(|| panic!("missing header {name}"))
}

fn assert_cors(headers: &[(String, String)]) {
    assert_eq!(header(headers, "access-control-allow-origin"), "*");
    assert_eq!(
        header(headers, "access-control-allow-headers"),
        "Authorization, Content-Type, X-Fullfold-Meta"
    );
    assert_eq!(
        header(headers, "access-control-allow-methods"),
        "GET, POST, OPTIONS"
    );
    assert_eq!(
        header(headers, "access-control-allow-private-network"),
        "true"
    );
    assert_eq!(header(headers, "cache-control"), "no-store");
}

#[test]
fn cors_headers_cover_preflight_401_and_200() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();

    let (status, headers, body) = request_with_headers(addr, "OPTIONS", "/v1/capture", None, None);
    assert_eq!(status, 204);
    assert!(body.is_null());
    assert_cors(&headers);

    let (status, headers, body) = request_with_headers(addr, "GET", "/v1/status", None, None);
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_token");
    assert_cors(&headers);

    let token = token(addr);
    let (status, headers, body) =
        request_with_headers(addr, "GET", "/v1/status", Some(&token), None);
    assert_eq!(status, 200);
    assert_eq!(body["library"], "lib1");
    assert_cors(&headers);
}

#[test]
fn pair_locks_after_five_failures_then_expires() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge_with_lockout(
        Some("lib1"),
        None,
        tx,
        None,
        Some(Duration::from_millis(500)),
    );
    let addr = handle.addr();
    let token = token(addr);
    handle.set_pair_code("654321").unwrap();

    for _ in 0..5 {
        let (status, body) = pair(addr, "000000");
        assert_eq!(status, 401);
        assert_eq!(body["error"], "bad_code");
    }

    let body = serde_json::to_vec(&json!({"code": "000000"})).unwrap();
    let (status, headers, body) = request_with_headers(addr, "POST", "/v1/pair", None, Some(&body));
    assert_eq!(status, 429);
    assert_eq!(body["error"], "too_many_attempts");
    assert_cors(&headers);

    let (status, body) = request(addr, "GET", "/v1/health", None, None);
    assert_eq!(status, 200);
    assert_eq!(body["library"], "lib1");
    let (status, _body) = request(addr, "GET", "/v1/status", Some(&token), None);
    assert_eq!(status, 200);

    thread::sleep(Duration::from_millis(700));
    let (status, body) = pair(addr, "654321");
    assert_eq!(status, 200);
    assert!(body["token"].as_str().unwrap().len() == 64);
}
