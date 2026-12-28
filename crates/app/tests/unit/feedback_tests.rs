//! 意见反馈模型、本地存储、multipart 与 HTTP 客户端测试（由 `feedback/mod.rs` 挂载）。

use super::*;
use crate::state::feedback::{
    FeedbackAttachment, FeedbackDetailState, FeedbackState, FeedbackSubmitState,
    description_error_key,
};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn png_bytes() -> Vec<u8> {
    vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]
}

fn jpeg_bytes() -> Vec<u8> {
    vec![0xff, 0xd8, 0xff, 0xe0, 4, 5, 6]
}

fn sample_request() -> CreateFeedbackRequest {
    CreateFeedbackRequest {
        kind: FeedbackKind::Bug,
        description: "  设置页点击检查更新没有反应\n补充说明  ".to_string(),
        screenshots: vec![
            Screenshot {
                bytes: png_bytes(),
                kind: ImageKind::Png,
            },
            Screenshot {
                bytes: jpeg_bytes(),
                kind: ImageKind::Jpeg,
            },
        ],
        app_version: "0.1.6".to_string(),
        os_version: "Windows 11 10.0.22631".to_string(),
    }
}

#[test]
fn description_validation_enforces_required_and_length_limit() {
    assert_eq!(validate_description(""), Err(ValidationError::EmptyDescription));
    assert_eq!(
        validate_description("  \n\t "),
        Err(ValidationError::EmptyDescription)
    );
    assert_eq!(validate_description("正常描述"), Ok(()));
    let long_ok = "字".repeat(MAX_DESCRIPTION_CHARS);
    assert_eq!(validate_description(&long_ok), Ok(()));
    let long_bad = "字".repeat(MAX_DESCRIPTION_CHARS + 1);
    assert_eq!(
        validate_description(&long_bad),
        Err(ValidationError::DescriptionTooLong)
    );
    assert_eq!(
        description_error_key("   "),
        Some(ValidationError::EmptyDescription.message_key())
    );
    assert_eq!(description_error_key("ok"), None);
}

#[test]
fn screenshot_and_request_validation_checks_magic_size_and_count() {
    assert_eq!(sniff_image_kind(&png_bytes()), Some(ImageKind::Png));
    assert_eq!(sniff_image_kind(&jpeg_bytes()), Some(ImageKind::Jpeg));
    assert_eq!(
        sniff_image_kind(b"GIF89a...."),
        Some(ImageKind::Gif)
    );
    assert_eq!(
        sniff_image_kind(b"RIFF\x01\x00\x00\x00WEBPVP8 "),
        Some(ImageKind::Webp)
    );
    assert_eq!(sniff_image_kind(b"not an image"), None);
    assert_eq!(sniff_image_kind(&[]), None);

    assert_eq!(
        validate_screenshot_bytes(&[]),
        Err(ValidationError::ScreenshotEmpty)
    );
    assert_eq!(
        validate_screenshot_bytes(b"hello world"),
        Err(ValidationError::ScreenshotInvalid)
    );
    let oversized = vec![0u8; MAX_SCREENSHOT_BYTES + 1];
    assert_eq!(
        validate_screenshot_bytes(&oversized),
        Err(ValidationError::ScreenshotTooLarge)
    );

    let mut request = sample_request();
    assert_eq!(validate_request(&request), Ok(()));
    request.screenshots = vec![
        Screenshot {
            bytes: png_bytes(),
            kind: ImageKind::Png,
        };
        MAX_SCREENSHOTS + 1
    ];
    assert_eq!(
        validate_request(&request),
        Err(ValidationError::TooManyScreenshots)
    );

    assert_eq!(
        ValidationError::TooManyScreenshots.message_key(),
        "最多上传 3 张图片"
    );
    assert_eq!(
        ValidationError::ScreenshotEmpty.message_key(),
        "所选图片文件为空"
    );
    assert_eq!(
        ValidationError::ScreenshotTooLarge.message_key(),
        "单张图片不能超过 5 MB"
    );
}

#[test]
fn status_labels_and_replies_map_as_specified() {
    let labels = |items: &[&str]| -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    };
    assert_eq!(status_from_labels(&labels(&[])), FeedbackStatus::Received);
    assert_eq!(
        status_from_labels(&labels(&["已收到"])),
        FeedbackStatus::Received
    );
    assert_eq!(
        status_from_labels(&labels(&["排查中"])),
        FeedbackStatus::Investigating
    );
    assert_eq!(
        status_from_labels(&labels(&["已修复"])),
        FeedbackStatus::Fixed
    );
    assert_eq!(
        status_from_labels(&labels(&["暂不计划"])),
        FeedbackStatus::WontFix
    );
    assert_eq!(
        status_from_labels(&labels(&["排查中", "已修复"])),
        FeedbackStatus::Fixed
    );
    assert_eq!(FeedbackStatus::Fixed.wire(), "fixed");
    assert_eq!(FeedbackStatus::WontFix.label(), "暂不计划");

    let detail = FeedbackDetail::from_json_str(
        r#"{
          "ok": true,
          "number": 321,
          "status": "investigating",
          "status_label": "排查中",
          "title": "标题",
          "created_at": "2026-12-21T01:02:03Z",
          "images": ["/v1/feedback/images/key.png"],
          "replies": [{"body": "已修复", "created_at": "2026-12-21T02:00:00Z"}]
        }"#,
    )
    .expect("解析状态回包");
    assert_eq!(detail.number, 321);
    assert_eq!(detail.resolved_status(), FeedbackStatus::Investigating);
    assert_eq!(detail.images, vec!["/v1/feedback/images/key.png".to_string()]);
    assert_eq!(detail.replies.len(), 1);
    assert_eq!(detail.replies[0].body, "已修复");

    let fallback = FeedbackDetail::from_json_str(
        r#"{"number": 7, "status": "", "status_label": "已修复", "title": "t"}"#,
    )
    .expect("解析兜底状态");
    assert_eq!(fallback.resolved_status(), FeedbackStatus::Fixed);
    let unknown = FeedbackDetail::from_json_str(r#"{"number": 8, "status": "weird"}"#).unwrap();
    assert_eq!(unknown.resolved_status(), FeedbackStatus::Received);

    assert_eq!(
        parse_official_reply("回复：已定位并修复\n感谢反馈").as_deref(),
        Some("已定位并修复\n感谢反馈")
    );
    assert_eq!(
        parse_official_reply("  回复:ASCII 前缀").as_deref(),
        Some("ASCII 前缀")
    );
    assert_eq!(parse_official_reply("内部排查：不展示"), None);
    assert_eq!(parse_official_reply("回复：   "), None);

    let created = CreatedFeedback {
        number: 42,
        token: "capability".to_string(),
        tracking_id: None,
    };
    assert_eq!(created.tracking_label(), "#42");
    let created = CreatedFeedback {
        number: 42,
        token: "capability".to_string(),
        tracking_id: Some("42".to_string()),
    };
    assert_eq!(created.tracking_label(), "#42");
    let created = CreatedFeedback {
        number: 42,
        token: "capability".to_string(),
        tracking_id: Some("#042".to_string()),
    };
    assert_eq!(created.tracking_label(), "#042");
    assert!(
        CreatedFeedback::from_json_str(r#"{"ok":true,"number":42,"tracking_id":"42"}"#).is_none(),
        "缺少追踪 token 的新回执必须拒绝"
    );
    let parsed = CreatedFeedback::from_json_str(
        r#"{"ok":true,"number":42,"token":"cap-token","tracking_id":"42"}"#,
    )
    .expect("新回执应解析 token");
    assert_eq!(parsed.token, "cap-token");
}

#[test]
fn local_store_persists_numbers_and_tokens_dedup_caps_and_degrades_legacy_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = FeedbackStore::store_path(dir.path());
    assert_eq!(path.file_name().and_then(|s| s.to_str()), Some(STORE_FILE));
    assert_eq!(FeedbackStore::load(&path), FeedbackStore::default());

    let mut store = FeedbackStore::default();
    for number in 1..=60u64 {
        store.add(number, Some(format!("token-{number}")));
    }
    store.add(0, Some("ignored".to_string()));
    store.add(55, Some("token-55-new".to_string()));
    assert_eq!(store.records.len(), MAX_STORED_ISSUES);
    assert_eq!(store.records[0].number, 55);
    assert_eq!(store.records[0].usable_token(), Some("token-55-new"));
    assert_eq!(store.records.iter().filter(|r| r.number == 55).count(), 1);
    store.save(&path).expect("保存反馈记录");
    let loaded = FeedbackStore::load(&path);
    assert_eq!(loaded, store);
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["version"].as_u64(), Some(2));
    assert!(raw.get("issues").is_none());

    // 覆盖已有文件（模拟再次提交追加）。
    store.add(999, Some("token-999".to_string()));
    store.save(&path).expect("再次保存");
    let loaded = FeedbackStore::load(&path);
    assert_eq!(loaded.records[0].number, 999);
    assert_eq!(loaded.records[0].usable_token(), Some("token-999"));

    std::fs::write(&path, b"{broken json").unwrap();
    assert_eq!(FeedbackStore::load(&path), FeedbackStore::default());

    // 新格式去重、丢弃 0 与空 token（空 token 降级为无凭据记录）。
    std::fs::write(
        &path,
        r#"{"version":2,"records":[{"number":3,"token":"t3"},{"number":0,"token":"t0"},{"number":3,"token":"dup"},{"number":2,"token":""}]}"#,
    )
    .unwrap();
    let loaded = FeedbackStore::load(&path);
    assert_eq!(loaded.records.len(), 2);
    assert_eq!(loaded.records[0].number, 3);
    assert_eq!(loaded.records[0].usable_token(), Some("t3"));
    assert_eq!(loaded.records[1].number, 2);
    assert_eq!(loaded.records[1].usable_token(), None);

    // 旧版本本地数据只有编号列表：保留记录但不伪造 token，界面将安全降级为无法查询。
    std::fs::write(&path, r#"{"issues":[3,0,3,2]}"#).unwrap();
    let legacy = FeedbackStore::load(&path);
    assert_eq!(legacy.records.len(), 2);
    assert_eq!(legacy.records[0].number, 3);
    assert_eq!(legacy.records[1].number, 2);
    assert!(legacy.records.iter().all(|record| record.usable_token().is_none()));
    assert!(!FeedbackError::MissingToken.message_key().is_empty());
}

#[test]
fn endpoint_and_image_url_resolution_only_allows_https_or_loopback_http() {
    assert!(endpoint_allowed("https://feedback.example.com"));
    assert!(endpoint_allowed("http://127.0.0.1:8080"));
    assert!(endpoint_allowed("http://localhost:9000"));
    assert!(!endpoint_allowed("http://example.com"));
    assert!(!endpoint_allowed("ftp://feedback.example.com"));
    assert!(!endpoint_allowed("https://"));
    assert!(!endpoint_allowed("feedback.example.com"));

    assert_eq!(
        resolve_endpoint(Some("  https://a.example.com/  "), Some("https://b.example.com")),
        Some("https://a.example.com".to_string())
    );
    assert_eq!(
        resolve_endpoint(Some("  "), Some("https://b.example.com/")),
        Some("https://b.example.com".to_string())
    );
    assert_eq!(resolve_endpoint(None, None), None);

    assert_eq!(
        resolve_image_url("https://feedback.example.com", "/v1/feedback/images/k.png"),
        Some("https://feedback.example.com/v1/feedback/images/k.png".to_string())
    );
    assert_eq!(
        resolve_image_url("https://feedback.example.com", "https://feedback.example.com/v1/feedback/images/k.png?sig=x"),
        Some("https://feedback.example.com/v1/feedback/images/k.png?sig=x".to_string())
    );
    assert_eq!(
        resolve_image_url("https://feedback.example.com", "https://feedback.example.com:443/a.png"),
        Some("https://feedback.example.com:443/a.png".to_string())
    );
    assert_eq!(
        resolve_image_url("http://127.0.0.1:1234/", "https://img.example.com/a.png"),
        None,
        "非 endpoint 同源主机不得下载"
    );
    assert_eq!(
        resolve_image_url("https://feedback.example.com", "https://user@feedback.example.com/a.png"),
        None
    );
    assert_eq!(
        resolve_image_url("https://feedback.example.com", "//evil.example.com/a.png"),
        None
    );
    assert_eq!(
        resolve_image_url("https://feedback.example.com", "http://example.com/a.png"),
        None
    );
    assert_eq!(
        resolve_image_url("https://feedback.example.com", "javascript:alert(1)"),
        None
    );
}

#[test]
fn multipart_body_carries_fields_and_generic_screenshot_names_only() {
    let request = sample_request();
    let body = build_multipart_body(&request, "BOUNDARY123");
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("--BOUNDARY123\r\n"));
    assert!(text.contains("name=\"kind\"\r\n\r\nbug\r\n"));
    assert!(text.contains("name=\"description\"\r\n\r\n设置页点击检查更新没有反应\n补充说明\r\n"));
    assert!(text.contains("name=\"app_version\"\r\n\r\n0.1.6\r\n"));
    assert!(text.contains("name=\"os_version\"\r\n\r\nWindows 11 10.0.22631\r\n"));
    assert!(!text.contains("name=\"diagnostics\""), "不再上传诊断日志字段");
    assert!(text.contains("filename=\"screenshot-1.png\""));
    assert!(text.contains("Content-Type: image/png\r\n\r\n"));
    assert!(text.contains("filename=\"screenshot-2.jpg\""));
    assert!(text.contains("Content-Type: image/jpeg\r\n\r\n"));
    assert!(text.ends_with("--BOUNDARY123--\r\n"));
    assert!(body.windows(png_bytes().len()).any(|window| window == png_bytes()));

    let mut minimal = sample_request();
    minimal.screenshots.clear();
    let text = String::from_utf8_lossy(&build_multipart_body(&minimal, "B")).to_string();
    assert!(text.contains("name=\"app_version\"\r\n\r\n0.1.6\r\n"));
    assert!(text.contains("name=\"os_version\"\r\n\r\nWindows 11 10.0.22631\r\n"));
    assert!(!text.contains("diagnostics"));
    assert!(!text.contains("screenshots"));
    assert!(!text.contains("C:\\"));
}

struct MockResponse {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

struct MockServer {
    base: String,
    requests: Arc<Mutex<Vec<(String, Vec<u8>)>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start(responses: Vec<MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地 mock");
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let handle = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(6);
            for response in responses {
                let stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        // EINTR 等被中断的 accept 直接重试；其它瞬时错误（如
                        // ECONNABORTED）也继续等，直到 deadline 才退出，避免并行
                        // 测试下 mock 线程提前退出导致客户端映射成 Network。
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                            if Instant::now() >= deadline {
                                return;
                            }
                        }
                        Err(_) => {
                            if Instant::now() >= deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    }
                };
                handle_connection(stream, &response, &recorded, deadline);
            }
        });
        Self {
            base,
            requests,
            handle: Some(handle),
        }
    }

    fn join(mut self) -> Vec<(String, Vec<u8>)> {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let guard = self.requests.lock().unwrap();
        guard.clone()
    }
}

fn handle_connection(
    mut stream: TcpStream,
    response: &MockResponse,
    recorded: &Arc<Mutex<Vec<(String, Vec<u8>)>>>,
    deadline: Instant,
) {
    use std::io::{BufRead, Read};
    // macOS/BSD 的 accepted socket 会继承监听端的 O_NONBLOCK：不清掉的话，
    // 请求字节尚未到达时 read_line 立刻 WouldBlock，旧逻辑误当 EOF 提前写响应
    // 并关闭（此时请求还没读完），客户端只看到连接被重置成 Network。
    stream
        .set_nonblocking(false)
        .expect("mock 连接切回阻塞模式");
    stream
        .set_read_timeout(Some(Duration::from_millis(250)))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let retryable = |err: &std::io::Error| {
        matches!(
            err.kind(),
            std::io::ErrorKind::Interrupted
                | std::io::ErrorKind::WouldBlock
                | std::io::ErrorKind::TimedOut
        )
    };
    let mut head = String::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        // EINTR/超时只中断系统调用，不算 EOF / 读取失败：继续重试同一行，
        // 直到收到完整请求头，避免把半截请求误当完整请求提前应答/断连。
        let read = loop {
            match reader.read_line(&mut line) {
                Ok(read) => break read,
                Err(err) if retryable(&err) => {
                    if Instant::now() >= deadline {
                        return;
                    }
                    continue;
                }
                Err(_) => return,
            }
        };
        if read == 0 {
            return;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
        if line == "\r\n" || line == "\n" {
            break;
        }
    }
    let mut body = vec![0u8; content_length];
    let mut filled = 0usize;
    while filled < body.len() {
        match reader.read(&mut body[filled..]) {
            Ok(0) => return,
            Ok(n) => filled += n,
            Err(err) if retryable(&err) => {
                if Instant::now() >= deadline {
                    return;
                }
            }
            Err(_) => return,
        }
    }
    recorded.lock().unwrap().push((head, body));
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        404 => "Not Found",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        reason,
        response.content_type,
        response.body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn loopback_base_detection_covers_loopback_forms_and_rejects_remote_hosts() {
    for base in [
        "http://127.0.0.1:4321",
        "http://localhost:9000",
        "https://localhost",
        "http://[::1]:8080",
        "http://user@127.0.0.1:80",
    ] {
        assert!(is_loopback_base(base), "{base} 应识别为回环地址");
    }
    for base in [
        "https://feedback-api.fullfold.xyz",
        "http://example.com",
        "http://127.0.0.1.evil.example:80",
        "http://localhost.example.com",
        "not-a-url",
    ] {
        assert!(!is_loopback_base(base), "{base} 不应识别为回环地址");
    }
    let source = include_str!("../../src/feedback/client.rs");
    assert!(source.contains("direct_agent_with_timeouts"));
    assert!(source.contains("is_loopback_base(&base)"));
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn http_client_create_status_and_image_roundtrip() {
    let detail = r#"{"ok":true,"number":42,"status":"fixed","status_label":"已修复","title":"标题","created_at":"2026-12-21T01:02:03Z","images":["/v1/feedback/images/abc.png?n=42"],"replies":[{"body":"已修复","created_at":null}]}"#;
    let server = MockServer::start(vec![
        MockResponse {
            status: 201,
            content_type: "application/json",
            body: br#"{"ok":true,"number":42,"token":"cap-token-42","tracking_id":"42"}"#.to_vec(),
        },
        MockResponse {
            status: 200,
            content_type: "application/json",
            body: detail.as_bytes().to_vec(),
        },
        MockResponse {
            status: 200,
            content_type: "image/png",
            body: png_bytes(),
        },
    ]);
    let client = FeedbackClient::new(&server.base).expect("创建客户端");
    let api: &dyn FeedbackApi = &client;
    let created = api.create(&sample_request()).expect("提交成功");
    assert_eq!(created.number, 42);
    assert_eq!(created.token, "cap-token-42");
    assert_eq!(created.tracking_label(), "#42");
    assert_eq!(
        client.status(42, "   ").expect_err("空 token 不得匿名查询"),
        FeedbackError::MissingToken
    );
    let detail = api.status(42, "cap-token-42").expect("查询状态");
    assert_eq!(detail.resolved_status(), FeedbackStatus::Fixed);
    assert_eq!(detail.replies.len(), 1);
    let image = api
        .image("/v1/feedback/images/abc.png?n=42", "cap-token-42")
        .expect("读取图片");
    assert_eq!(image, png_bytes());
    let requests = server.join();
    assert_eq!(requests.len(), 3);
    let head = &requests[0].0;
    assert!(head.starts_with("POST /v1/feedback HTTP/1.1"), "{head}");
    assert!(head.to_ascii_lowercase().contains("multipart/form-data; boundary="));
    assert!(requests[0].1.starts_with(b"------FullfoldFeedback"));
    assert!(requests[1].0.starts_with("GET /v1/feedback/42 HTTP/1.1"), "{}", requests[1].0);
    assert!(
        requests[1].0.to_ascii_lowercase().contains("x-feedback-token: cap-token-42"),
        "{}",
        requests[1].0
    );
    assert!(
        requests[2].0.starts_with("GET /v1/feedback/images/abc.png?n=42 HTTP/1.1"),
        "{}",
        requests[2].0
    );
    assert!(
        requests[2].0.to_ascii_lowercase().contains("x-feedback-token: cap-token-42"),
        "{}",
        requests[2].0
    );
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn http_client_maps_server_errors_without_leaking_details() {
    for (status, body, expected) in [
        (
            400,
            r#"{"ok":false,"error":"empty_description"}"#,
            FeedbackError::Rejected("empty_description".to_string()),
        ),
        (429, r#"{"ok":false,"error":"rate_limited"}"#, FeedbackError::RateLimited),
        (
            503,
            r#"{"ok":false,"error":"service_not_configured"}"#,
            FeedbackError::NotConfigured,
        ),
        (404, r#"{"ok":false,"error":"not_found"}"#, FeedbackError::NotFound),
        (500, r#"{"ok":false,"error":"github_error"}"#, FeedbackError::Server),
        (413, r#"{"ok":false,"error":"payload_too_large"}"#, FeedbackError::TooLarge),
    ] {
        let server = MockServer::start(vec![MockResponse {
            status,
            content_type: "application/json",
            body: body.as_bytes().to_vec(),
        }]);
        let client = FeedbackClient::new(&server.base).unwrap();
        let error = client.create(&sample_request()).expect_err("应返回错误");
        assert_eq!(error, expected);
        assert!(!error.message_key().is_empty());
        let _ = server.join();
    }

    // 非回环 HTTP / 缺失地址视为未配置，不发起请求。
    assert!(matches!(
        FeedbackClient::new("http://example.com"),
        Err(FeedbackError::NotConfigured)
    ));
    assert!(matches!(
        FeedbackClient::new("ftp://example.com"),
        Err(FeedbackError::NotConfigured)
    ));
    let server = MockServer::start(vec![]);
    let client = FeedbackClient::new(&server.base).unwrap();
    assert!(matches!(
        client.image("http://example.com/evil.png", "cap-token"),
        Err(FeedbackError::Server)
    ));
    assert!(matches!(
        client.image("https://other.example.com/evil.png", "cap-token"),
        Err(FeedbackError::Server)
    ));
}

#[test]
fn ui_state_prevents_duplicate_submit_keeps_draft_on_failure_and_clears_on_success() {
    let mut state = FeedbackState::default();
    assert!(state.begin_submit());
    assert!(!state.begin_submit(), "提交中禁止重复提交");
    assert_eq!(state.submit, FeedbackSubmitState::Submitting);

    state.description = "草稿".to_string();
    state.attachments.push(FeedbackAttachment {
        bytes: png_bytes(),
        kind: ImageKind::Png,
        preview: None,
    });
    state.apply_submit_failure(FeedbackError::Network);
    assert!(state.submit.allows_submit());
    assert_eq!(state.description, "草稿", "失败后保留描述草稿");
    assert_eq!(state.attachments.len(), 1, "失败后保留附件草稿");

    // 超限拦截：当前 1 张再选 3 张应整体拒绝。
    let incoming: Vec<FeedbackAttachment> = (0..3)
        .map(|_| FeedbackAttachment {
            bytes: png_bytes(),
            kind: ImageKind::Png,
            preview: None,
        })
        .collect();
    assert_eq!(
        state.add_attachments(incoming),
        Err(ValidationError::TooManyScreenshots.message_key())
    );
    assert_eq!(state.attachments.len(), 1);
    assert_eq!(
        state.attachment_error,
        Some(ValidationError::TooManyScreenshots.message_key())
    );
    let two: Vec<FeedbackAttachment> = (0..2)
        .map(|_| FeedbackAttachment {
            bytes: png_bytes(),
            kind: ImageKind::Png,
            preview: None,
        })
        .collect();
    assert_eq!(state.add_attachments(two), Ok(()));
    assert_eq!(state.attachments.len(), 3);

    state.description = "   ".to_string();
    assert!(!state.validate_description_field());
    assert_eq!(
        state.description_error,
        Some(ValidationError::EmptyDescription.message_key())
    );
    state.description = "有效描述".to_string();
    assert!(state.validate_description_field());

    assert!(state.begin_submit());
    assert!(state.submit.is_submitting());
    state.apply_submit_success(
        77,
        "#77".to_string(),
        vec![FeedbackRecord::new(77, "t77"), FeedbackRecord::new(12, "t12")],
    );
    assert_eq!(
        state.submit.success(),
        Some((77, "#77"))
    );
    assert!(!state.begin_submit(), "成功态禁止重复提交");
    assert!(state.description.is_empty());
    assert!(state.attachments.is_empty());
    assert_eq!(state.records.len(), 2);
    assert_eq!(state.records[0].number, 77);
    assert_eq!(state.records[0].usable_token(), Some("t77"));
    assert_eq!(state.records[1].number, 12);
    assert!(matches!(
        state.details.get(&77),
        Some(FeedbackDetailState::Loading)
    ));
    state.reset_after_success();
    assert!(state.submit.allows_submit());
    assert!(state.description_error.is_none());
}


#[test]
fn attachment_read_blocks_submit_and_duplicate_drop_and_invalidates_late_results() {
    let mut state = FeedbackState::default();
    let first = state.begin_attachment_read(1).expect("空闲时可开始读取");
    assert!(state.attachment_busy);
    assert!(
        !state.begin_submit(),
        "读取附件期间不得进入提交，避免提交快照与读取完成竞态"
    );
    assert_eq!(state.submit, FeedbackSubmitState::Idle);
    assert_eq!(
        state.begin_attachment_read(1),
        None,
        "读取期间禁止重复拖入"
    );

    assert!(state.attachment_read_current(first));
    state.finish_attachment_read();
    assert!(!state.attachment_busy);
    assert!(state.begin_submit(), "读取完成后允许提交");

    // 提交成功清空草稿并推进附件代次：任何迟到读取结果都不得写回新草稿。
    state.apply_submit_success(9, "#9".to_string(), vec![FeedbackRecord::new(9, "t9")]);
    assert!(!state.attachment_read_current(first));
    assert!(!state.attachment_busy);
    assert!(state.attachments.is_empty());

    // 已有 3 张时拒绝继续读取并给出既有上限文案。
    for _ in 0..MAX_SCREENSHOTS {
        state
            .add_attachments(vec![FeedbackAttachment {
                bytes: png_bytes(),
                kind: ImageKind::Png,
                preview: None,
            }])
            .unwrap();
    }
    assert_eq!(state.begin_attachment_read(1), None);
    assert_eq!(
        state.attachment_error,
        Some(ValidationError::TooManyScreenshots.message_key())
    );
}

#[test]
fn dropped_batch_over_limit_is_rejected_before_busy_or_read() {
    let mut state = FeedbackState::default();
    assert_eq!(state.begin_attachment_read(MAX_SCREENSHOTS + 1), None);
    assert_eq!(
        state.attachment_error,
        Some(ValidationError::TooManyScreenshots.message_key())
    );
    assert!(!state.attachment_busy, "超限批次不得进入读取 busy 态");
    assert_eq!(state.submit, FeedbackSubmitState::Idle);

    // 已有 2 张时再拖 2 张：整批拒绝，仍不进入 busy，也不改变已有附件。
    for _ in 0..2 {
        state
            .add_attachments(vec![FeedbackAttachment {
                bytes: png_bytes(),
                kind: ImageKind::Png,
                preview: None,
            }])
            .unwrap();
    }
    assert_eq!(state.begin_attachment_read(2), None);
    assert_eq!(
        state.attachment_error,
        Some(ValidationError::TooManyScreenshots.message_key())
    );
    assert!(!state.attachment_busy);
    assert_eq!(state.attachments.len(), 2);

    // 恰好补满 3 张允许进入读取；已有 2 张 + 1 张可提交。
    assert!(state.begin_attachment_read(1).is_some());
    assert!(state.attachment_busy);
    assert!(state.attachment_error.is_none());
}

#[test]
fn release_endpoint_defaults_and_overrides_share_one_definition() {
    use super::endpoint_defaults::{DEFAULT_RELEASE_ENDPOINT, resolve_compiled_endpoint};
    assert_eq!(DEFAULT_RELEASE_ENDPOINT, "https://feedback-api.fullfold.xyz");
    assert!(endpoint_allowed(DEFAULT_RELEASE_ENDPOINT));
    assert_eq!(resolve_compiled_endpoint(None, true), DEFAULT_RELEASE_ENDPOINT);
    assert_eq!(
        resolve_compiled_endpoint(Some("   "), true),
        DEFAULT_RELEASE_ENDPOINT,
        "正式构建显式空值/空白仍应接通默认公开地址"
    );
    assert_eq!(
        resolve_compiled_endpoint(Some("  https://custom.example.com/  "), true),
        "https://custom.example.com/",
        "非空自定义环境变量始终优先"
    );
    assert_eq!(
        resolve_compiled_endpoint(Some("https://custom.example.com"), false),
        "https://custom.example.com"
    );
    assert_eq!(resolve_compiled_endpoint(None, false), "");
    assert_eq!(
        resolve_compiled_endpoint(Some("  "), false),
        "",
        "quick/dev 未设或空白保持未配置"
    );
    // 运行期覆盖与空值回退语义不变。
    assert_eq!(
        resolve_endpoint(None, Some(DEFAULT_RELEASE_ENDPOINT)),
        Some(DEFAULT_RELEASE_ENDPOINT.to_string())
    );
    assert_eq!(
        resolve_endpoint(Some("  "), Some(DEFAULT_RELEASE_ENDPOINT)),
        Some(DEFAULT_RELEASE_ENDPOINT.to_string())
    );
    assert_eq!(resolve_endpoint(Some("  "), None), None);
    assert_eq!(
        FeedbackError::NotConfigured.message_key(),
        "反馈服务暂未配置，暂时无法提交或同步"
    );
    assert!(crate::i18n::has_key(FeedbackError::NotConfigured.message_key()));

    let build_rs = include_str!("../../build.rs");
    assert!(build_rs.contains("include!(\"src/feedback/endpoint_defaults.rs\")"));
    assert!(build_rs.contains("resolve_compiled_endpoint"));
    assert!(build_rs.contains("rerun-if-env-changed=FULLFOLD_FEEDBACK_ENDPOINT"));
    assert!(build_rs.contains("rerun-if-env-changed=PROFILE"));
    assert!(build_rs.contains("release_profile && !dev"));
}

#[test]
fn attachment_picker_guard_blocks_duplicate_open_drop_and_submit_until_cancel_or_read() {
    let mut state = FeedbackState::default();
    assert!(!state.attachment_working());
    assert!(state.begin_attachment_pick());
    assert!(state.attachment_picking);
    assert!(state.attachment_working());
    assert!(!state.begin_attachment_pick(), "选择器打开期间不得重复打开");
    assert_eq!(
        state.begin_attachment_read(1),
        None,
        "选择器打开期间拒绝拖入/读取，避免两路并发"
    );
    assert!(!state.begin_submit(), "选择器打开期间不得提交");

    // 取消选择：释放占位、无错误、不开始读取。
    state.finish_attachment_pick();
    assert!(!state.attachment_working());
    assert!(state.attachment_error.is_none());
    assert!(state.attachments.is_empty());

    // 选中图片：释放占位后与拖拽共用 begin_attachment_read 整批校验/代次。
    assert!(state.begin_attachment_pick());
    state.finish_attachment_pick();
    let rejected = state.begin_attachment_read(MAX_SCREENSHOTS + 1);
    assert_eq!(rejected, None, "超限整批拒绝");
    assert_eq!(
        state.attachment_error,
        Some(ValidationError::TooManyScreenshots.message_key())
    );
    assert!(!state.attachment_busy);
    let generation = state.begin_attachment_read(2).expect("合法批次开始读取");
    assert!(state.attachment_busy);
    assert!(state.attachment_read_current(generation));
    state.finish_attachment_read();
    assert!(!state.attachment_working());
}

#[test]
fn feedback_ui_click_picker_and_image_wording_stay_wired() {
    let ui = include_str!("../../src/ui/settings/feedback.rs");
    let actions = include_str!("../../src/app/feedback_actions.rs");
    let pick = include_str!("../../src/pick.rs");
    let dict = include_str!("../../src/i18n/dict_feedback.rs");
    assert!(ui.contains("feedback_pick_screenshots"));
    assert!(ui.contains(".on_click(cx.listener"));
    assert!(ui.contains("cx.stop_propagation()"));
    assert!(ui.contains("feedback_add_dropped_screenshots"));
    assert!(ui.contains("拖拽图片到这里，或点击选择图片"));
    assert!(ui.contains("可点击选择多张图片"));
    assert!(ui.contains("最多上传 3 张图片"));
    assert!(ui.contains("图片 {index}"));
    assert!(ui.contains("移除图片"));
    assert!(!ui.contains("截图"), "反馈界面不得再出现旧「截图」文案");
    assert!(!dict.contains("截图"), "反馈词典不得残留旧「截图」文案");
    assert!(actions.contains("fn feedback_pick_screenshots"));
    assert!(actions.contains("begin_attachment_pick"));
    assert!(actions.contains("finish_attachment_pick"));
    assert!(actions.contains("begin_attachment_read"));
    assert!(actions.contains("this.feedback_add_dropped_screenshots(paths, cx)"));
    assert!(pick.contains("FEEDBACK_IMAGE_EXTENSIONS"));
    assert!(pick.contains(".pick_files()"));
    assert!(pick.contains(".set_parent(window)"));
    assert!(pick.contains("\"png\", \"jpg\", \"jpeg\", \"webp\", \"gif\""));
    assert!(ui.contains("configured_endpoint().is_some()"));
    assert!(ui.contains("反馈服务暂未配置，暂时无法提交或同步"));
    assert_eq!(
        crate::i18n::translate_for(
            crate::i18n::Lang::En,
            "拖拽图片到这里，或点击选择图片"
        ),
        "Drop images here, or click to choose images"
    );
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "图片 {index}"),
        "Image {index}"
    );
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "最多上传 3 张图片"),
        "Up to 3 images"
    );
}
