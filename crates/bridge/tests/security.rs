mod common;

use std::sync::mpsc;

use common::{pair, request, request_with_headers, start_bridge, start_bridge_with_edition, token};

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
        "Authorization, Content-Type, X-Fullfold-Meta, X-Fullfold-Extension, X-Fullfold-Browser, X-Fullfold-Client"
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
fn repeated_wrong_codes_always_report_bad_code() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);
    handle.set_pair_code("654321").unwrap();

    // 连错 8 次（覆盖原「5 次锁定」阈值）：每次都必须是 401 bad_code，绝不出现 429。
    let wrong_body = br#"{"code":"000000"}"#.as_slice();
    for attempt in 1..=8 {
        let (status, headers, body) =
            request_with_headers(addr, "POST", "/v1/pair", None, Some(wrong_body));
        assert_eq!(status, 401, "第 {attempt} 次错误配对不能被锁定：{body}");
        assert_eq!(body["error"], "bad_code");
        assert_cors(&headers);
    }

    // 错误次数不锁定：正确码照样能配对，且仍然是一次性的。
    let (status, body) = pair(addr, "654321");
    assert_eq!(status, 200);
    assert_eq!(body["token"].as_str().unwrap().len(), 64);
    let (status, body) = pair(addr, "654321");
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_code");

    // 已有令牌与健康检查不受错误尝试影响。
    let (status, body) = request(addr, "GET", "/v1/health", None, None);
    assert_eq!(status, 200);
    assert_eq!(body["library"], "lib1");
    let (status, _body) = request(addr, "GET", "/v1/status", Some(&token), None);
    assert_eq!(status, 200);
}

#[test]
fn health_reports_release_edition_by_default() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let (status, body) = request(handle.addr(), "GET", "/v1/health", None, None);
    assert_eq!(status, 200);
    assert_eq!(body["edition"], "release");
}

#[test]
fn health_reports_dev_edition_when_configured() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge_with_edition(Some("lib1"), None, tx, None, Some("dev"));
    let (status, body) = request(handle.addr(), "GET", "/v1/health", None, None);
    assert_eq!(status, 200);
    assert_eq!(body["edition"], "dev");
}
