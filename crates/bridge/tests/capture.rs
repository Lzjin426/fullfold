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
                    failed: vec![("https://bad/image.png".to_string(), "http_404".to_string())],
                    items: vec!["cap_test".to_string()],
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
            "author": "作者"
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
