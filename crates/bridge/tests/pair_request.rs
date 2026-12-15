//! 方案 A 自动匹配：请求创建 / 审批 / 拒绝 / 超时 / 防重复 / CSRF 防护 / 双版本隔离。

mod common;

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use fullfold_bridge::{
    BridgeConfig, BridgeStatus, PairRequestInfo, PairRequestSink, StatusProvider, start,
    token_path_for,
};
use serde_json::{Value, json};

use common::request;

const EXT_HEADERS: &[(&str, &str)] = &[
    ("Origin", "chrome-extension://abcdefghijklmnop"),
    ("X-Fullfold-Browser", "chrome"),
];

fn status_provider() -> Arc<dyn StatusProvider> {
    Arc::new(|| BridgeStatus {
        library: Some("lib-auto".to_string()),
        inbox: 0,
        ..Default::default()
    })
}

fn start_auto(
    ttl: Duration,
    cooldown: Duration,
    sink: Option<Arc<dyn PairRequestSink>>,
) -> fullfold_bridge::BridgeHandle {
    let (tx, _rx) = mpsc::channel();
    let mut config = BridgeConfig::new("123456", tx, status_provider())
        .with_bind_addr("127.0.0.1:0".parse().unwrap())
        .with_pair_request_ttl(ttl)
        .with_pair_request_cooldown(cooldown);
    if let Some(sink) = sink {
        config = config.with_pair_request_sink(sink);
    }
    start(config).expect("启动桥失败")
}

fn create_request(
    addr: std::net::SocketAddr,
    request_id: &str,
    browser: &str,
    headers: &[(&str, &str)],
) -> (u16, Value) {
    let body = serde_json::to_vec(&json!({
        "request_id": request_id,
        "browser": browser,
        "extension_version": "0.2.7",
    }))
    .unwrap();
    common::request_with_extra_headers(addr, "POST", "/v1/pair/request", headers, Some(&body))
}

fn poll_request(
    addr: std::net::SocketAddr,
    request_id: &str,
    headers: &[(&str, &str)],
) -> (u16, Value) {
    common::request_with_extra_headers(
        addr,
        "GET",
        &format!("/v1/pair/request/{request_id}"),
        headers,
        None,
    )
}

struct RecordingSink {
    seen: Arc<Mutex<Vec<PairRequestInfo>>>,
}

impl PairRequestSink for RecordingSink {
    fn on_pair_request(&self, request: &PairRequestInfo) {
        self.seen.lock().unwrap().push(request.clone());
    }
}

#[test]
fn request_approve_issues_token_records_browser_and_is_idempotent() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handle = start_auto(
        Duration::from_secs(60),
        Duration::from_millis(10),
        Some(Arc::new(RecordingSink { seen: seen.clone() })),
    );
    let addr = handle.addr();

    let (status, body) = create_request(addr, "req-approve-0001", "Chrome", EXT_HEADERS);
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["status"], "pending");
    assert_eq!(body["request_id"], "req-approve-0001");

    let pending = handle.pending_pair_request().expect("应有一条待确认请求");
    assert_eq!(pending.request_id, "req-approve-0001");
    assert_eq!(pending.browser, "chrome");
    assert_eq!(pending.extension_version.as_deref(), Some("0.2.7"));
    assert!(pending.expires_in > Duration::from_secs(50));

    // 同一 request_id 重试是幂等的：不重复通知桌面端。
    let (status, body) = create_request(addr, "req-approve-0001", "Chrome", EXT_HEADERS);
    assert_eq!(status, 202, "{body}");
    assert_eq!(seen.lock().unwrap().len(), 1, "幂等重试不能重复弹确认条");

    let (status, body) = poll_request(addr, "req-approve-0001", EXT_HEADERS);
    assert_eq!(status, 200);
    assert_eq!(body["status"], "pending");

    handle
        .approve_pair_request("req-approve-0001")
        .expect("允许应当成功");
    assert!(handle.pending_pair_request().is_none(), "允许后确认条应消失");

    let (status, body) = poll_request(addr, "req-approve-0001", EXT_HEADERS);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "approved");
    let token = body["token"].as_str().expect("允许后轮询必须拿到 token");
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));

    // 签发的 token 可立即访问需要鉴权的接口。
    let (status, body) = request(addr, "GET", "/v1/status", Some(token), None);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["library"], "lib-auto");

    // 允许时记录了浏览器与插件版本，设置页可展示。
    let info = handle.extension_info();
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.7"));

    // 已经处理过的请求不能再次批准或拒绝。
    assert!(handle.approve_pair_request("req-approve-0001").is_err());
    assert!(handle.reject_pair_request("req-approve-0001").is_err());
    // 幂等重试在终态仍返回 pending 语义的 202，但轮询读到 approved，不会重复签发。
    let (status, _) = create_request(addr, "req-approve-0001", "Chrome", EXT_HEADERS);
    assert_eq!(status, 202);
    assert_eq!(seen.lock().unwrap().len(), 1);
    let (_, body) = poll_request(addr, "req-approve-0001", EXT_HEADERS);
    assert_eq!(body["token"], token);
}

#[test]
fn reject_prevents_token_issuance_and_poll_reports_rejected() {
    let handle = start_auto(Duration::from_secs(60), Duration::from_millis(0), None);
    let addr = handle.addr();
    let (status, _) = create_request(addr, "req-reject-0001", "edge", EXT_HEADERS);
    assert_eq!(status, 202);

    handle
        .reject_pair_request("req-reject-0001")
        .expect("拒绝应当成功");
    assert!(handle.pending_pair_request().is_none());
    assert!(handle.approve_pair_request("req-reject-0001").is_err());

    let (status, body) = poll_request(addr, "req-reject-0001", EXT_HEADERS);
    assert_eq!(status, 200);
    assert_eq!(body["status"], "rejected");
    assert!(body.get("token").is_none(), "拒绝绝不能下发 token");
    let (status, _) = request(addr, "GET", "/v1/status", Some("deadbeef"), None);
    assert_eq!(status, 401);
}

#[test]
fn expired_request_disappears_and_poll_reports_expired() {
    let handle = start_auto(Duration::from_millis(250), Duration::from_millis(0), None);
    let addr = handle.addr();
    let (status, _) = create_request(addr, "req-expire-0001", "chrome", EXT_HEADERS);
    assert_eq!(status, 202);
    assert!(handle.pending_pair_request().is_some());

    thread::sleep(Duration::from_millis(350));
    assert!(handle.pending_pair_request().is_none(), "超时后确认条应自动失效");
    assert!(handle.approve_pair_request("req-expire-0001").is_err());
    assert!(handle.reject_pair_request("req-expire-0001").is_err());

    let (status, body) = poll_request(addr, "req-expire-0001", EXT_HEADERS);
    assert_eq!(status, 200);
    assert_eq!(body["status"], "expired");

    // 过期后新请求可以创建（不残留旧槽位）。
    let (status, body) = create_request(addr, "req-expire-0002", "chrome", EXT_HEADERS);
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["status"], "pending");
}

#[test]
fn single_pending_slot_and_cooldown_rate_limit() {
    let handle = start_auto(Duration::from_secs(60), Duration::from_millis(800), None);
    let addr = handle.addr();
    let (status, _) = create_request(addr, "req-slot-0001", "chrome", EXT_HEADERS);
    assert_eq!(status, 202);

    // 同一时间只允许一条待确认：不同 request_id 直接被拒绝。
    let (status, body) = create_request(addr, "req-slot-0002", "chrome", EXT_HEADERS);
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "pair_request_pending");
    assert_eq!(
        handle.pending_pair_request().unwrap().request_id,
        "req-slot-0001",
        "被拒请求不能顶掉正在等待的请求"
    );

    // 处理掉当前请求后，冷却期内连发新请求会被限流。
    handle.reject_pair_request("req-slot-0001").unwrap();
    let (status, body) = create_request(addr, "req-slot-0003", "chrome", EXT_HEADERS);
    assert_eq!(status, 429, "{body}");
    assert_eq!(body["error"], "rate_limited");

    thread::sleep(Duration::from_millis(950));
    let (status, body) = create_request(addr, "req-slot-0004", "chrome", EXT_HEADERS);
    assert_eq!(status, 202, "{body}");
    assert_eq!(handle.pending_pair_request().unwrap().request_id, "req-slot-0004");
}

#[test]
fn csrf_guard_rejects_web_origins_and_missing_client_header() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handle = start_auto(
        Duration::from_secs(60),
        Duration::from_millis(0),
        Some(Arc::new(RecordingSink { seen: seen.clone() })),
    );
    let addr = handle.addr();

    // 普通网页 Origin，即使伪造自定义客户端头也必须拒绝。
    let (status, body) = create_request(
        addr,
        "req-csrf-0001",
        "chrome",
        &[
            ("Origin", "https://evil.example"),
            ("X-Fullfold-Client", "extension"),
        ],
    );
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"], "forbidden_origin");

    // 没有 Origin 且没有显式扩展请求头（网页表单 / script 标签）：拒绝。
    let (status, body) = create_request(addr, "req-csrf-0002", "chrome", &[]);
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"], "forbidden_origin");

    let (status, body) = create_request(
        addr,
        "req-csrf-0003",
        "chrome",
        &[("Origin", "null"), ("X-Fullfold-Client", "extension")],
    );
    assert_eq!(status, 403, "{body}");

    // 网页不能轮询请求状态（否则能偷走等待中的 token）。
    let (status, body) = poll_request(
        addr,
        "req-csrf-0001",
        &[("Origin", "https://evil.example")],
    );
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"], "forbidden_origin");

    assert!(handle.pending_pair_request().is_none(), "被拒请求绝不能建槽");
    assert!(seen.lock().unwrap().is_empty(), "被拒请求不能触发桌面端确认条");

    // 非浏览器客户端显式声明 extension 请求头可创建（联调 / 自动化用）。
    let (status, body) = create_request(
        addr,
        "req-client-0001",
        "chrome",
        &[("X-Fullfold-Client", "extension")],
    );
    assert_eq!(status, 202, "{body}");
    // 轮询同样需要显式请求头。
    let (status, _) = poll_request(addr, "req-client-0001", &[]);
    assert_eq!(status, 403);
    let (status, body) = poll_request(
        addr,
        "req-client-0001",
        &[("X-Fullfold-Client", "extension")],
    );
    assert_eq!(status, 200);
    assert_eq!(body["status"], "pending");

    // 标准扩展 Origin 直接被接受。
    let (status, _) = create_request(
        addr,
        "req-client-0001",
        "chrome",
        &[("Origin", "chrome-extension://abcdefghijklmnop")],
    );
    assert_eq!(status, 202);
}

#[test]
fn request_validation_errors_and_six_digit_pairing_still_works() {
    let handle = start_auto(Duration::from_secs(60), Duration::from_millis(0), None);
    let addr = handle.addr();

    let (status, body) = create_request(addr, "short", "chrome", EXT_HEADERS);
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"], "bad_request_id");

    let (status, body) = create_request(addr, "req-bad/char-01", "chrome", EXT_HEADERS);
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"], "bad_request_id");

    let (status, body) = create_request(addr, "req-bad-browser-1", "../evil", EXT_HEADERS);
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"], "bad_browser");

    let huge = vec![b' '; 4096];
    let (status, body) =
        common::request_with_extra_headers(addr, "POST", "/v1/pair/request", EXT_HEADERS, Some(&huge));
    assert_eq!(status, 413, "{body}");
    assert_eq!(body["error"], "too_large");

    let (status, _) = poll_request(addr, "req-missing-0001", EXT_HEADERS);
    assert_eq!(status, 404);

    // 原 6 位配对码接口 100% 兼容，自动配对待确认时也照常可用。
    let (status, _) = create_request(addr, "req-compat-0001", "chrome", EXT_HEADERS);
    assert_eq!(status, 202);
    let (status, body) = common::pair(addr, "123456");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["token"].as_str().unwrap().len(), 64);
}

#[test]
fn release_and_dev_bridges_isolate_requests_tokens_and_editions() {
    let (tx_r, _rx_r) = mpsc::channel();
    let release = start(
        BridgeConfig::new("123456", tx_r, status_provider())
            .with_bind_addr("127.0.0.1:0".parse().unwrap())
            .with_edition("release")
            .with_pair_request_cooldown(Duration::from_millis(0)),
    )
    .expect("启动正式版桥失败");
    let (tx_d, _rx_d) = mpsc::channel();
    let dev_tmp = tempfile::tempdir().unwrap();
    let dev_token_path = token_path_for(dev_tmp.path());
    let dev = start(
        BridgeConfig::new("654321", tx_d, status_provider())
            .with_bind_addr("127.0.0.1:0".parse().unwrap())
            .with_edition("dev")
            .with_token_path(&dev_token_path)
            .with_pair_request_cooldown(Duration::from_millis(0)),
    )
    .expect("启动开发版桥失败");
    assert_ne!(release.addr().port(), dev.addr().port());

    let (_, health_r) = request(release.addr(), "GET", "/v1/health", None, None);
    let (_, health_d) = request(dev.addr(), "GET", "/v1/health", None, None);
    assert_eq!(health_r["edition"], "release");
    assert_eq!(health_d["edition"], "dev");

    // 只剩开发版在线时，请求只落到开发版；正式版不受影响。
    let (status, _) = create_request(release.addr(), "req-release-0001", "chrome", EXT_HEADERS);
    assert_eq!(status, 202);
    let (status, _) = create_request(dev.addr(), "req-dev-0001", "edge", EXT_HEADERS);
    assert_eq!(status, 202);
    assert_eq!(
        release.pending_pair_request().unwrap().request_id,
        "req-release-0001"
    );
    assert_eq!(
        dev.pending_pair_request().unwrap().request_id,
        "req-dev-0001"
    );

    // 各自审批只签发各自存储里的 token，互不覆盖、互不通用。
    release.approve_pair_request("req-release-0001").unwrap();
    dev.approve_pair_request("req-dev-0001").unwrap();
    let (_, poll_r) = poll_request(release.addr(), "req-release-0001", EXT_HEADERS);
    let (_, poll_d) = poll_request(dev.addr(), "req-dev-0001", EXT_HEADERS);
    let token_r = poll_r["token"].as_str().unwrap();
    let token_d = poll_d["token"].as_str().unwrap();
    assert_ne!(token_r, token_d);
    let (status, _) = request(release.addr(), "GET", "/v1/status", Some(token_r), None);
    assert_eq!(status, 200);
    let (status, _) = request(dev.addr(), "GET", "/v1/status", Some(token_d), None);
    assert_eq!(status, 200);
    let (status, _) = request(release.addr(), "GET", "/v1/status", Some(token_d), None);
    assert_eq!(status, 401, "开发版 token 不能访问正式版");
    let (status, _) = request(dev.addr(), "GET", "/v1/status", Some(token_r), None);
    assert_eq!(status, 401, "正式版 token 不能访问开发版");
    assert!(dev_token_path.is_file(), "开发版 token 独立落盘");
}
