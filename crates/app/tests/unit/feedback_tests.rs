//! 意见反馈模型、脱敏、本地存储、multipart 与 HTTP 客户端测试（由 `feedback/mod.rs` 挂载）。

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
        app_version: Some("0.1.6".to_string()),
        os_version: Some("Windows 11 10.0.22631".to_string()),
        diagnostics: Some("2026-12-21T00:00:00Z INFO <path>".to_string()),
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

    let mut request = sample_request();
    request.diagnostics = Some("x".repeat(MAX_DIAGNOSTICS_BYTES + 1));
    assert_eq!(
        validate_request(&request),
        Err(ValidationError::DiagnosticsTooLarge)
    );
    assert_eq!(
        ValidationError::TooManyScreenshots.message_key(),
        "最多上传 3 张截图"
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
        tracking_id: None,
    };
    assert_eq!(created.tracking_label(), "#42");
    let created = CreatedFeedback {
        number: 42,
        tracking_id: Some("42".to_string()),
    };
    assert_eq!(created.tracking_label(), "#42");
    let created = CreatedFeedback {
        number: 42,
        tracking_id: Some("#042".to_string()),
    };
    assert_eq!(created.tracking_label(), "#042");
}

#[test]
fn log_redaction_removes_local_paths_urls_and_secrets() {
    let windows = "2026-12-21T00:00:00Z INFO  fullfold 0.1.6 启动（dev）pid=1 log=C:\\Users\\alice\\AppData\\Local\\fullfold-dev\\logs\\fullfold.log";
    let redacted = redact_log_line(windows);
    assert!(redacted.contains("<path>"), "{redacted}");
    assert!(!redacted.contains("alice"), "{redacted}");
    assert!(!redacted.contains("Users"), "{redacted}");
    assert!(redacted.starts_with("2026-12-21T00:00:00Z INFO"), "{redacted}");

    let unix = "ERROR at /Users/alice/Library/Logs/fullfold/fullfold.log:12:5";
    let redacted = redact_log_line(unix);
    assert!(!redacted.contains("alice"), "{redacted}");
    assert!(redacted.contains("<path>"), "{redacted}");

    let url = "WARN GET https://example.com/private?title=secret failed";
    let redacted = redact_log_line(url);
    assert!(!redacted.contains("example.com"), "{redacted}");
    assert!(!redacted.contains("secret"), "{redacted}");
    assert!(redacted.contains("<url>"), "{redacted}");
    assert!(redacted.contains("failed"), "{redacted}");

    let bearer = concat!("DEBUG Authorization: Bearer ghp", "_abcdefghijklmnopqrstuvwxyz0123456789");
    let redacted = redact_log_line(bearer);
    assert!(!redacted.contains("ghp_"), "{redacted}");
    assert!(redacted.contains("<redacted>"), "{redacted}");
    let secret = concat!("token=sk", "-abcdefghijklmnopqrstuvwxyz");
    let redacted = redact_log_line(secret);
    assert!(!redacted.contains("sk-abc"), "{redacted}");

    let normal = "ERROR 保存失败：网络中断";
    assert_eq!(redact_log_line(normal), normal);

    let file_url = "open file:///Users/bob/Documents/private.html";
    let redacted = redact_log_line(file_url);
    assert!(!redacted.contains("bob"), "{redacted}");
    assert!(redacted.contains("<path>"), "{redacted}");
}

#[test]
fn log_tail_is_bounded_by_lines_and_bytes_with_valid_utf8() {
    let raw: String = (0..320)
        .map(|index| format!("line-{index:03} 中文内容"))
        .collect::<Vec<_>>()
        .join("\n");
    let tail = redact_and_tail_logs(&raw, MAX_DIAGNOSTICS_BYTES, MAX_LOG_LINES);
    let lines: Vec<&str> = tail.lines().collect();
    assert_eq!(lines.len(), MAX_LOG_LINES);
    assert!(lines[0].starts_with("line-120"));
    assert!(lines[MAX_LOG_LINES - 1].starts_with("line-319"));
    assert!(!tail.contains("/Users/") && !tail.contains("C:\\"));

    let tail = redact_and_tail_logs(&raw, 40, 200);
    assert!(tail.len() <= 40, "len={} tail={tail}", tail.len());
    assert!(tail.ends_with("内容"));
    assert!(std::str::from_utf8(tail.as_bytes()).is_ok());
}

#[test]
fn local_store_persists_numbers_dedup_caps_and_survives_corruption() {
    let dir = tempfile::tempdir().unwrap();
    let path = FeedbackStore::store_path(dir.path());
    assert_eq!(path.file_name().and_then(|s| s.to_str()), Some(STORE_FILE));
    assert_eq!(FeedbackStore::load(&path), FeedbackStore::default());

    let mut store = FeedbackStore::default();
    for number in 1..=60u64 {
        store.add(number);
    }
    store.add(0);
    store.add(55);
    assert_eq!(store.issues.len(), MAX_STORED_ISSUES);
    assert_eq!(store.issues[0], 55);
    assert_eq!(store.issues.iter().filter(|n| **n == 55).count(), 1);
    store.save(&path).expect("保存反馈编号");
    let loaded = FeedbackStore::load(&path);
    assert_eq!(loaded, store);

    // 覆盖已有文件（模拟再次提交追加）。
    store.add(999);
    store.save(&path).expect("再次保存");
    assert_eq!(FeedbackStore::load(&path).issues[0], 999);

    std::fs::write(&path, b"{broken json").unwrap();
    assert_eq!(FeedbackStore::load(&path), FeedbackStore::default());

    std::fs::write(&path, r#"{"issues":[3,0,3,2]}"#).unwrap();
    assert_eq!(FeedbackStore::load(&path).issues, vec![3, 2]);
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
        resolve_image_url("http://127.0.0.1:1234/", "https://img.example.com/a.png"),
        Some("https://img.example.com/a.png".to_string())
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
    assert!(text.contains("name=\"diagnostics\"\r\n\r\n2026-12-21T00:00:00Z INFO <path>\r\n"));
    assert!(text.contains("filename=\"screenshot-1.png\""));
    assert!(text.contains("Content-Type: image/png\r\n\r\n"));
    assert!(text.contains("filename=\"screenshot-2.jpg\""));
    assert!(text.contains("Content-Type: image/jpeg\r\n\r\n"));
    assert!(text.ends_with("--BOUNDARY123--\r\n"));
    assert!(body.windows(png_bytes().len()).any(|window| window == png_bytes()));

    let mut minimal = sample_request();
    minimal.screenshots.clear();
    minimal.app_version = None;
    minimal.os_version = None;
    minimal.diagnostics = None;
    let text = String::from_utf8_lossy(&build_multipart_body(&minimal, "B")).to_string();
    assert!(!text.contains("app_version"));
    assert!(!text.contains("os_version"));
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
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if Instant::now() >= deadline {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                handle_connection(stream, &response, &recorded);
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
) {
    use std::io::BufRead;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let mut head = String::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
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
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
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
fn http_client_create_status_and_image_roundtrip() {
    let detail = r#"{"ok":true,"number":42,"status":"fixed","status_label":"已修复","title":"标题","created_at":"2026-12-21T01:02:03Z","images":["/v1/feedback/images/abc.png"],"replies":[{"body":"已修复","created_at":null}]}"#;
    let server = MockServer::start(vec![
        MockResponse {
            status: 201,
            content_type: "application/json",
            body: br#"{"ok":true,"number":42,"tracking_id":"42"}"#.to_vec(),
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
    assert_eq!(created.tracking_label(), "#42");
    let detail = api.status(42).expect("查询状态");
    assert_eq!(detail.resolved_status(), FeedbackStatus::Fixed);
    assert_eq!(detail.replies.len(), 1);
    let image = api
        .image("/v1/feedback/images/abc.png")
        .expect("读取图片");
    assert_eq!(image, png_bytes());
    let requests = server.join();
    assert_eq!(requests.len(), 3);
    let head = &requests[0].0;
    assert!(head.starts_with("POST /v1/feedback HTTP/1.1"), "{head}");
    assert!(head.to_ascii_lowercase().contains("multipart/form-data; boundary="));
    assert!(requests[0].1.starts_with(b"------FullfoldFeedback"));
    assert!(requests[1].0.starts_with("GET /v1/feedback/42 HTTP/1.1"));
    assert!(requests[2].0.starts_with("GET /v1/feedback/images/abc.png HTTP/1.1"));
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
        client.image("http://example.com/evil.png"),
        Err(FeedbackError::Server)
    ));
}

#[test]
fn ui_state_prevents_duplicate_submit_keeps_draft_on_failure_and_clears_on_success() {
    let mut state = FeedbackState::default();
    assert!(state.include_diagnostics, "诊断信息默认勾选");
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
    state.apply_submit_success(77, "#77".to_string(), vec![77, 12]);
    assert_eq!(
        state.submit.success(),
        Some((77, "#77"))
    );
    assert!(!state.begin_submit(), "成功态禁止重复提交");
    assert!(state.description.is_empty());
    assert!(state.attachments.is_empty());
    assert_eq!(state.records, vec![77, 12]);
    assert!(matches!(
        state.details.get(&77),
        Some(FeedbackDetailState::Loading)
    ));
    state.reset_after_success();
    assert!(state.submit.allows_submit());
    assert!(state.description_error.is_none());
}
