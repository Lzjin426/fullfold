//! 插件版本头上报：`X-Fullfold-Extension` / `X-Fullfold-Browser` 的桥侧记录与向后兼容。

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use fullfold_bridge::{
    BridgeConfig, BridgeStatus, CaptureReport, CaptureRequest, StatusProvider, start,
};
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

    // 只有旧插件（不带版本头）连接过：该浏览器版本未知，不冒充任何版本。
    let info = handle.extension_info();
    assert!(info.browsers.is_empty());
    let response = raw_request(addr, "GET", "/v1/status", Some(&token), &[], None);
    assert_eq!(status_code(&response), 200);
    let info = handle.extension_info();
    assert_eq!(info.browsers.len(), 1, "无标识时按 other 归类");
    assert_eq!(info.browsers["other"].version, None);

    // /v1/status 带头：记录版本与时间。
    let response = raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.0"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        None,
    );
    assert_eq!(status_code(&response), 200);
    let info = handle.extension_info();
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.0"));

    // /v1/check 换成新版本：同一浏览器更新为最新一次上报。
    let response = raw_request(
        addr,
        "GET",
        "/v1/check?url=https%3A%2F%2Fexample.com%2Fpost",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.1"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        None,
    );
    assert_eq!(status_code(&response), 200);
    assert_eq!(
        handle.extension_info().browsers["chrome"].version.as_deref(),
        Some("0.2.1")
    );

    // /v1/capture 同样记录（捕获请求由 app 侧线程回执）。
    let worker_rx = rx;
    let worker = thread::spawn(move || {
        let CaptureRequest { payload: _, reply } =
            worker_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        reply
            .send(Ok(CaptureReport {
                accepted: 1,
                duplicates: 0,
                duplicate_skipped: 0,
                failed: vec![],
                items: vec![],
                warnings: vec![],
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
        &[
            ("X-Fullfold-Extension", "0.2.2"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        Some(&payload),
    );
    assert_eq!(status_code(&response), 200);
    worker.join().unwrap();
    assert_eq!(
        handle.extension_info().browsers["chrome"].version.as_deref(),
        Some("0.2.2")
    );

    // 之后同一浏览器的旧插件不带头再来：保留最近一次已知版本，不清空。
    let response = raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(&token),
        &[("X-Fullfold-Browser", "chrome")],
        None,
    );
    assert_eq!(status_code(&response), 200);
    assert_eq!(
        handle.extension_info().browsers["chrome"].version.as_deref(),
        Some("0.2.2")
    );
}

fn start_with_paths(
    code: &str,
    token_path: Option<std::path::PathBuf>,
    reports_path: std::path::PathBuf,
    capture_tx: mpsc::Sender<CaptureRequest>,
) -> fullfold_bridge::BridgeHandle {
    let status: Arc<dyn StatusProvider> = Arc::new(|| BridgeStatus {
        library: Some("lib1".to_string()),
        inbox: 0,
        ..Default::default()
    });
    let mut config = BridgeConfig::new(code, capture_tx, status)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_extension_reports_path(reports_path);
    if let Some(path) = token_path {
        config = config.with_token_path(path);
    }
    start(config).expect("启动桥失败")
}

fn pair_token(addr: SocketAddr, code: &str) -> String {
    let (status, body) = common::pair(addr, code);
    assert_eq!(status, 200, "{body}");
    body["token"].as_str().expect("配对响应缺少 token").to_string()
}

fn report(addr: SocketAddr, token: &str, browser: &str, version: &str) -> u16 {
    let response = raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(token),
        &[
            ("X-Fullfold-Extension", version),
            ("X-Fullfold-Browser", browser),
        ],
        None,
    );
    status_code(&response)
}

#[test]
fn remove_record_keeps_authorization_and_clear_all_resets_everything() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path.clone()), reports_file.clone(), tx);
    let addr = handle.addr();

    // 两条真实上报：Chrome 已最新、Safari 为旧版，各自持有独立 token。
    let chrome_token = token(addr);
    handle.set_pair_code("654321").unwrap();
    let safari_token = pair_token(addr, "654321");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.9"), 200);
    assert_eq!(report(addr, &safari_token, "safari", "0.2.6"), 200);
    let info = handle.extension_info();
    assert_eq!(info.browsers.len(), 2, "{info:?}");
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.9"));
    assert_eq!(info.browsers["safari"].version.as_deref(), Some("0.2.6"));
    assert_eq!(fullfold_bridge::load_extension_reports(&reports_file).len(), 2);
    assert!(handle.pair_code().used, "配对后的已连接状态");

    // 不存在的记录不得误报“已移除”。
    assert!(!handle.remove_extension_browser("firefox").expect("移除不存在记录应成功"));
    assert!(!fullfold_bridge::remove_extension_report(&reports_file, "firefox").expect("文件移除不存在记录应成功"));
    // 单删 Safari：只删历史记录，不撤销任何授权，Chrome 记录与其他信息不动。
    assert!(handle.remove_extension_browser("safari").expect("移除记录失败"));
    assert!(
        !handle.remove_extension_browser("safari").expect("重复移除应返回 false"),
        "已不存在的记录不得再报已移除"
    );
    let info = handle.extension_info();
    assert_eq!(info.browsers.len(), 1);
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.9"));
    assert!(handle.pair_code().used, "单删记录不影响连接状态");
    let persisted = fullfold_bridge::load_extension_reports(&reports_file);
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].browser, "chrome");

    // Chrome 旧凭据仍能通过真实剪藏请求。
    let worker = thread::spawn(move || {
        let CaptureRequest { payload: _, reply } =
            rx.recv_timeout(Duration::from_secs(5)).expect("桥未转交捕获请求");
        reply
            .send(Ok(CaptureReport {
                accepted: 1,
                ..Default::default()
            }))
            .expect("回执失败");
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
        Some(&chrome_token),
        &[
            ("X-Fullfold-Extension", "0.2.9"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        Some(&payload),
    );
    assert_eq!(status_code(&response), 200, "{response}");
    worker.join().unwrap();
    assert_eq!(
        handle.extension_info().browsers.len(),
        1,
        "Chrome 剪藏上报不应带回已移除的 Safari"
    );

    // 重载（模拟重启桥）：磁盘上只剩 Chrome。
    drop(handle);
    let (tx2, _rx2) = mpsc::channel();
    let reloaded = start_with_paths("111111", Some(token_path.clone()), reports_file.clone(), tx2);
    let info = reloaded.extension_info();
    assert_eq!(info.browsers.len(), 1, "重载后应只剩 Chrome：{info:?}");
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.9"));
    assert_eq!(
        report(reloaded.addr(), &chrome_token, "chrome", "0.2.9"),
        200,
        "单删记录后原 Chrome token 必须仍有效"
    );

    // 清除全部：所有旧凭据失效、内存与磁盘记录清空、可重复调用。
    reloaded.revoke_all_tokens().expect("清除全部失败");
    assert!(reloaded.extension_info().browsers.is_empty());
    assert!(fullfold_bridge::load_extension_reports(&reports_file).is_empty());
    assert!(
        token_file_tokens(&token_path).is_empty(),
        "清除后 token 文件必须为空，检测不得再判为已连接"
    );
    assert_eq!(report(reloaded.addr(), &chrome_token, "chrome", "0.2.9"), 401);
    assert_eq!(report(reloaded.addr(), &safari_token, "safari", "0.2.6"), 401);
    reloaded.revoke_all_tokens().expect("已无记录时重复清除应幂等");

    // 重启后仍为空，旧凭据仍失效；用配对码重新配对正常。
    drop(reloaded);
    let (tx3, _rx3) = mpsc::channel();
    let restarted =
        start_with_paths("222222", Some(token_path.clone()), reports_file.clone(), tx3);
    assert!(restarted.extension_info().browsers.is_empty());
    assert_eq!(report(restarted.addr(), &chrome_token, "chrome", "0.2.9"), 401);
    let fresh = pair_token(restarted.addr(), "222222");
    assert_eq!(report(restarted.addr(), &fresh, "chrome", "0.2.9"), 200);
    assert_eq!(
        restarted.extension_info().browsers["chrome"]
            .version
            .as_deref(),
        Some("0.2.9"),
        "重新配对后的浏览器可正常上报"
    );
    assert!(restarted.pair_code().used);
    // 清除全部同时清掉残留「已连接」状态：同一个未过期配对码可重新使用。
    restarted.revoke_all_tokens().expect("清除全部失败");
    assert!(!restarted.pair_code().used, "pair_code.used 必须复位");
    let re_paired = pair_token(restarted.addr(), "222222");
    assert_eq!(report(restarted.addr(), &re_paired, "safari", "0.2.9"), 200);
}

#[test]
fn clear_all_repairs_stale_records_even_without_any_tokens() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    std::fs::create_dir_all(reports_file.parent().unwrap()).unwrap();
    // 模拟历史遗留：token 已被清掉或从未落盘，但磁盘仍存旧 Safari 版本。
    std::fs::write(
        &reports_file,
        br#"{"schema_version":1,"browsers":{"safari":{"version":"0.2.6","seen_at":1700000000}}}"#,
    )
    .unwrap();

    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path.clone()), reports_file.clone(), tx);
    assert_eq!(
        handle.extension_info().browsers["safari"].version.as_deref(),
        Some("0.2.6")
    );
    handle.revoke_all_tokens().expect("无 token 时也应能清理记录");
    assert!(handle.extension_info().browsers.is_empty());
    assert!(fullfold_bridge::load_extension_reports(&reports_file).is_empty());
    assert!(!handle.pair_code().used);

    drop(handle);
    let (tx2, _rx2) = mpsc::channel();
    let reloaded = start_with_paths("123456", Some(token_path), reports_file, tx2);
    assert!(
        reloaded.extension_info().browsers.is_empty(),
        "清理后重启不得回弹旧 Safari 记录"
    );
}

#[test]
fn clear_all_write_failure_is_reported_and_rolls_back_tokens() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let blocker = dir.path().join("blocked");
    std::fs::write(&blocker, b"x").unwrap();
    let reports_file = blocker.join("extension_reports.json");
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path.clone()), reports_file, tx);
    let addr = handle.addr();
    let token = token(addr);
    assert_eq!(report(addr, &token, "chrome", "0.2.9"), 200);
    assert!(handle.extension_info().browsers.contains_key("chrome"));

    // 写盘失败不得误报成功：内存记录与 token 全部回滚，旧凭据仍可用。
    let error = handle.revoke_all_tokens().expect_err("写盘失败必须返回错误");
    assert!(error.contains("写入"), "{error}");
    assert!(handle.extension_info().browsers.contains_key("chrome"));
    assert_eq!(report(addr, &token, "chrome", "0.2.9"), 200);

    let error = handle
        .remove_extension_browser("chrome")
        .expect_err("单条移除写盘失败也必须返回错误");
    assert!(error.contains("写入"), "{error}");
    assert!(handle.extension_info().browsers.contains_key("chrome"));

    // 已无任何记录时，写盘失败同样不能误报成功。
    let (tx2, _rx2) = mpsc::channel();
    let empty = start_with_paths(
        "123456",
        Some(token_path),
        dir.path().join("blocked-empty").join("extension_reports.json"),
        tx2,
    );
    std::fs::create_dir_all(dir.path().join("blocked-empty")).unwrap();
    std::fs::write(
        dir.path().join("blocked-empty").join("extension_reports.json"),
        b"not-json",
    )
    .unwrap();
    // 让持久化文件实际成为目录，使 rename 失败。
    let bad_dir = dir.path().join("blocked-empty").join("extension_reports.json");
    std::fs::remove_file(&bad_dir).unwrap();
    std::fs::create_dir(&bad_dir).unwrap();
    let error = empty.revoke_all_tokens().expect_err("目录占位时写盘失败必须报错");
    assert!(error.contains("写入"), "{error}");
}

fn token_file_tokens(path: &std::path::Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    value
        .get("tokens")
        .and_then(|tokens| tokens.as_array())
        .map(|tokens| {
            tokens
                .iter()
                .filter_map(|token| token.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn clear_all_linearizes_with_concurrent_real_manual_pair_requests() {
    use std::sync::Barrier;
    for round in 0..32 {
        let dir = tempfile::tempdir().expect("临时目录");
        let token_path = fullfold_bridge::token_path_for(dir.path());
        let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
        let (tx, _rx) = mpsc::channel();
        let handle = start_with_paths("123456", Some(token_path.clone()), reports_file.clone(), tx);
        let addr = handle.addr();
        let barrier = Arc::new(Barrier::new(2));
        let pair_barrier = barrier.clone();
        let pair_thread = thread::spawn(move || {
            pair_barrier.wait();
            common::pair(addr, "123456")
        });
        barrier.wait();
        let cleared = handle.revoke_all_tokens();
        assert!(cleared.is_ok(), "round {round}: {cleared:?}");
        let (status, body) = pair_thread.join().unwrap();
        assert_eq!(status, 200, "round {round}: {body}");
        let issued = body["token"].as_str().expect("token").to_string();
        let remaining = token_file_tokens(&token_path);
        let used = handle.pair_code().used;
        match remaining.as_slice() {
            [] => assert!(!used, "round {round}: 无 token 时配对码必须复位为未使用"),
            [token] => {
                assert_eq!(token, &issued, "round {round}: 只能保留并发配对新签发的 token");
                assert!(used, "round {round}: 留存新授权时配对码必须仍标记已使用");
            }
            other => panic!("round {round}: 意外 token 数量 {other:?}"),
        }
        assert!(fullfold_bridge::load_extension_reports(&reports_file).is_empty());
    }
}

#[test]
fn clear_all_token_write_failure_is_reported_without_clearing_records() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path.clone()), reports_file, tx);
    let addr = handle.addr();
    let token = token(addr);
    assert_eq!(report(addr, &token, "chrome", "0.2.9"), 200);

    // 让 token 文件位置变成目录，落盘 rename 必然失败。
    std::fs::remove_file(&token_path).unwrap();
    std::fs::create_dir(&token_path).unwrap();
    let error = handle
        .revoke_all_tokens()
        .expect_err("token 写盘失败不得误报成功");
    assert!(error.contains("失败"), "{error}");
    assert!(
        handle.extension_info().browsers.contains_key("chrome"),
        "token 写盘失败不能清掉浏览器记录"
    );
    assert!(handle.pair_code().used, "失败时不能重置已连接状态");
    assert_eq!(
        report(addr, &token, "chrome", "0.2.9"),
        200,
        "失败后内存 token 必须回滚，原凭据仍有效"
    );
}

#[test]
fn records_browsers_separately_and_falls_back_to_user_agent() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);

    // Chrome 显式标识上报旧版本。
    raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.0"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        None,
    );
    // Firefox 老插件没有浏览器头，按 User-Agent 兜底。
    raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.1"),
            (
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
            ),
        ],
        None,
    );

    let info = handle.extension_info();
    assert_eq!(info.browsers.len(), 2, "两个浏览器必须分别记录：{info:?}");
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.0"));
    assert_eq!(info.browsers["firefox"].version.as_deref(), Some("0.2.1"));
}

fn pair_browser_token(addr: SocketAddr, code: &str, browser: &str) -> String {
    let body = serde_json::to_vec(&json!({"code": code, "browser": browser})).unwrap();
    let response = raw_request(
        addr,
        "POST",
        "/v1/pair",
        None,
        &[("X-Fullfold-Browser", browser)],
        Some(&body),
    );
    assert_eq!(status_code(&response), 200, "配对失败：{response}");
    let body = response.split_once("\r\n\r\n").expect("缺少 body").1;
    serde_json::from_str::<serde_json::Value>(body).unwrap()["token"]
        .as_str()
        .expect("配对响应缺少 token")
        .to_string()
}

#[test]
fn per_browser_revoke_only_affects_target_browser_and_survives_restart() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path.clone()), reports_file.clone(), tx);
    let addr = handle.addr();

    let chrome_token = pair_browser_token(addr, "123456", "chrome");
    handle.set_pair_code("654321").unwrap();
    let edge_token = pair_browser_token(addr, "654321", "edge");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.9"), 200);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.9"), 200);
    assert_eq!(handle.connected_browsers(), vec!["chrome", "edge"]);
    assert!(handle.has_active_tokens());

    // 只断开 Chrome：Chrome 凭据立即失效，Edge 凭据与历史记录均不受影响。
    assert!(handle.revoke_browser_tokens("chrome").expect("断开 Chrome 应成功"));
    assert_eq!(handle.connected_browsers(), vec!["edge"]);
    assert!(handle.has_active_tokens());
    assert!(!handle.pair_code().used, "断开其一后未过期配对码必须复位，无需手动重新生成");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.9"), 401);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.9"), 200);
    let info = handle.extension_info();
    assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.9"), "断开不得清掉历史记录/版本提示");
    assert_eq!(info.browsers["edge"].version.as_deref(), Some("0.2.9"));
    // 双浏览器断开其一后无需重置配对码即可重连 Chrome，不干扰 Edge。
    let reconnected_chrome = pair_browser_token(addr, "654321", "chrome");
    assert_eq!(handle.connected_browsers(), vec!["chrome", "edge"]);
    assert!(handle.pair_code().used);
    assert_eq!(report(addr, &reconnected_chrome, "chrome", "0.2.9"), 200);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.9"), 200);
    // 再断开重新配对的 Chrome，回到只剩 Edge 的状态用于验证重启后归属。
    assert!(handle.revoke_browser_tokens("chrome").expect("再次断开 Chrome 应成功"));
    assert_eq!(handle.connected_browsers(), vec!["edge"]);
    // 重复断开/不存在的浏览器返回 false，不误报也不影响现有授权。
    assert!(!handle.revoke_browser_tokens("chrome").expect("重复断开应幂等"));
    assert!(!handle.revoke_browser_tokens("firefox").expect("不存在的浏览器应返回 false"));
    assert!(!handle.revoke_browser_tokens("../evil").expect("非法标识应返回 false"));
    assert_eq!(report(addr, &edge_token, "edge", "0.2.9"), 200);

    // 重启后仍只保留 Edge 的授权与归属。
    drop(handle);
    let (tx2, _rx2) = mpsc::channel();
    let reloaded = start_with_paths("111111", Some(token_path.clone()), reports_file.clone(), tx2);
    assert_eq!(reloaded.connected_browsers(), vec!["edge"]);
    assert_eq!(report(reloaded.addr(), &chrome_token, "chrome", "0.2.9"), 401);
    assert_eq!(report(reloaded.addr(), &edge_token, "edge", "0.2.9"), 200);
    let persisted: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&token_path).unwrap()).unwrap();
    assert_eq!(persisted["browsers"][&edge_token], "edge");
    assert!(persisted["browsers"].get(&chrome_token).is_none());

    // 断开后可以重新配对 Chrome，重新出现且不回滚 Edge。
    let fresh_chrome = pair_browser_token(reloaded.addr(), "111111", "chrome");
    assert_eq!(report(reloaded.addr(), &fresh_chrome, "chrome", "0.2.9"), 200);
    assert_eq!(reloaded.connected_browsers(), vec!["chrome", "edge"]);
}

#[test]
fn auto_pair_approval_binds_browser_and_last_browser_revoke_resets_pair_code() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path), reports_file, tx);
    let addr = handle.addr();

    // 方案 A 自动配对批准后 token 直接归属请求浏览器。
    let create = serde_json::to_vec(&json!({
        "request_id": "req-browser-0001",
        "browser": "chrome",
        "extension_version": "0.2.11",
    }))
    .unwrap();
    let response = raw_request(
        addr,
        "POST",
        "/v1/pair/request",
        None,
        &[
            ("Origin", "chrome-extension://abcdefghijklmnop"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        Some(&create),
    );
    assert_eq!(status_code(&response), 202, "{response}");
    handle.approve_pair_request("req-browser-0001").expect("批准应成功");
    let poll = raw_request(
        addr,
        "GET",
        "/v1/pair/request/req-browser-0001",
        None,
        &[
            ("Origin", "chrome-extension://abcdefghijklmnop"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        None,
    );
    let body = poll.split_once("\r\n\r\n").unwrap().1;
    let auto_token = serde_json::from_str::<serde_json::Value>(body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(handle.connected_browsers(), vec!["chrome"]);
    assert_eq!(report(addr, &auto_token, "chrome", "0.2.11"), 200);

    // 手工配对（用完配对码）再断开全部后，配对码「已使用」状态复位，可直接重新配对。
    handle.set_pair_code("222222").unwrap();
    let chrome_token = pair_browser_token(addr, "222222", "chrome");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.11"), 200);
    assert_eq!(report(addr, &auto_token, "chrome", "0.2.11"), 200);
    assert!(handle.pair_code().used);
    assert!(handle.revoke_browser_tokens("chrome").expect("断开应成功"));
    assert!(!handle.has_active_tokens());
    assert!(handle.connected_browsers().is_empty());
    assert!(!handle.pair_code().used, "最后一个连接断开后应复位配对码已使用状态");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.11"), 401);
    assert_eq!(report(addr, &auto_token, "chrome", "0.2.11"), 401);
    // 同一配对码可直接重新配对。
    let again = pair_browser_token(addr, "222222", "chrome");
    assert_eq!(report(addr, &again, "chrome", "0.2.11"), 200);
}

#[test]
fn self_disconnect_endpoint_revokes_only_presented_token() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path), reports_file, tx);
    let addr = handle.addr();
    let chrome_token = pair_browser_token(addr, "123456", "chrome");
    handle.set_pair_code("654321").unwrap();
    let edge_token = pair_browser_token(addr, "654321", "edge");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.11"), 200);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.11"), 200);

    // 无鉴权、错误 token 与错误方法全部拒绝。
    let missing = raw_request(addr, "POST", "/v1/disconnect", None, &[], Some(b""));
    assert_eq!(status_code(&missing), 401);
    let wrong = raw_request(
        addr,
        "POST",
        "/v1/disconnect",
        Some(&"0".repeat(64)),
        &[],
        Some(b""),
    );
    assert_eq!(status_code(&wrong), 401);
    let wrong_method = raw_request(addr, "GET", "/v1/disconnect", Some(&chrome_token), &[], None);
    assert_eq!(status_code(&wrong_method), 405);

    let ok = raw_request(
        addr,
        "POST",
        "/v1/disconnect",
        Some(&chrome_token),
        &[],
        Some(b""),
    );
    assert_eq!(status_code(&ok), 204, "{ok}");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.11"), 401);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.11"), 200);
    assert_eq!(handle.connected_browsers(), vec!["edge"]);
    assert!(
        handle.extension_info().browsers.contains_key("chrome"),
        "自断开只撤销授权，保留浏览器历史记录"
    );
    assert!(
        !handle.pair_code().used,
        "双浏览器仅自断开其一时，未过期配对码必须复位以便直接重连"
    );
    // 无需手动重新生成配对码：同一配对码立即可重新配对 Chrome，Edge 继续在线。
    let reconnected = pair_browser_token(addr, "654321", "chrome");
    assert_eq!(report(addr, &reconnected, "chrome", "0.2.11"), 200);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.11"), 200);
    assert_eq!(handle.connected_browsers(), vec!["chrome", "edge"]);
    // 再次用同一 token 断开已失效 → 401。
    let again = raw_request(
        addr,
        "POST",
        "/v1/disconnect",
        Some(&chrome_token),
        &[],
        Some(b""),
    );
    assert_eq!(status_code(&again), 401);
}

#[test]
fn revoke_does_not_resurrect_expired_pair_code() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, _rx) = mpsc::channel();
    let status: Arc<dyn StatusProvider> = Arc::new(|| BridgeStatus {
        library: Some("lib1".to_string()),
        inbox: 0,
        ..Default::default()
    });
    let config = BridgeConfig::new("123456", tx, status)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_extension_reports_path(reports_file)
        .with_token_path(token_path);
    let handle = start(config).expect("启动桥失败");
    let addr = handle.addr();
    let chrome_token = pair_browser_token(addr, "123456", "chrome");
    handle.set_pair_code("654321").unwrap();
    let edge_token = pair_browser_token(addr, "654321", "edge");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.12"), 200);
    assert_eq!(report(addr, &edge_token, "edge", "0.2.12"), 200);
    // 确定性令配对码过期，避免慢机器上固定毫秒 TTL 抢配对窗口造成抖动。
    handle.expire_pair_code_for_test();
    assert!(handle.revoke_browser_tokens("chrome").expect("断开应成功"));
    assert!(
        handle.pair_code().used,
        "配对码已过期时断开浏览器不得把它复位成可用"
    );
    let retry = serde_json::to_vec(&json!({"code": "654321", "browser": "chrome"})).unwrap();
    let response = raw_request(
        addr,
        "POST",
        "/v1/pair",
        None,
        &[("X-Fullfold-Browser", "chrome")],
        Some(&retry),
    );
    assert_eq!(status_code(&response), 401, "过期配对码必须仍然不可用：{response}");
}

#[test]
fn legacy_unbound_tokens_bind_to_browser_and_remain_revocable() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let chrome_token = "a".repeat(64);
    let edge_token = "b".repeat(64);
    std::fs::create_dir_all(token_path.parent().unwrap()).unwrap();
    std::fs::write(
        &token_path,
        format!(
            r#"{{"schema_version":1,"tokens":["{chrome_token}","{edge_token}"]}}"#
        ),
    )
    .unwrap();
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths(
        "123456",
        Some(token_path.clone()),
        reports_file.clone(),
        tx,
    );
    let addr = handle.addr();

    // 旧文件没有归属：先归入 other，仍可单独断开。
    assert_eq!(handle.connected_browsers(), vec!["other"]);
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.9"), 200);
    assert_eq!(
        handle.connected_browsers(),
        vec!["chrome".to_string(), "other".to_string()],
        "首次带浏览器标识的鉴权请求必须补写归属"
    );

    drop(handle);
    let (tx2, _rx2) = mpsc::channel();
    let reloaded = start_with_paths("111111", Some(token_path.clone()), reports_file, tx2);
    assert_eq!(
        reloaded.connected_browsers(),
        vec!["chrome".to_string(), "other".to_string()],
        "补写的归属必须持久化"
    );
    assert!(reloaded.revoke_browser_tokens("chrome").expect("断开 Chrome 应成功"));
    assert_eq!(report(reloaded.addr(), &chrome_token, "chrome", "0.2.9"), 401);
    assert_eq!(reloaded.connected_browsers(), vec!["other"]);
    assert!(reloaded.revoke_browser_tokens("other").expect("断开未归属旧 token 应成功"));
    assert_eq!(report(reloaded.addr(), &edge_token, "edge", "0.2.9"), 401);
    assert!(!reloaded.has_active_tokens());
}

#[test]
fn browser_revoke_write_failure_rolls_back_tokens() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, _rx) = mpsc::channel();
    let handle = start_with_paths("123456", Some(token_path.clone()), reports_file, tx);
    let addr = handle.addr();
    let chrome_token = pair_browser_token(addr, "123456", "chrome");
    assert_eq!(report(addr, &chrome_token, "chrome", "0.2.11"), 200);
    assert_eq!(handle.connected_browsers(), vec!["chrome"]);

    // 让 token 文件位置变成目录，落盘 rename 必然失败：报错且回滚内存授权与记录。
    std::fs::remove_file(&token_path).unwrap();
    std::fs::create_dir(&token_path).unwrap();
    let error = handle
        .revoke_browser_tokens("chrome")
        .expect_err("写盘失败不得误报成功");
    assert!(error.contains("失败") || error.contains("token"), "{error}");
    assert_eq!(handle.connected_browsers(), vec!["chrome"]);
    assert_eq!(
        report(addr, &chrome_token, "chrome", "0.2.11"),
        200,
        "失败后原授权必须回滚仍可用"
    );
    assert!(handle.extension_info().browsers.contains_key("chrome"));
}

#[test]
fn health_exposes_bundled_extension_version() {
    let (tx, _rx) = mpsc::channel();
    let status: Arc<dyn StatusProvider> = Arc::new(|| BridgeStatus::default());
    let config = BridgeConfig::new("123456", tx, status)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_extension_version(Some("0.2.1".to_string()))
        .with_min_extension_version(Some("0.2.0".to_string()));
    let handle = start(config).unwrap();
    let response = raw_request(handle.addr(), "GET", "/v1/health", None, &[], None);
    assert_eq!(status_code(&response), 200);
    assert!(
        response.contains("\"extension_version\":\"0.2.1\""),
        "插件弹窗需要从 health 读取内置最新版本：{response}"
    );
    assert!(
        response.contains("\"min_extension_version\":\"0.2.0\""),
        "插件弹窗只在低于最低兼容版本时才提示更新：{response}"
    );
}

#[test]
fn cors_preflight_allows_extension_headers() {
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
                "authorization, x-fullfold-extension, x-fullfold-browser",
            ),
        ],
        None,
    );
    assert_eq!(status_code(&response), 204);
    let lower = response.to_ascii_lowercase();
    assert!(
        lower.contains("x-fullfold-extension"),
        "预检必须放行 X-Fullfold-Extension，否则浏览器会拦掉状态请求：{response}"
    );
    assert!(
        lower.contains("x-fullfold-browser"),
        "预检必须放行 X-Fullfold-Browser，否则新版插件无法按浏览器上报：{response}"
    );
}

#[test]
fn incompatible_extension_capture_is_blocked_until_new_version_reported() {
    let dir = tempfile::tempdir().expect("临时目录");
    let token_path = fullfold_bridge::token_path_for(dir.path());
    let reports_file = fullfold_bridge::reports_path(dir.path().join("config"));
    let (tx, rx) = mpsc::channel();
    let status: Arc<dyn StatusProvider> = Arc::new(|| BridgeStatus {
        library: Some("lib1".to_string()),
        inbox: 0,
        ..Default::default()
    });
    let config = BridgeConfig::new("123456", tx, status)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_token_path(token_path)
        .with_extension_reports_path(reports_file)
        .with_extension_version(Some("0.2.14".to_string()))
        .with_min_extension_version(Some("0.2.7".to_string()));
    let handle = start(config).unwrap();
    let addr = handle.addr();
    let token = pair_browser_token(addr, "123456", "chrome");
    let payload = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://example.com/post", "title": "t", "site": "example.com"},
        "images": [{"url": "https://example.com/a.jpg", "alt": "A", "width": 10, "height": 20}]
    }))
    .unwrap();

    // /v1/status 仍放行并可记录旧版本，旧插件能看到真实状态而不是被封死检测。
    let status_response = raw_request(
        addr,
        "GET",
        "/v1/status",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.6"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        None,
    );
    assert_eq!(status_code(&status_response), 200, "{status_response}");
    assert_eq!(
        handle.extension_info().browsers["chrome"].version.as_deref(),
        Some("0.2.6")
    );

    // 低于最低兼容版本的抓取与视频登记都明确拒绝，不进入捕获队列。
    let blocked = raw_request(
        addr,
        "POST",
        "/v1/capture",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.6"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        Some(&payload),
    );
    assert_eq!(status_code(&blocked), 426, "{blocked}");
    assert!(
        blocked.contains("\"error\":\"extension_incompatible\""),
        "需要明确的插件不兼容错误：{blocked}"
    );
    assert!(
        blocked.contains("\"min_extension_version\":\"0.2.7\""),
        "错误需附带最低兼容版本：{blocked}"
    );
    assert!(
        rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "不兼容插件不得创建捕获请求"
    );
    let missing_version = raw_request(
        addr,
        "POST",
        "/v1/capture",
        Some(&token),
        &[("X-Fullfold-Browser", "chrome")],
        Some(&payload),
    );
    assert_eq!(status_code(&missing_version), 426);
    let video = raw_request(
        addr,
        "POST",
        "/v1/capture/video",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.6"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        Some(b"{}"),
    );
    assert_eq!(status_code(&video), 426, "{video}");

    // 同一浏览器上报达到兼容线的新版本后恢复剪藏并更新记录。
    let worker = thread::spawn(move || {
        let CaptureRequest { reply, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        reply
            .send(Ok(CaptureReport {
                accepted: 1,
                duplicates: 0,
                duplicate_skipped: 0,
                failed: vec![],
                items: vec![],
                warnings: vec![],
            }))
            .unwrap();
    });
    let ok = raw_request(
        addr,
        "POST",
        "/v1/capture",
        Some(&token),
        &[
            ("X-Fullfold-Extension", "0.2.7"),
            ("X-Fullfold-Browser", "chrome"),
        ],
        Some(&payload),
    );
    assert_eq!(status_code(&ok), 200, "{ok}");
    worker.join().unwrap();
    assert_eq!(
        handle.extension_info().browsers["chrome"].version.as_deref(),
        Some("0.2.7")
    );

    let health = raw_request(addr, "GET", "/v1/health", None, &[], None);
    assert!(
        health.contains("\"auto_pair\":true"),
        "health 应暴露自动连接能力位：{health}"
    );
}
