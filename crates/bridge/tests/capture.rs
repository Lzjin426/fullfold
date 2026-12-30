mod common;

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::json;
use fullfold_bridge::{CaptureReport, CaptureRequest, generate_pair_code, token_path_for};
use fullfold_core::CaptureKind;

use common::{request, request_declared, start_bridge, token};

#[test]
fn capture_images_and_article_are_forwarded() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);

    let (seen_tx, seen_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        for _ in 0..2 {
            let request = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let CaptureRequest { payload, reply } = request;
            reply
                .send(Ok(CaptureReport {
                    accepted: 1,
                    duplicates: 0,
                    duplicate_skipped: 0,
                    failed: vec![("https://bad/image.png".to_string(), "http_404".to_string())],
                    items: vec!["cap_test".to_string()],
                    warnings: vec![],
                }))
                .unwrap();
            seen_tx.send(payload).unwrap();
        }
    });

    let images = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {
            "url": "https://example.com/post",
            "title": "页面标题",
            "site": "example.com",
            "author": "作者",
            "private_url": "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=TOKEN_123"
        },
        "images": [
            {"url": "https://example.com/a.jpg", "alt": "A", "caption": "CA", "width": 10, "height": 20, "role": "cover"}
        ]
    }))
    .unwrap();
    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(&images));
    assert_eq!(status, 200);
    assert_eq!(body["accepted"], 1);
    assert_eq!(body["failed"][0]["reason"], "http_404");
    assert_eq!(body["items"][0], "cap_test");

    let article = serde_json::to_vec(&json!({
        "kind": "article",
        "source": {"url": "https://example.com/post", "title": "文章", "site": "example.com"},
        "article": {"markdown": "# 文章\n\n正文", "html": "<h1>文章</h1>", "text": "正文", "reading_min": 3},
        "site_icon": "data:image/png;base64,iVBORw0KGgo=",
        "author_avatar": "data:image/png;base64,iVBORw0KGgo="
    }))
    .unwrap();
    let (status, _) = request(addr, "POST", "/v1/capture", Some(&token), Some(&article));
    assert_eq!(status, 200);

    worker.join().unwrap();
    let first = seen_rx.recv().unwrap();
    assert_eq!(first.kind, CaptureKind::Images);
    assert_eq!(first.source.url, "https://example.com/post");
    assert_eq!(first.source.title, "页面标题");
    assert_eq!(
        first.source.private_url.as_deref(),
        Some("https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=TOKEN_123"),
        "小红书最小私有打开链接必须原样透传给核心库"
    );
    assert_eq!(first.images.len(), 1);
    assert_eq!(first.images[0].alt, "A");
    assert_eq!(first.images[0].role, "cover");
    let second = seen_rx.recv().unwrap();
    assert_eq!(second.kind, CaptureKind::Article);
    assert_eq!(second.article.as_ref().unwrap().reading_min, 3);
    assert_eq!(second.article.as_ref().unwrap().markdown, "# 文章\n\n正文");
    assert_eq!(
        second.site_icon.as_deref(),
        Some("data:image/png;base64,iVBORw0KGgo="),
        "站点图标必须原样透传给核心库"
    );
    assert_eq!(first.site_icon, None, "旧载荷没有 site_icon 时为 None");
    assert_eq!(
        second.author_avatar.as_deref(),
        Some("data:image/png;base64,iVBORw0KGgo="),
        "作者头像必须原样透传给核心库"
    );
    assert_eq!(first.author_avatar, None, "旧载荷没有 author_avatar 时为 None");
}

#[test]
fn accepts_full_document_snapshot_above_four_megabytes() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);
    let worker = thread::spawn(move || {
        let request = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let CaptureRequest { payload, reply } = request;
        let html_len = payload.article.as_ref().map(|a| a.html.len()).unwrap_or(0);
        reply
            .send(Ok(CaptureReport {
                accepted: 1,
                ..Default::default()
            }))
            .unwrap();
        html_len
    });

    // 高保真整页快照会内联样式表，5MB 属于正常范围（旧上限 4MB 会直接拒绝）。
    let style = "a{color:#f25c3b}".repeat(350_000);
    let html = format!("<!doctype html><html><head><style>{style}</style></head><body><p>x</p></body></html>");
    assert!(html.len() > 4 * 1024 * 1024);
    assert!(html.len() < fullfold_bridge::MAX_HTML_BYTES);
    let body = serde_json::to_vec(&json!({
        "kind": "article",
        "source": {"url": "https://example.com/post", "title": "快照"},
        "article": {"markdown": "# 快照", "html": html, "text": "", "reading_min": 1}
    }))
    .unwrap();
    let (status, res) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 200, "snapshot body={res}");
    let forwarded = worker.join().unwrap();
    assert!(forwarded > 4 * 1024 * 1024, "forwarded={forwarded}");
}

#[test]
fn limits_bad_json_unknown_kind_and_bad_token() {
    let (tx, _rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);

    let (status, body) = request_declared(
        addr,
        "POST",
        "/v1/capture",
        Some(&token),
        fullfold_bridge::MAX_BODY_BYTES + 1,
        &[],
    );
    assert_eq!(status, 413);
    assert_eq!(body["error"], "too_large");

    let mut many = Vec::new();
    for index in 0..=fullfold_bridge::MAX_PAGE_IMAGES {
        many.push(json!({"url": format!("https://example.com/{index}.jpg")}));
    }
    let body = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://example.com"},
        "images": many
    }))
    .unwrap();
    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 413);
    assert_eq!(body["error"], "too_many_images");

    // 文章图片上限 500：501 张返回 too_many_images，而不是沿用页面批量 50 张。
    let mut many_article = Vec::new();
    for index in 0..=fullfold_bridge::MAX_ARTICLE_IMAGES {
        many_article.push(json!({"url": format!("https://example.com/{index}.jpg")}));
    }
    let body = serde_json::to_vec(&json!({
        "kind": "article",
        "source": {"url": "https://example.com"},
        "article": {"markdown": "# x", "html": "", "text": "", "reading_min": 1},
        "images": many_article
    }))
    .unwrap();
    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 413);
    assert_eq!(body["error"], "too_many_images");

    let long_markdown = "a".repeat(fullfold_bridge::MAX_MARKDOWN_BYTES + 1);
    let body = serde_json::to_vec(&json!({
        "kind": "article",
        "article": {"markdown": long_markdown, "html": "", "text": "", "reading_min": 1}
    }))
    .unwrap();
    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 413, "markdown body={body}");
    assert_eq!(body["error"], "markdown_too_large");

    let long_html = "a".repeat(fullfold_bridge::MAX_HTML_BYTES + 1);
    let body = serde_json::to_vec(&json!({
        "kind": "article",
        "article": {"markdown": "# x", "html": long_html, "text": "", "reading_min": 1}
    }))
    .unwrap();
    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 413, "html body={body}");
    assert_eq!(body["error"], "html_too_large");

    let (status, body) = request(addr, "POST", "/v1/capture", Some(&token), Some(b"{bad"));
    assert_eq!(status, 400);
    assert_eq!(body["error"], "bad_request");

    let (status, body) = request(
        addr,
        "POST",
        "/v1/capture",
        Some(&token),
        Some(br#"{"kind":"unknown"}"#),
    );
    assert_eq!(status, 422);
    assert_eq!(body["error"], "unsupported_type");

    let (status, body) = request(addr, "POST", "/v1/capture", Some("nope"), Some(b"{}"));
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_token");

    // 端口探测/生成器基本形状。
    assert_eq!(token_path_for("C:/lib").file_name().unwrap(), "bridge.json");
    assert_eq!(generate_pair_code().len(), 6);
}

#[test]
fn capture_forwards_inline_base64_tags_folders_note_and_check_url() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(Some("lib1"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);

    let (status, body) = request(
        addr,
        "GET",
        "/v1/check?url=https%3A%2F%2Fexample.com%2Fpost",
        Some(&token),
        None,
    );
    assert_eq!(status, 200);
    assert_eq!(body["saved"], false);

    let (seen_tx, seen_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let req = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        req.reply
            .send(Ok(CaptureReport {
                accepted: 1,
                ..Default::default()
            }))
            .unwrap();
        seen_tx.send(req.payload).unwrap();
    });

    let body = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://x.com/test/status/1", "title": "推文图", "site": "x.com"},
        "images": [{
            "url": "https://pbs.twimg.com/media/abc.png",
            "role": "inline",
            "data_base64": "data:image/png;base64,iVBORw0KGgo="
        }],
        "tags": ["design", "x"],
        "folders": ["fld_01"],
        "note": "好图"
    }))
    .unwrap();
    let (status, _) = request(addr, "POST", "/v1/capture", Some(&token), Some(&body));
    assert_eq!(status, 200);
    worker.join().unwrap();
    let payload = seen_rx.recv().unwrap();
    assert_eq!(
        payload.images[0].data_base64.as_deref(),
        Some("data:image/png;base64,iVBORw0KGgo=")
    );
    assert_eq!(payload.tags, vec!["design", "x"]);
    assert_eq!(payload.folders, vec!["fld_01"]);
    assert_eq!(payload.note, "好图");
}

fn post_capture_with_id(
    addr: std::net::SocketAddr,
    token: &str,
    body: &[u8],
    capture_id: &str,
) -> (u16, serde_json::Value) {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    let head = format!(
        "POST /v1/capture HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nX-Fullfold-Capture-Id: {capture_id}\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .split("\r\n")
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    (status, serde_json::from_str(body).unwrap_or(serde_json::Value::Null))
}

#[test]
fn capture_request_id_retries_share_one_job_and_cached_result() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(Some("lib-idem"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);
    let body = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://example.com/retry", "title": "重试", "site": "example.com"},
        "images": []
    }))
    .unwrap();
    let release = std::sync::Arc::new(std::sync::Barrier::new(2));
    let worker_release = release.clone();
    let worker = thread::spawn(move || {
        let req = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        worker_release.wait();
        req.reply
            .send(Ok(CaptureReport {
                accepted: 1,
                duplicates: 0,
                duplicate_skipped: 0,
                failed: vec![],
                items: vec!["cap_shared".into()],
                warnings: vec![],
            }))
            .unwrap();
        // 同请求号的后续重试不应再投递到后台。
        assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
    });

    let addr1 = addr;
    let token1 = token.clone();
    let body1 = body.clone();
    let first = thread::spawn(move || {
        post_capture_with_id(addr1, &token1, &body1, "cap_req_20261222_01")
    });
    let addr2 = addr;
    let token2 = token.clone();
    let body2 = body.clone();
    let second = thread::spawn(move || {
        post_capture_with_id(addr2, &token2, &body2, "cap_req_20261222_01")
    });
    // 确保两个 HTTP 请求都进入同一个在途任务后再放行后台回执。
    thread::sleep(Duration::from_millis(120));
    release.wait();
    let (status1, value1) = first.join().unwrap();
    let (status2, value2) = second.join().unwrap();
    assert_eq!(status1, 200, "{value1}");
    assert_eq!(status2, 200, "{value2}");
    assert_eq!(value1["items"][0], "cap_shared");
    assert_eq!(value2["items"][0], "cap_shared");

    // 已完成任务在缓存期内直接复活同一结果，不再写库。
    let (status3, value3) =
        post_capture_with_id(addr, &token, &body, "cap_req_20261222_01");
    assert_eq!(status3, 200, "{value3}");
    assert_eq!(value3["items"][0], "cap_shared");
    worker.join().unwrap();
}

#[test]
fn failed_capture_request_id_is_not_cached_and_retry_executes_again() {
    let (tx, rx) = mpsc::channel();
    let handle = start_bridge(Some("lib-retry"), None, tx, None);
    let addr = handle.addr();
    let token = token(addr);
    let body = serde_json::to_vec(&json!({
        "kind": "images",
        "source": {"url": "https://example.com/retry-fail", "title": "重试失败恢复", "site": "example.com"},
        "images": []
    }))
    .unwrap();
    let worker = thread::spawn(move || {
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        first
            .reply
            .send(Err("temporary backend failure".into()))
            .unwrap();
        let second = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        second
            .reply
            .send(Ok(CaptureReport {
                accepted: 1,
                duplicates: 0,
                duplicate_skipped: 0,
                failed: vec![],
                items: vec!["cap_retry_ok".into()],
                warnings: vec![],
            }))
            .unwrap();
        // 成功的同 ID 重试继续走缓存，不得第三次投递。
        assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
    });

    let (failed_status, failed_body) =
        post_capture_with_id(addr, &token, &body, "cap_req_retry_01");
    assert_eq!(failed_status, 500, "{failed_body}");
    assert_eq!(failed_body["error"], "internal");

    let (retry_status, retry_body) =
        post_capture_with_id(addr, &token, &body, "cap_req_retry_01");
    assert_eq!(retry_status, 200, "失败缓存不得让同 ID 重试永久 500：{retry_body}");
    assert_eq!(retry_body["items"][0], "cap_retry_ok");

    let (cached_status, cached_body) =
        post_capture_with_id(addr, &token, &body, "cap_req_retry_01");
    assert_eq!(cached_status, 200, "{cached_body}");
    assert_eq!(cached_body["items"][0], "cap_retry_ok");
    worker.join().unwrap();
}
