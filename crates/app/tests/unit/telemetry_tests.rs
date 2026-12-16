//! 匿名统计隔离、关闭即删与幂等增量测试（由 `crates/app/src/telemetry.rs` 内嵌挂载）。

use super::*;
use fullfold_core::telemetry::{Counts, TelemetryStore, TELEMETRY_FILE};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn release_inputs() -> GateInputs {
    GateInputs {
        settings_enabled: true,
        ..GateInputs::default()
    }
}

#[test]
fn telemetry_gate_blocks_every_isolated_or_do_not_track_environment() {
    assert!(should_collect(&release_inputs()));

    let blocked = [
        GateInputs { debug_build: true, ..release_inputs() },
        GateInputs { dev_edition: true, ..release_inputs() },
        GateInputs { test_build: true, ..release_inputs() },
        GateInputs { wasm_target: true, ..release_inputs() },
        GateInputs { settings_enabled: false, ..release_inputs() },
        GateInputs { ci: Some("true".into()), ..release_inputs() },
        GateInputs { devtools: Some("space=gallery".into()), ..release_inputs() },
        GateInputs { isolated: Some("1".into()), ..release_inputs() },
        GateInputs { test_library: Some("/tmp/lib".into()), ..release_inputs() },
        GateInputs { do_not_track: Some("1".into()), ..release_inputs() },
        GateInputs { do_not_track: Some("yes".into()), ..release_inputs() },
        GateInputs { no_telemetry: Some("true".into()), ..release_inputs() },
        GateInputs { fake: Some("1".into()), ..release_inputs() },
        GateInputs { showcase: Some("settings".into()), ..release_inputs() },
        GateInputs { demo_lib: Some("/tmp/lib".into()), ..release_inputs() },
        GateInputs { perf: Some("1".into()), ..release_inputs() },
    ];
    for inputs in blocked {
        assert!(!should_collect(&inputs), "必须硬拦截：{inputs:?}");
    }

    // DO_NOT_TRACK 与 FULLFOLD_NO_TELEMETRY 为 "0" / 空串时不算开启（尊重惯例语义）。
    for ok in [
        GateInputs { do_not_track: Some("0".into()), ..release_inputs() },
        GateInputs { do_not_track: Some("  ".into()), ..release_inputs() },
        GateInputs { no_telemetry: Some("0".into()), ..release_inputs() },
        GateInputs { ci: None, ..release_inputs() },
    ] {
        assert!(should_collect(&ok), "{ok:?}");
    }
}

#[test]
fn payload_contains_only_whitelisted_schema_fields() {
    let mut store = TelemetryStore::fresh("2026-12-15");
    store.install_id = "11111111-1111-4111-8111-111111111111".into();
    store.counts.increment("app_open");
    store.counts.increment("clip_save");
    let payload = build_payload(&store);
    let object = payload.as_object().expect("payload 是 JSON 对象");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["arch", "counts", "day", "install_id", "locale", "os", "version"]
    );
    assert_eq!(object["day"], "2026-12-15");
    assert_eq!(object["version"], env!("CARGO_PKG_VERSION"));
    assert!(matches!(object["os"].as_str(), Some("windows" | "macos" | "linux")));
    assert!(object["locale"].as_str().is_some());
    let counts = object["counts"].as_object().unwrap();
    let mut count_keys: Vec<&str> = counts.keys().map(String::as_str).collect();
    count_keys.sort();
    assert_eq!(
        count_keys,
        [
            "app_open",
            "clip_save",
            "export_obsidian",
            "export_quiet",
            "external_vault_open",
            "image_save",
            "search_open"
        ]
    );
    assert_eq!(counts["app_open"], 1);
    assert_eq!(counts["clip_save"], 1);
    let text = payload.to_string();
    for forbidden in ["/Users/", "http://", "https://", "title", "note", "path"] {
        assert!(!text.contains(forbidden), "上报体不应包含 {forbidden}: {text}");
    }
}

#[test]
fn endpoint_only_allows_https_or_loopback_http() {
    assert!(endpoint_allowed("https://api.fullfold.xyz/v1/telemetry"));
    assert!(endpoint_allowed("http://127.0.0.1:8080/v1/telemetry"));
    assert!(endpoint_allowed("http://localhost:8080/v1/telemetry"));
    assert!(!endpoint_allowed("http://example.com/v1/telemetry"));
    assert!(!endpoint_allowed("ftp://api.fullfold.xyz/v1/telemetry"));
    assert!(!endpoint_allowed("api.fullfold.xyz/v1/telemetry"));
}

#[test]
fn disabling_deletes_local_file_and_cancels_pending_worker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TELEMETRY_FILE);
    let mut session = Session::open(path.clone(), "2026-12-15", true).unwrap();
    assert!(path.is_file(), "启用时写入 telemetry.json");
    let saved: TelemetryStore =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.counts.app_open, 1);
    assert!(fullfold_core::telemetry::is_valid_uuid_v4(&saved.install_id));
    let cancel = session.cancel.clone();
    session.disable();
    assert!(!path.exists(), "关闭统计必须立即删除本地随机编号与未发计数");
    assert!(cancel.load(Ordering::SeqCst), "关闭统计必须取消待发送任务");
    assert!(!sleep_cancellable(Duration::from_secs(5), &cancel), "后台等待应立即被取消");
    assert!(!sleep_cancellable(Duration::from_millis(0), &cancel));
    assert!(sleep_cancellable(Duration::from_millis(1), &AtomicBool::new(false)));
}

#[test]
fn reporting_is_idempotent_and_only_sends_increments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TELEMETRY_FILE);
    let mut session = Session::open(path.clone(), "2026-12-15", true).unwrap();
    let mut sent: Vec<serde_json::Value> = Vec::new();

    // 第一次有 app_open=1：发送成功并记录已上报快照。
    assert!(session.report_once("2026-12-15", |body| {
        sent.push(serde_json::from_str(body).unwrap());
        true
    }));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["counts"]["app_open"], 1);
    let id = sent[0]["install_id"].as_str().unwrap().to_string();

    // 无新增量：即便再次触发也不重复上报（幂等）。
    assert!(!session.report_once("2026-12-15", |_| {
        sent.push(serde_json::json!({"unexpected": true}));
        true
    }));
    assert_eq!(sent.len(), 1);

    // 新业务计数：只携带当天完整累计值，ID 保持不变。
    session.increment("clip_save", "2026-12-15");
    assert!(session.report_once("2026-12-15", |body| {
        sent.push(serde_json::from_str(body).unwrap());
        true
    }));
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["install_id"], id);
    assert_eq!(sent[1]["counts"]["app_open"], 1);
    assert_eq!(sent[1]["counts"]["clip_save"], 1);

    // 服务端失败（断网/500）：不推进已上报快照，下次仍会重试同一增量。
    session.increment("search_open", "2026-12-15");
    assert!(!session.report_once("2026-12-15", |_| false));
    let stored: TelemetryStore =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored.counts.search_open, 1);
    assert_eq!(stored.reported.search_open, 0);
    assert!(session.report_once("2026-12-15", |body| {
        let value: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(value["counts"]["search_open"], 1);
        true
    }));
    assert!(!session.report_once("2026-12-15", |_| true));
}

#[test]
fn day_rollover_keeps_install_id_but_resets_counts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TELEMETRY_FILE);
    let mut session = Session::open(path.clone(), "2026-12-15", true).unwrap();
    let first_id = session.store.install_id.clone();
    assert!(session.report_once("2026-12-15", |_| true));
    session.increment("export_quiet", "2026-12-16");
    assert_eq!(session.store.day, "2026-12-16");
    assert_eq!(session.store.install_id, first_id);
    assert_eq!(session.store.counts, {
        let mut counts = Counts::default();
        counts.export_quiet = 1;
        counts
    });
    assert_eq!(session.store.reported, Counts::default());
}

#[test]
fn http_post_sends_schema_json_with_short_timeout_contract() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut headers = String::new();
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line == "\n" || line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            headers.push_str(&line);
        }
        let mut body_bytes = vec![0u8; content_length];
        reader.read_exact(&mut body_bytes).unwrap();
        let body = String::from_utf8(body_bytes).unwrap();
        let response = if headers.to_ascii_lowercase().contains("x-test-fail") {
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        } else {
            "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
        };
        let _ = stream.write_all(response.as_bytes());
        (request_line, headers, body)
    });
    let body = r#"{"day":"2026-12-15","install_id":"11111111-1111-4111-8111-111111111111","version":"0.1.1","os":"windows","arch":"x86_64","locale":"zh-CN","counts":{"app_open":1}}"#;
    assert!(post_body(&format!("http://127.0.0.1:{port}/v1/telemetry"), body));
    let (request_line, headers, received) = handle.join().unwrap();
    assert!(request_line.starts_with("POST /v1/telemetry "), "{request_line}");
    assert!(headers.to_ascii_lowercase().contains("content-type: application/json"));
    assert!(headers.contains("Fullfold-Telemetry/1"));
    assert_eq!(received, body);
    assert_eq!(HTTP_TIMEOUT, Duration::from_secs(5));
    assert!(!post_body("http://example.com/v1/telemetry", body));
}
