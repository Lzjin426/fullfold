//! `POST /v1/capture/video`：原始字节流式写临时文件、先鉴权、限额与元数据校验。

mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use fullfold_bridge::{
    BridgeConfig, BridgeHandle, BridgeStatus, CaptureReport, StatusProvider, VideoCaptureError,
    VideoCaptureRequest, start,
};
use serde_json::{Value, json};

use common::token;

struct VideoBridge {
    handle: BridgeHandle,
    video_rx: Receiver<VideoCaptureRequest>,
    temp_dir: PathBuf,
    _tmp: tempfile::TempDir,
}

fn start_video_bridge(library: Option<&str>, with_video: bool) -> VideoBridge {
    let tmp = tempfile::tempdir().unwrap();
    let temp_dir = tmp.path().join("staging");
    let library = library.map(ToOwned::to_owned);
    let status: Arc<dyn StatusProvider> = Arc::new(move || BridgeStatus {
        library: library.clone(),
        inbox: 0,
        ..Default::default()
    });
    let (capture_tx, _capture_rx) = mpsc::channel();
    let (video_tx, video_rx) = mpsc::channel();
    let mut config = BridgeConfig::new("123456", capture_tx, status)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)));
    if with_video {
        config = config.with_video_capture(video_tx, temp_dir.clone());
    }
    VideoBridge {
        handle: start(config).unwrap(),
        video_rx,
        temp_dir,
        _tmp: tmp,
    }
}

fn encode_meta(value: &Value) -> String {
    base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(value).unwrap())
}

fn sample_meta() -> String {
    encode_meta(&json!({
        "page_url": "https://www.zhihu.com/question/1",
        "page_title": "知乎视频：标题",
        "video_url": "https://vdn3.vzuu.com/HD/abc.mp4?auth_key=1",
        "tags": ["视频"],
        "folders": ["f1"],
        "note": "备注",
    }))
}

struct Upload<'a> {
    token: Option<&'a str>,
    content_length: Option<u64>,
    meta: Option<&'a str>,
    body: &'a [u8],
    /// 只发送 `body` 后直接半关闭写端，模拟上传中断。
    truncate: bool,
}

/// 发送原始请求并解析状态码与 JSON；body 写失败（服务端已提前回复并关闭）不算错。
fn upload(addr: SocketAddr, upload: Upload<'_>) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut head =
        "POST /v1/capture/video HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: video/mp4\r\n"
            .to_string();
    if let Some(token) = upload.token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some(length) = upload.content_length {
        head.push_str(&format!("Content-Length: {length}\r\n"));
    }
    if let Some(meta) = upload.meta {
        head.push_str(&format!("X-Fullfold-Meta: {meta}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let _ = stream.write_all(upload.body);
    if upload.truncate {
        let _ = stream.shutdown(Shutdown::Write);
    }
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    parse_response(&response)
}

fn parse_response(response: &[u8]) -> (u16, Value) {
    let response = String::from_utf8_lossy(response);
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn dir_is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(true)
}

/// 等待目录变空（服务端线程异步清理），超时返回 false。
fn wait_dir_empty(dir: &Path) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if dir_is_empty(dir) {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

fn video_body(len: usize) -> Vec<u8> {
    (0..len as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8)
        .collect()
}

#[test]
fn upload_streams_body_to_temp_file_and_returns_report() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let body = video_body(3 * 1024 * 1024 + 17);
    let expected = body.clone();
    let temp_dir = bridge.temp_dir.clone();
    let video_rx = bridge.video_rx;

    let app = thread::spawn(move || {
        let request = video_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(request.temp_path.parent().unwrap(), temp_dir.as_path());
        assert_eq!(std::fs::read(&request.temp_path).unwrap(), expected);
        assert_eq!(request.meta.page_url, "https://www.zhihu.com/question/1");
        assert_eq!(request.meta.page_title, "知乎视频：标题");
        assert_eq!(
            request.meta.video_url,
            "https://vdn3.vzuu.com/HD/abc.mp4?auth_key=1"
        );
        assert_eq!(request.meta.content_type, "video/mp4");
        assert_eq!(request.meta.tags, vec!["视频".to_string()]);
        assert_eq!(request.meta.folders, vec!["f1".to_string()]);
        assert_eq!(request.meta.note, "备注");
        request
            .reply
            .send(Ok(CaptureReport {
                accepted: 1,
                items: vec!["cap_1".to_string()],
                ..Default::default()
            }))
            .unwrap();
    });

    let meta = sample_meta();
    let (status, response) = upload(
        addr,
        Upload {
            token: Some(&token),
            content_length: Some(body.len() as u64),
            meta: Some(&meta),
            body: &body,
            truncate: false,
        },
    );
    app.join().unwrap();
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["accepted"], 1);
    assert_eq!(response["duplicates"], 0);
    assert_eq!(response["failed"], json!([]));
    assert_eq!(response["items"], json!(["cap_1"]));
    assert!(wait_dir_empty(&bridge.temp_dir), "回复后临时文件不应残留");
}

#[test]
fn unauthorized_upload_is_rejected_before_body_and_not_written() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let meta = sample_meta();
    // 声明 1MB 却一个字节都不发：鉴权必须在读 body 之前完成，否则这里会卡住直到超时。
    let started = Instant::now();
    let (status, body) = upload(
        addr,
        Upload {
            token: Some("deadbeef"),
            content_length: Some(1024 * 1024),
            meta: Some(&meta),
            body: &[],
            truncate: false,
        },
    );
    assert_eq!(status, 401);
    assert_eq!(body["error"], "bad_token");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(dir_is_empty(&bridge.temp_dir));
    assert!(bridge.video_rx.try_recv().is_err());

    let (status, _) = upload(
        addr,
        Upload {
            token: None,
            content_length: Some(16),
            meta: Some(&meta),
            body: &[0u8; 16],
            truncate: false,
        },
    );
    assert_eq!(status, 401);
    assert!(dir_is_empty(&bridge.temp_dir));
}

#[test]
fn missing_or_zero_content_length_is_bad_request() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let meta = sample_meta();
    for content_length in [None, Some(0)] {
        let (status, body) = upload(
            addr,
            Upload {
                token: Some(&token),
                content_length,
                meta: Some(&meta),
                body: &[],
                truncate: false,
            },
        );
        assert_eq!(status, 400, "{content_length:?}");
        assert_eq!(body["error"], "missing_content_length");
    }
    assert!(dir_is_empty(&bridge.temp_dir));
}

#[test]
fn over_limit_is_payload_too_large() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let meta = sample_meta();
    let (status, body) = upload(
        addr,
        Upload {
            token: Some(&token),
            content_length: Some(fullfold_bridge::MAX_VIDEO_BODY_BYTES + 1),
            meta: Some(&meta),
            body: &[],
            truncate: false,
        },
    );
    assert_eq!(status, 413);
    assert_eq!(body["error"], "too_large");
    assert!(dir_is_empty(&bridge.temp_dir));
}

#[test]
fn missing_or_invalid_meta_is_bad_request() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let not_json = base64::engine::general_purpose::STANDARD.encode(b"not json");
    let not_object = encode_meta(&json!(["x"]));
    for meta in [
        None,
        Some("%%%不是base64"),
        Some(not_json.as_str()),
        Some(not_object.as_str()),
    ] {
        let (status, body) = upload(
            addr,
            Upload {
                token: Some(&token),
                content_length: Some(4),
                meta,
                body: b"abcd",
                truncate: false,
            },
        );
        assert_eq!(status, 400, "{meta:?}");
        assert_eq!(body["error"], "bad_meta", "{meta:?}");
    }
    assert!(dir_is_empty(&bridge.temp_dir));
    assert!(bridge.video_rx.try_recv().is_err());
}

#[test]
fn attach_meta_fields_are_parsed() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let video_rx = bridge.video_rx;
    let app = thread::spawn(move || {
        let request = video_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(request.meta.attach_to.as_deref(), Some("cap_01H-abc_9"));
        assert_eq!(request.meta.slot, Some(2));
        assert_eq!(request.meta.name, "片段.mp4");
        assert_eq!(request.meta.page_url, "https://example.com/post");
        request
            .reply
            .send(Ok(CaptureReport {
                accepted: 1,
                items: vec!["cap_01H-abc_9".to_string()],
                ..Default::default()
            }))
            .unwrap();
    });
    let meta = encode_meta(&json!({
        "page_url": "https://example.com/post",
        "video_url": "https://cdn.example.com/a.mp4",
        "attach_to": "cap_01H-abc_9",
        "slot": 2,
        "name": "片段.mp4",
    }));
    let (status, body) = upload(
        addr,
        Upload {
            token: Some(&token),
            content_length: Some(4),
            meta: Some(&meta),
            body: b"abcd",
            truncate: false,
        },
    );
    app.join().unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["items"], json!(["cap_01H-abc_9"]));
}

#[test]
fn attach_meta_without_slot_or_name_is_accepted() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let video_rx = bridge.video_rx;
    let app = thread::spawn(move || {
        let request = video_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(request.meta.attach_to.as_deref(), Some("cap_1"));
        assert_eq!(request.meta.slot, None);
        assert_eq!(request.meta.name, "");
        request.reply.send(Ok(CaptureReport::default())).unwrap();
    });
    let meta = encode_meta(&json!({"attach_to": "cap_1", "slot": null}));
    let (status, body) = upload(
        addr,
        Upload {
            token: Some(&token),
            content_length: Some(4),
            meta: Some(&meta),
            body: b"abcd",
            truncate: false,
        },
    );
    app.join().unwrap();
    assert_eq!(status, 200, "{body}");
}

#[test]
fn invalid_attach_meta_is_bad_request() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let too_long = "a".repeat(129);
    let cases = [
        json!({"attach_to": ""}),
        json!({"attach_to": "   "}),
        json!({"attach_to": "../etc"}),
        json!({"attach_to": "cap 1"}),
        json!({"attach_to": too_long}),
        json!({"attach_to": 123}),
        json!({"attach_to": "cap_1", "slot": -1}),
        json!({"attach_to": "cap_1", "slot": 1.5}),
        json!({"attach_to": "cap_1", "slot": "1"}),
        json!({"attach_to": "cap_1", "slot": 4294967296u64}),
        json!({"attach_to": "cap_1", "name": 5}),
        json!({"slot": 0}),
    ];
    for case in cases {
        let meta = encode_meta(&case);
        let (status, body) = upload(
            addr,
            Upload {
                token: Some(&token),
                content_length: Some(4),
                meta: Some(&meta),
                body: b"abcd",
                truncate: false,
            },
        );
        assert_eq!(status, 400, "{case}");
        assert_eq!(body["error"], "bad_meta", "{case}");
    }
    assert!(dir_is_empty(&bridge.temp_dir));
    assert!(bridge.video_rx.try_recv().is_err());
}

#[test]
fn interrupted_upload_cleans_temp_file() {
    let bridge = start_video_bridge(Some("lib1"), true);
    let addr = bridge.handle.addr();
    let token = token(addr);
    let meta = sample_meta();
    let partial = video_body(64 * 1024);
    let (status, _) = upload(
        addr,
        Upload {
            token: Some(&token),
            content_length: Some(1024 * 1024),
            meta: Some(&meta),
            body: &partial,
            truncate: true,
        },
    );
    assert_ne!(status, 200);
    assert!(wait_dir_empty(&bridge.temp_dir), "中断后临时文件应被删除");
    assert!(
        bridge
            .video_rx
            .recv_timeout(Duration::from_millis(200))
            .is_err(),
        "中断的上传不应交给 app"
    );
}

#[test]
fn no_library_or_unconfigured_is_conflict() {
    let meta = sample_meta();
    for (library, with_video) in [(None, true), (Some("lib1"), false)] {
        let bridge = start_video_bridge(library, with_video);
        let addr = bridge.handle.addr();
        let token = token(addr);
        let (status, body) = upload(
            addr,
            Upload {
                token: Some(&token),
                content_length: Some(4),
                meta: Some(&meta),
                body: b"abcd",
                truncate: false,
            },
        );
        assert_eq!(status, 409, "{library:?} {with_video}");
        assert_eq!(body["error"], "no_library");
        assert!(dir_is_empty(&bridge.temp_dir));
    }
}

#[test]
fn app_errors_map_to_http_status() {
    let cases = [
        (
            VideoCaptureError::NotVideo("不是视频".to_string()),
            422,
            "not_video",
        ),
        (
            VideoCaptureError::UnsupportedPlatform("此平台暂不支持".to_string()),
            422,
            "unsupported_platform",
        ),
        (
            VideoCaptureError::Internal("磁盘满".to_string()),
            500,
            "internal",
        ),
        (
            VideoCaptureError::ArticleNotFound("文章 cap_x".to_string()),
            404,
            "article_not_found",
        ),
    ];
    for (error, expected_status, expected_code) in cases {
        let bridge = start_video_bridge(Some("lib1"), true);
        let addr = bridge.handle.addr();
        let token = token(addr);
        let video_rx = bridge.video_rx;
        let app = thread::spawn(move || {
            let request = video_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            request.reply.send(Err(error)).unwrap();
        });
        let meta = sample_meta();
        let (status, body) = upload(
            addr,
            Upload {
                token: Some(&token),
                content_length: Some(4),
                meta: Some(&meta),
                body: b"<htm",
                truncate: false,
            },
        );
        app.join().unwrap();
        assert_eq!(status, expected_status, "{body}");
        assert_eq!(body["error"], expected_code);
        assert!(body["detail"].is_string());
        assert!(wait_dir_empty(&bridge.temp_dir));
    }
}
