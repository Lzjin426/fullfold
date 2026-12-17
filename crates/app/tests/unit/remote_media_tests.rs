//! 正文原位在线播放：直链校验、播放页隔离、受控匿名 Range 中继、
//! 取消/挂载失效、Range 语义与公网解析校验回归。

#![cfg(any(target_os = "windows", target_os = "macos"))]

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::relay::{
    ClientRange, MAX_RELAY_CHUNK, RelayNet, mount_is_current, parse_client_range,
    read_body_cancellable, relay_with_net, relay_with_net_failure,
};
use super::*;
use crate::platform::webview::protocol::{
    MountedSnapshot, VideoPage, player_html, respond,
};
use crate::platform::webview::video_player::{VideoIpcEvent, parse_video_ipc_message};

fn video_with_media(media_url: Option<&str>) -> ItemVideo {
    ItemVideo {
        id: "v1".to_string(),
        page_url: "https://example.com/article/1".to_string(),
        media_url: media_url.map(str::to_string),
        ..Default::default()
    }
}

#[::core::prelude::v1::test]
fn online_media_url_only_accepts_public_credential_free_progressive_links() {
    assert_eq!(online_media_url(&video_with_media(None)), None);
    for bad in [
        "",
        "blob:https://example.com/abc",
        "data:video/mp4;base64,AAAA",
        "file:///tmp/v.mp4",
        "http://10.0.0.8/v.mp4",
        "http://192.168.1.2/v.mp4",
        "http://localhost./v.mp4",
        "http://127.0.0.1/v.mp4",
        "https://alice:secret@cdn.example.com/v.mp4",
        "https://alice@cdn.example.com/v.mp4",
        "https://cdn.example.com/live/master.m3u8?token=1",
        "https://cdn.example.com/live/manifest.MPD",
    ] {
        assert_eq!(
            online_media_url(&video_with_media(Some(bad))),
            None,
            "不得把不可控地址当作在线播放直链：{bad}"
        );
    }
    assert_eq!(
        online_media_url(&video_with_media(Some("  https://cdn.example.com/a/v.mp4?sig=1  "))),
        Some("https://cdn.example.com/a/v.mp4?sig=1".to_string())
    );
}

#[::core::prelude::v1::test]
fn no_direct_link_reason_is_accurate_and_never_claims_login_required() {
    let empty = no_direct_link_reason(&video_with_media(None));
    assert!(empty.contains("没有公开的视频直链"));
    assert!(empty.contains("可能需登录"), "只能给出可能原因：{empty}");
    assert!(!empty.contains("一定需要登录"));
    let manifest = no_direct_link_reason(&video_with_media(Some("https://cdn.example.com/a.m3u8")));
    assert!(manifest.contains("分片流"));
    let restricted = no_direct_link_reason(&video_with_media(Some("http://10.0.0.8/a.mp4")));
    assert!(restricted.contains("无法在正文直接访问"));
    assert!(restricted.contains("可能"));
}

#[::core::prelude::v1::test]
fn remote_video_page_keeps_remote_url_out_of_player_html() {
    let dir = std::env::temp_dir().join(format!("fullfold-remote-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let secret_url = "https://cdn.example.com/video.mp4?sig=SECRET_TOKEN&exp=123";
    assert_eq!(
        video_page_for_remote("v1", "标题", None, "http://10.0.0.8/v.mp4", &dir, true, None, false),
        None,
        "私网直链必须被拒绝"
    );
    assert_eq!(
        video_page_for_remote(
            "v1",
            "标题",
            None,
            "https://alice:secret@cdn.example.com/v.mp4",
            &dir,
            true,
            None,
            false
        ),
        None,
        "带凭据直链必须被拒绝"
    );
    let mut page = video_page_for_remote("v1", "标题<>&", None, secret_url, &dir, true, Some(12.5), false)
        .expect("公网直链应可构造远程播放页");
    assert_eq!(page.file, "");
    assert_eq!(page.remote_url.as_deref(), Some(secret_url));
    page.attempt = 7;
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &crate::platform::webview::VideoPlayerOptions::default(),
        9,
        true,
    );
    assert!(
        !html.contains("cdn.example.com") && !html.contains("SECRET_TOKEN"),
        "远程直链不得进入播放页 HTML"
    );
    assert!(html.contains("__media__?v=v1&amp;g=9"), "播放页只能请求本地中继路径");
    assert!(html.contains("controls"), "必须沿用原生控制条");
    assert!(html.contains("attempt=7"), "播放页必须携带本次播放尝试编号");
    assert!(html.contains("video-error"), "远程播放页必须回传加载失败事件");
    assert!(html.contains("video-state"), "播放页必须回传播放/暂停状态");
    assert!(
        html.contains("在线视频加载失败"),
        "远程失败文案不得沿用本地文件移动/删除文案"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn video_error_and_playback_state_ipc_reject_stale_callbacks() {
    let message = r#"{"type":"video-error","video_id":"v1","code":4,"generation":3,"attempt":2}"#;
    assert_eq!(
        parse_video_ipc_message(message),
        Some(VideoIpcEvent::Error {
            video_id: "v1".to_string(),
            code: 4,
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-error","video_id":"../x","code":1}"#),
        None
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-state","video_id":"v1","paused":true,"generation":3,"attempt":2}"#
        ),
        Some(VideoIpcEvent::PlaybackState {
            video_id: "v1".to_string(),
            paused: true,
        })
    );
    let parse = crate::platform::webview::video_player::parse_mounted_video_event;
    assert!(parse(message, "v1", 3, Some(2)).is_some());
    assert!(
        parse(message, "v1", 3, Some(3)).is_none(),
        "上次播放尝试的迟到错误不得结算到新一次播放"
    );
    assert!(parse(message, "v2", 3, Some(2)).is_none(), "不得串到其它视频");
    assert!(parse(message, "v1", 4, Some(2)).is_none(), "旧页面代次必须丢弃");
    let old_message_without_attempt =
        r#"{"type":"video-error","video_id":"v1","code":4,"generation":3}"#;
    assert!(
        parse(old_message_without_attempt, "v1", 3, Some(2)).is_none(),
        "缺少尝试编号的旧页回调不得命中当前播放"
    );
}

#[::core::prelude::v1::test]
fn remote_page_and_attempt_changes_trigger_mount_reload() {
    let base = VideoPage {
        video_id: "v1".to_string(),
        file: String::new(),
        poster: None,
        title: "标题".to_string(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        remote_url: Some("https://cdn.example.com/v.mp4".to_string()),
        attempt: 1,
    };
    let mut retried = base.clone();
    retried.attempt = 2;
    let mut other_url = base.clone();
    other_url.remote_url = Some("https://cdn.example.com/other.mp4".to_string());
    let mut local = base.clone();
    local.remote_url = None;
    local.file = "videos/v1.mp4".to_string();
    let changed = crate::platform::webview::video_mount_changed;
    assert!(!changed(Some("cap"), Some(&base), None, "cap", Some(&base), None));
    assert!(changed(Some("cap"), Some(&base), None, "cap", Some(&retried), None));
    assert!(changed(Some("cap"), Some(&base), None, "cap", Some(&other_url), None));
    assert!(changed(Some("cap"), Some(&base), None, "cap", Some(&local), None));

    // 同一播放实例的暂停/恢复（autoplay 翻转）、进度与灯箱刷新（resume_ms）只是页面一次性参数，
    // 绝不能触发整页重载，否则播放位置丢失。
    let mut paused = base.clone();
    paused.autoplay = false;
    let mut resumed = base.clone();
    resumed.autoplay = false;
    resumed.resume_ms = Some(3_250);
    let mut lightbox = base.clone();
    lightbox.resume_ms = Some(4_100);
    assert!(
        !changed(Some("cap"), Some(&base), None, "cap", Some(&paused), None),
        "同一视频暂停态变化不得重载播放页"
    );
    assert!(
        !changed(Some("cap"), Some(&base), None, "cap", Some(&resumed), None),
        "同一视频续播点变化不得重载播放页"
    );
    assert!(
        !changed(Some("cap"), Some(&base), None, "cap", Some(&lightbox), None),
        "同一视频灯箱开合刷新进度不得重载播放页"
    );
}

#[::core::prelude::v1::test]
fn relay_authorization_reuses_playback_identity_for_metadata_only_mount_updates() {
    let authorized = remote_mount("https://media.example.com/v.mp4");
    let mut metadata = authorized.clone();
    metadata.video.as_mut().unwrap().autoplay = false;
    metadata.video.as_mut().unwrap().resume_ms = Some(3_250);
    metadata.video.as_mut().unwrap().poster = Some("videos/v1.jpg".to_string());
    metadata.video.as_mut().unwrap().title = "新标题".to_string();
    let mount = mount_arc(metadata);
    assert!(
        mount_is_current(&mount, &authorized),
        "同一播放实例仅进度/暂停/展示元数据刷新时，在飞中继授权必须保持有效"
    );

    // 条目、资源、尝试编号、页面代次、授权根或白名单任一变化都必须立即失效。
    let mut changed_cases = vec![authorized.clone()];
    for mutate in [
        |m: &mut MountedSnapshot| m.item_id = "item2".to_string(),
        |m: &mut MountedSnapshot| m.files_root = std::path::PathBuf::from("C:/tmp/other"),
        |m: &mut MountedSnapshot| m.source_url = Some("https://example.com/article/2".to_string()),
        |m: &mut MountedSnapshot| {
            m.allowed_file = Some(std::path::PathBuf::from("C:/tmp/files/v.mp4"))
        },
        |m: &mut MountedSnapshot| m.video_generation = 4,
        |m: &mut MountedSnapshot| m.video.as_mut().unwrap().video_id = "v2".to_string(),
        |m: &mut MountedSnapshot| m.video.as_mut().unwrap().file = "videos/v1.mp4".to_string(),
        |m: &mut MountedSnapshot| {
            m.video.as_mut().unwrap().remote_url =
                Some("https://cdn.example.com/other.mp4".to_string())
        },
        |m: &mut MountedSnapshot| m.video.as_mut().unwrap().attempt = 2,
    ] {
        let mut changed = authorized.clone();
        mutate(&mut changed);
        changed_cases.push(changed);
    }
    for changed in changed_cases.into_iter().skip(1) {
        assert!(
            !mount_is_current(&mount_arc(changed.clone()), &authorized),
            "授权身份变化必须让在飞中继失效：{changed:?}"
        );
    }
    assert!(!mount_is_current(
        &Arc::new(std::sync::RwLock::new(None)),
        &authorized
    ));
}

#[::core::prelude::v1::test]
fn in_flight_relay_reads_survive_metadata_updates_but_stop_on_authorization_change() {
    struct FlipReader {
        reads: Rc<Cell<usize>>,
        mount: Arc<std::sync::RwLock<Option<MountedSnapshot>>>,
        authorized: MountedSnapshot,
        metadata_only: bool,
    }
    impl Read for FlipReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.reads.get();
            self.reads.set(n + 1);
            if n == 0 {
                buf[..5].fill(b'a');
                let mut next = self.authorized.clone();
                if self.metadata_only {
                    next.video.as_mut().unwrap().autoplay = false;
                    next.video.as_mut().unwrap().resume_ms = Some(2_000);
                    *self.mount.write().unwrap() = Some(next);
                } else {
                    next.video_generation += 1;
                    next.video.as_mut().unwrap().attempt += 1;
                    *self.mount.write().unwrap() = Some(next);
                }
                return Ok(5);
            }
            if n == 1 {
                buf[..5].fill(b'b');
                return Ok(5);
            }
            Ok(0)
        }
    }
    let authorized = remote_mount("https://media.example.com/v.mp4");

    // 同一播放实例的进度/暂停刷新：在飞分段读取继续完成，不能被误判取消。
    let mount = mount_arc(authorized.clone());
    let mut reader = FlipReader {
        reads: Rc::new(Cell::new(0)),
        mount: mount.clone(),
        authorized: authorized.clone(),
        metadata_only: true,
    };
    let body = read_body_cancellable(&mut reader, 1024, &|| {
        !mount_is_current(&mount, &authorized)
    })
    .unwrap_or_else(|_| panic!("仅元数据刷新不得取消合法分段"));
    assert_eq!(body.len(), 10);
    assert_eq!(reader.reads.get(), 3);

    // 真正更换播放/代次：下一次分块检查立即中止。
    let mount = mount_arc(authorized.clone());
    let mut reader = FlipReader {
        reads: Rc::new(Cell::new(0)),
        mount: mount.clone(),
        authorized: authorized.clone(),
        metadata_only: false,
    };
    let result = read_body_cancellable(&mut reader, 1024, &|| {
        !mount_is_current(&mount, &authorized)
    });
    assert!(result.is_err(), "授权身份变化必须中止在飞读取");
    assert_eq!(reader.reads.get(), 1, "失效后不得再读下一块");
}

// -------- 本机 mock 中继服务与模拟解析器（仅单测；不触发真实 DNS/外网） --------

/// 模拟“域名已解析为公网可用目标”的测试出口：把 `media.example.com` 固定映射到本机 mock 端口。
/// 生产路径由 `fullfold_core::net::resolve_public_url` + 公网解析器负责；这里只验证
/// 中继路由、请求头、Range 语义、取消与连接固定（Host 保留、实际连到解析地址）。
fn mock_loopback_net(port: u16, allowed_host: &'static str) -> RelayNet {
    let resolver = move |netloc: &str| -> std::io::Result<Vec<SocketAddr>> {
        let expected = format!("{allowed_host}:80");
        if netloc == expected {
            Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "unexpected netloc",
            ))
        }
    };
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(5))
        .resolver(resolver)
        .build();
    RelayNet {
        hop: Box::new(move |_url| Ok(agent.clone())),
        check_target: Box::new(move |url| {
            if url.starts_with(&format!("http://{allowed_host}/")) {
                Ok(())
            } else {
                Err(())
            }
        }),
    }
}

type MockHandler = dyn Fn(&str) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync;

struct MockServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(
        expected: usize,
        handler: impl Fn(&str) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地 mock 端口");
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let handler: Arc<MockHandler> = Arc::new(handler);
        let handle = std::thread::spawn(move || {
            for _ in 0..expected {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                let mut raw = Vec::new();
                let mut buf = [0u8; 1024];
                loop {
                    let Ok(n) = stream.read(&mut buf) else { break };
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&raw).to_string();
                captured.lock().unwrap().push(text.clone());
                let (status, headers, body) = handler(&text);
                let reason = match status {
                    200 => "OK",
                    206 => "Partial Content",
                    302 => "Found",
                    403 => "Forbidden",
                    404 => "Not Found",
                    416 => "Range Not Satisfiable",
                    _ => "Status",
                };
                let mut head = format!("HTTP/1.1 {status} {reason}\r\n");
                for (name, value) in headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                head.push_str(&format!(
                    "Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                ));
                if stream.write_all(head.as_bytes()).is_err() {
                    continue;
                }
                for chunk in body.chunks(64 * 1024) {
                    if stream.write_all(chunk).is_err() {
                        break;
                    }
                }
                let _ = stream.flush();
            }
        });
        Self {
            port,
            requests,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://media.example.com{path}")
    }

    fn finish(mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn range_header(request: &str) -> Option<String> {
    request.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("range")
            .then(|| value.trim().to_string())
    })
}

fn remote_mount(url: &str) -> MountedSnapshot {
    MountedSnapshot {
        item_id: "item1".to_string(),
        files_root: std::path::PathBuf::from("C:/tmp/files"),
        source_url: Some("https://example.com/article/1".to_string()),
        video: Some(VideoPage {
            video_id: "v1".to_string(),
            file: String::new(),
            poster: None,
            title: "在线视频".to_string(),
            autoplay: true,
            resume_ms: None,
            is_gif: false,
            remote_url: Some(url.to_string()),
            attempt: 1,
        }),
        video_generation: 3,
        allowed_file: None,
    }
}

fn media_request(uri: &str, range: Option<&str>) -> wry::http::Request<Vec<u8>> {
    let mut builder = wry::http::Request::builder().uri(uri).method("GET");
    if let Some(range) = range {
        builder = builder.header("range", range);
    }
    builder.body(Vec::new()).unwrap()
}

fn mount_arc(mount: MountedSnapshot) -> Arc<std::sync::RwLock<Option<MountedSnapshot>>> {
    Arc::new(std::sync::RwLock::new(Some(mount)))
}

/// 中继并发槽位是进程级上限（4）；并行单测共享同一进程，需串行化中继调用避免
/// 多个测试同时计入并发导致偶发 503（生产并发上限不受影响）。
static RELAY_TEST_LOCK: Mutex<()> = Mutex::new(());

fn call_relay(
    mount: &Arc<std::sync::RwLock<Option<MountedSnapshot>>>,
    authorized: &MountedSnapshot,
    url: &str,
    request: &wry::http::Request<Vec<u8>>,
    net: &RelayNet,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    let _serial = RELAY_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    relay_with_net(url, request, mount, authorized, net)
}

fn opts() -> Arc<std::sync::RwLock<crate::platform::webview::VideoPlayerOptions>> {
    Arc::new(std::sync::RwLock::new(
        crate::platform::webview::VideoPlayerOptions::default(),
    ))
}

#[::core::prelude::v1::test]
fn relay_is_anonymous_range_bounded_and_silent_before_click() {
    let total: usize = 5000;
    let server = MockServer::start(1, move |request| {
        let start = range_header(request)
            .and_then(|spec| spec.strip_prefix("bytes=").map(str::to_string))
            .and_then(|spec| spec.split('-').next().and_then(|s| s.parse::<usize>().ok()))
            .unwrap_or(0);
        let body = vec![b'x'; total.saturating_sub(start)];
        (
            206,
            vec![
                ("Content-Type".to_string(), "video/mp4".to_string()),
                (
                    "Content-Range".to_string(),
                    format!("bytes {start}-{}/{total}", total - 1),
                ),
            ],
            body,
        )
    });
    let url = server.url("/media/v1.mp4");
    let video = video_with_media(Some(&url));
    // 点击前：纯决策/构造/播放页渲染都不得发起任何网络请求。
    assert!(online_media_url(&video).is_some());
    let mut page = video_page_for_remote(
        "v1",
        "在线视频",
        None,
        &url,
        std::path::Path::new("C:/tmp/files"),
        true,
        None,
        false,
    )
    .expect("公网测试直链可构造远程页");
    page.attempt = 1;
    let html = player_html(&page);
    assert!(html.contains("__media__"), "播放页只请求本地中继路径");
    std::thread::sleep(Duration::from_millis(80));
    assert!(server.requests().is_empty(), "未点播前不得发出任何远程媒体请求");

    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 206);
    assert_eq!(response.headers().get("content-type").unwrap(), "video/mp4");
    assert_eq!(
        response.headers().get("content-range").unwrap(),
        "bytes 0-4999/5000"
    );
    assert_eq!(response.body().len(), total);
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = requests[0].to_ascii_lowercase();
    assert!(
        request.contains("host: media.example.com\r\n"),
        "连接固定到已验证解析地址时必须保留原域名 Host：{request}"
    );
    assert!(
        request.contains("range: bytes=0-1048575"),
        "上游 Range 必须收敛为有界单段：{request}"
    );
    assert!(!request.contains("cookie:"), "中继绝不得携带 Cookie");
    assert!(!request.contains("authorization:"), "中继绝不得携带授权头");
    assert!(!request.contains("referer:"), "中继绝不得携带来源页 Referer");
    server.finish();
}

#[::core::prelude::v1::test]
fn relay_forwards_suffix_and_bounded_ranges_and_rejects_restricted_requests() {
    let server = MockServer::start(2, |request| {
        let range = range_header(request).unwrap_or_default();
        if range == "bytes=-500" {
            (
                206,
                vec![
                    ("Content-Type".to_string(), "video/mp4".to_string()),
                    ("Content-Range".to_string(), "bytes 3500-3999/4000".to_string()),
                ],
                vec![b's'; 500],
            )
        } else {
            (
                206,
                vec![
                    ("Content-Type".to_string(), "video/mp4".to_string()),
                    ("Content-Range".to_string(), "bytes 10-19/4000".to_string()),
                ],
                vec![b'b'; 10],
            )
        }
    });
    let url = server.url("/v.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let net = mock_loopback_net(server.port, "media.example.com");
    let suffix = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=-500"),
        ),
        &net,
    );
    assert_eq!(suffix.status().as_u16(), 206);
    assert_eq!(
        suffix.headers().get("content-range").unwrap(),
        "bytes 3500-3999/4000"
    );
    assert_eq!(suffix.body().len(), 500);

    let bounded = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=10-19"),
        ),
        &net,
    );
    assert_eq!(bounded.status().as_u16(), 206);
    assert_eq!(
        bounded.headers().get("content-range").unwrap(),
        "bytes 10-19/4000"
    );
    assert_eq!(bounded.body().len(), 10);

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(range_header(&requests[0]).as_deref(), Some("bytes=-500"));
    assert_eq!(range_header(&requests[1]).as_deref(), Some("bytes=10-19"));
    server.finish();

    // 错误条目 / 错误代次 / 错误视频查询串 / 私网与带凭据挂载均拒绝且不发请求。
    let bad_mount = mount_arc(remote_mount(&url));
    for uri in [
        "fullfold://localhost/other/__media__?v=v1&g=3",
        "fullfold://localhost/item1/__media__?v=v1&g=2",
        "fullfold://localhost/item1/__media__?v=v2&g=3",
        "fullfold://localhost/item1/__media__?v=v1&g=3&extra=1",
    ] {
        let response = respond(&bad_mount, &opts(), media_request(uri, Some("bytes=0-")));
        assert!(
            matches!(response.status().as_u16(), 403 | 404),
            "不受控的媒体请求必须被拒绝：{uri} -> {}",
            response.status()
        );
    }
    for bad in [
        "http://10.0.0.8/v.mp4",
        "http://localhost./v.mp4",
        "https://alice:secret@cdn.example.com/v.mp4",
        "file:///tmp/v.mp4",
        "blob:https://example.com/abc",
        "https://cdn.example.com/a.m3u8",
    ] {
        let response = respond(
            &mount_arc(remote_mount(bad)),
            &opts(),
            media_request(
                "fullfold://localhost/item1/__media__?v=v1&g=3",
                Some("bytes=0-"),
            ),
        );
        assert_eq!(response.status().as_u16(), 403, "非法远程直链必须拒绝：{bad}");
    }
    let mut local = remote_mount("https://cdn.example.com/v.mp4");
    local.video.as_mut().unwrap().remote_url = None;
    local.video.as_mut().unwrap().file = "videos/v1.mp4".to_string();
    let response = respond(
        &mount_arc(local),
        &opts(),
        media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
    );
    assert_eq!(response.status().as_u16(), 403);
}

#[::core::prelude::v1::test]
fn relay_never_fabricates_partial_content_when_upstream_ignores_range_or_mismatches() {
    // 1) 上游忽略 Range 且内容 > 1MiB：必须 502，绝不合成 206 或截断冒充完整文件。
    let large = vec![b'L'; (MAX_RELAY_CHUNK + 256 * 1024) as usize];
    let server = MockServer::start(1, move |_| {
        (
            200,
            vec![("Content-Type".to_string(), "video/mp4".to_string())],
            large.clone(),
        )
    });
    let url = server.url("/large.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 502);
    assert!(
        response.headers().get("content-range").is_none(),
        "不得伪造 Content-Range"
    );
    server.finish();

    // 2) 上游忽略 Range 但完整小文件 <= 1MiB：按完整 200 返回。
    let small = vec![b'S'; 100];
    let server = MockServer::start(1, move |_| {
        (
            200,
            vec![("Content-Type".to_string(), "video/mp4".to_string())],
            small.clone(),
        )
    });
    let url = server.url("/small.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.body().len(), 100);
    server.finish();

    // 3) 上游 206 的 Content-Range 与请求不符 / 长度不符：502。
    for (label, content_range, body_len, range) in [
        ("mismatched-start", "bytes 100-199/5000", 100usize, "bytes=0-"),
        ("suffix-mismatch", "bytes 3400-3999/4000", 600usize, "bytes=-500"),
        ("short-body", "bytes 0-99/4000", 50usize, "bytes=0-"),
    ] {
        let body = vec![b'm'; body_len];
        let cr = content_range.to_string();
        let server = MockServer::start(1, move |_| {
            (
                206,
                vec![
                    ("Content-Type".to_string(), "video/mp4".to_string()),
                    ("Content-Range".to_string(), cr.clone()),
                ],
                body.clone(),
            )
        });
        let url = server.url("/mismatch.mp4");
        let authorized = remote_mount(&url);
        let mount = mount_arc(authorized.clone());
        let net = mock_loopback_net(server.port, "media.example.com");
        let response = call_relay(
            &mount,
            &authorized,
            &url,
            &media_request(
                "fullfold://localhost/item1/__media__?v=v1&g=3",
                Some(range),
            ),
            &net,
        );
        assert_eq!(response.status().as_u16(), 502, "{label} 必须拒绝");
        server.finish();
    }

    // 4) 上游 200 声明长度与实际正文不一致（截断）：502。
    let server = MockServer::start(1, |_| {
        (
            200,
            vec![
                ("Content-Type".to_string(), "video/mp4".to_string()),
                ("Content-Length".to_string(), "100".to_string()),
            ],
            vec![b't'; 50],
        )
    });
    let url = server.url("/truncated.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 502);
    server.finish();

    // 5) 非法 Range 直接 416，不触网。
    assert_eq!(parse_client_range(Some("bytes=5-2")), Err(()));
    assert_eq!(parse_client_range(Some("bytes=-0")), Err(()));
    assert_eq!(
        parse_client_range(Some("bytes=-5000000")),
        Ok(ClientRange::Suffix(MAX_RELAY_CHUNK))
    );
}

#[::core::prelude::v1::test]
fn relay_rejects_private_resolution_and_redirect_into_private_host_without_second_hop() {
    // 模拟解析器：`private.example.com` 解析到私网，必须被公网过滤拒绝。
    let private_resolver = |netloc: &str| -> std::io::Result<Vec<SocketAddr>> {
        if netloc.starts_with("private.example.com:") {
            Ok(vec![SocketAddr::from(([10, 0, 0, 8], 443))])
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "unexpected",
            ))
        }
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = "http://private.example.com/v.mp4".to_owned();
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let net = RelayNet {
        hop: Box::new(|_url| {
            Ok(ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(Duration::from_secs(2))
                .timeout_read(Duration::from_secs(2))
                .build())
        }),
        check_target: Box::new(move |target| {
            fullfold_core::net::resolve_public_url_with(target, &private_resolver)
                .map(|_| ())
                .map_err(|_| ())
        }),
    };
    let response = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 403, "解析到私网的目标必须拒绝");
    drop(listener);

    // 重定向到解析为私网的域名：第一跳后拒绝，不发起第二跳请求。
    let server = MockServer::start(1, |_| {
        (
            302,
            vec![(
                "Location".to_string(),
                "http://private.example.com/secret.mp4".to_string(),
            )],
            Vec::new(),
        )
    });
    let redirect_url = server.url("/redirect.mp4");
    let authorized = remote_mount(&redirect_url);
    let mount = mount_arc(authorized.clone());
    let port = server.port;
    let base_net = mock_loopback_net(port, "media.example.com");
    let net = RelayNet {
        hop: base_net.hop,
        check_target: Box::new(move |target| {
            if target.starts_with("http://media.example.com/") {
                Ok(())
            } else {
                fullfold_core::net::resolve_public_url_with(target, &private_resolver)
                    .map(|_| ())
                    .map_err(|_| ())
            }
        }),
    };
    let response = call_relay(
        &mount,
        &authorized,
        &redirect_url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 403, "私网重定向必须拒绝");
    assert_eq!(server.requests().len(), 1, "私网重定向不得继续第二跳");
    server.finish();
}

#[::core::prelude::v1::test]
fn relay_cancels_on_mount_invalidation_and_bounds_streaming_reads() {
    // 挂载已失效：不占用连接/不请求上游，直接 503。
    let server = MockServer::start(0, |_| (500, Vec::new(), Vec::new()));
    let url = server.url("/v.mp4");
    let authorized = remote_mount(&url);
    let stale_mount: Arc<std::sync::RwLock<Option<MountedSnapshot>>> =
        Arc::new(std::sync::RwLock::new(None));
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = call_relay(
        &stale_mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 503);
    assert!(server.requests().is_empty());
    server.finish();

    // 挂载被新一次播放替换后，旧请求的授权快照不再匹配。
    let server = MockServer::start(0, |_| (500, Vec::new(), Vec::new()));
    let url = server.url("/v.mp4");
    let authorized = remote_mount(&url);
    let mut replaced = authorized.clone();
    replaced.video_generation = 4;
    replaced.video.as_mut().unwrap().attempt = 2;
    let mount = mount_arc(replaced);
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = call_relay(
        &mount,
        &authorized,
        &url,
        &media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        ),
        &net,
    );
    assert_eq!(response.status().as_u16(), 503);
    assert!(server.requests().is_empty());
    server.finish();

    // 分块读取：取消后不再继续读取后续块，且超限读取有界。
    struct ChunkedReader {
        chunks: VecDeque<Vec<u8>>,
        reads: Rc<Cell<usize>>,
    }
    impl Read for ChunkedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.reads.set(self.reads.get() + 1);
            let Some(chunk) = self.chunks.pop_front() else {
                return Ok(0);
            };
            let n = chunk.len().min(buf.len());
            buf[..n].copy_from_slice(&chunk[..n]);
            Ok(n)
        }
    }
    let reads = Rc::new(Cell::new(0usize));
    let mut reader = ChunkedReader {
        chunks: VecDeque::from(vec![vec![b'a'; 64], vec![b'b'; 64], vec![b'c'; 64]]),
        reads: reads.clone(),
    };
    let cancel_reads = reads.clone();
    let result = read_body_cancellable(&mut reader, 1024, &move || cancel_reads.get() >= 1);
    assert!(result.is_err(), "取消后必须中止");
    assert_eq!(reads.get(), 1, "取消后不得继续读取剩余分块");

    let reads = Rc::new(Cell::new(0usize));
    let mut reader = ChunkedReader {
        chunks: VecDeque::from(vec![vec![b'x'; 64]; 64]),
        reads: reads.clone(),
    };
    let result = read_body_cancellable(&mut reader, 1000, &|| false);
    assert!(result.is_err(), "超出上限必须报错而不是无界读入");
    assert!(reads.get() <= 17, "读取块数必须有界：{}", reads.get());
}

#[::core::prelude::v1::test]
fn relay_blocks_before_any_request_when_route_is_unsupported_or_unknown_and_records_failure() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let server = MockServer::start(0, |_| (500, Vec::new(), Vec::new()));
    let url = server.url("/blocked.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let failure = super::new_remote_media_failure_slot();
    let check_calls = Arc::new(AtomicUsize::new(0));
    let check_calls_net = check_calls.clone();
    // 模拟实际路由不受支持或无法判定：hop 返回 Err；必须在该跳解析目标/发请求前停止。
    let net = RelayNet {
        hop: Box::new(|_url| Err(fullfold_core::net::RemoteMediaHopError::NetworkRoute)),
        check_target: Box::new(move |_url| {
            check_calls_net.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }),
    };
    for method in ["GET", "HEAD"] {
        let request = wry::http::Request::builder()
            .uri("fullfold://localhost/item1/__media__?v=v1&g=3")
            .method(method)
            .header("range", "bytes=0-")
            .body(Vec::new())
            .unwrap();
        let response = {
            let _serial = RELAY_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            relay_with_net_failure(&url, &request, &mount, &authorized, &net, &failure)
        };
        assert_eq!(response.status().as_u16(), 403, "{method} 阻断必须返回错误");
        assert_eq!(response.body().as_ref(), b"network route blocked");
    }
    assert!(
        server.requests().is_empty(),
        "路由被阻断时绝不得向目标发出任何请求"
    );
    assert_eq!(
        check_calls.load(Ordering::SeqCst),
        0,
        "路由阻断应早于目标解析/连接"
    );
    let recorded = failure.lock().unwrap().clone().expect("必须记录阻断归属");
    assert_eq!(recorded.item_id, "item1");
    assert_eq!(recorded.video_id, "v1");
    assert_eq!(recorded.video_generation, 3);
    assert_eq!(recorded.attempt, 1);
    server.finish();
}

#[::core::prelude::v1::test]
fn relay_rechecks_route_each_hop_and_blocks_after_redirect_route_change() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let server = MockServer::start(1, |_| {
        (
            302,
            vec![(
                "Location".to_string(),
                "/next-hop.mp4".to_string(),
            )],
            Vec::new(),
        )
    });
    let url = server.url("/redirect.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let failure = super::new_remote_media_failure_slot();
    let port = server.port;
    let agent_resolver = move |netloc: &str| -> std::io::Result<Vec<SocketAddr>> {
        if netloc == "media.example.com:80" {
            Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "unexpected netloc",
            ))
        }
    };
    let direct_agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(5))
        .resolver(agent_resolver)
        .build();
    let route_calls = Arc::new(AtomicUsize::new(0));
    let route_calls_net = route_calls.clone();
    // 第一跳明确直连；跳转后实际路由变为不受支持/不明（Err），第二跳必须在发请求前停止。
    let net = RelayNet {
        hop: Box::new(move |_url| {
            let call = route_calls_net.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                Ok(direct_agent.clone())
            } else {
                Err(fullfold_core::net::RemoteMediaHopError::NetworkRoute)
            }
        }),
        check_target: Box::new(move |target| {
            if target.starts_with("http://media.example.com/") {
                Ok(())
            } else {
                Err(())
            }
        }),
    };
    let response = {
        let _serial = RELAY_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        relay_with_net_failure(
            &url,
            &media_request(
                "fullfold://localhost/item1/__media__?v=v1&g=3",
                Some("bytes=0-"),
            ),
            &mount,
            &authorized,
            &net,
            &failure,
        )
    };
    assert_eq!(response.status().as_u16(), 403);
    assert_eq!(route_calls.load(Ordering::SeqCst), 2, "每一跳都必须重新判定实际路由");
    assert_eq!(
        server.requests().len(),
        1,
        "跳转后的阻断跳不得发出第二次请求"
    );
    assert!(failure.lock().unwrap().is_some(), "阻断必须记录失败归属");
    server.finish();
}

#[::core::prelude::v1::test]
fn relay_direct_route_sends_request_and_leaves_failure_slot_clear() {
    let server = MockServer::start(1, |_| {
        (
            206,
            vec![
                ("Content-Type".to_string(), "video/mp4".to_string()),
                ("Content-Range".to_string(), "bytes 0-9/10".to_string()),
            ],
            vec![b'd'; 10],
        )
    });
    let url = server.url("/direct.mp4");
    let authorized = remote_mount(&url);
    let mount = mount_arc(authorized.clone());
    let failure = super::new_remote_media_failure_slot();
    let net = mock_loopback_net(server.port, "media.example.com");
    let response = {
        let _serial = RELAY_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        relay_with_net_failure(
            &url,
            &media_request(
                "fullfold://localhost/item1/__media__?v=v1&g=3",
                Some("bytes=0-9"),
            ),
            &mount,
            &authorized,
            &net,
            &failure,
        )
    };
    assert_eq!(response.status().as_u16(), 206);
    assert_eq!(server.requests().len(), 1, "明确直连路由应正常发出请求");
    assert!(failure.lock().unwrap().is_none(), "正常直连不得写入网络阻断");
    server.finish();
}

#[::core::prelude::v1::test]
fn host_binds_network_block_failure_only_to_current_video_and_clears_on_reload() {
    use crate::platform::webview::{SnapshotFrame, SnapshotHost};
    let frame = |video_id: &str, attempt: u64| SnapshotFrame {
        mode_snapshot: false,
        video: Some(VideoPage {
            video_id: video_id.to_string(),
            file: String::new(),
            poster: None,
            title: "在线视频".to_string(),
            autoplay: true,
            resume_ms: None,
            is_gif: false,
            remote_url: Some("https://cdn.example.com/v1.mp4".to_string()),
            attempt,
        }),
        occluded: false,
        destroy: false,
        item_id: "cap_online".to_string(),
        files_root: std::path::PathBuf::from("C:/tmp/files"),
        source_url: Some("https://example.com/article/1".to_string()),
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 360.0),
        scale: 1.0,
        release_focus: false,
    };
    let mut host = SnapshotHost::new();
    let job = host.sync(&frame("v1", 1)).create.expect("首次挂载应创建");
    let generation: u64 = job
        .url
        .rsplit_once("&g=")
        .and_then(|(_, g)| g.parse().ok())
        .expect("播放页 URL 携带代次");
    let slot = host.remote_failure.clone();
    let failure = |video_id: &str, generation: u64, attempt: u64| {
        super::RemoteMediaFailure {
            item_id: "cap_online".to_string(),
            video_id: video_id.to_string(),
            video_generation: generation,
            attempt,
        }
    };

    // 不匹配的旧代次/尝试/视频不得被当作当前阻断归因。
    *slot.lock().unwrap() = Some(failure("v1", generation + 1, 1));
    assert!(host.take_remote_media_failure().is_none());
    *slot.lock().unwrap() = Some(failure("v1", generation, 2));
    assert!(host.take_remote_media_failure().is_none());
    *slot.lock().unwrap() = Some(failure("v2", generation, 1));
    assert!(host.take_remote_media_failure().is_none());

    // 匹配当前挂载时可取出；重复 sync 同一挂载帧不得提前清掉阻断记录。
    *slot.lock().unwrap() = Some(failure("v1", generation, 1));
    let _ = host.sync(&frame("v1", 1));
    assert!(
        slot.lock().unwrap().is_some(),
        "同挂载重复渲染帧不得丢失待归因的阻断记录"
    );
    let taken = host.take_remote_media_failure().expect("匹配当前视频应取出阻断");
    assert_eq!(taken.video_id, "v1");
    assert!(slot.lock().unwrap().is_none(), "取出后应清空，避免重复归因");

    // 重试/换视频/挂起会换挂载或推进代次并清理旧阻断记录。
    *slot.lock().unwrap() = Some(failure("v1", generation, 1));
    let _ = host.sync(&frame("v1", 2));
    assert!(slot.lock().unwrap().is_none(), "新尝试必须清除旧阻断记录");
    let mut suspended = SnapshotFrame::default();
    suspended.destroy = false;
    suspended.item_id = "cap_online".to_string();
    let _ = host.sync(&suspended);
    assert!(slot.lock().unwrap().is_none());
}

#[::core::prelude::v1::test]
fn network_block_message_keeps_source_page_entry_and_local_priority() {
    use crate::ui::reader_video_online::{InlineBlockAction, inline_block_action, open_page_url, online_error_message};
    assert_eq!(
        online_error_message(true),
        "当前网络下无法在这里播放，请打开原网页观看"
    );
    assert!(online_error_message(false).contains("在线视频加载失败"));
    let public = video_with_media(Some("https://cdn.example.com/a.mp4"));
    assert_eq!(
        inline_block_action(true, &public),
        InlineBlockAction::LocalPlay,
        "已有本地文件时仍必须本地优先，不因在线路由阻断受影响"
    );
    assert_eq!(
        open_page_url("https://example.com/post/1", Some("https://example.com/fallback")).as_deref(),
        Some("https://example.com/post/1"),
        "阻断提示必须保留可点击的原网页入口"
    );
}

#[::core::prelude::v1::test]
fn host_rejects_stale_attempt_and_other_video_callbacks_after_retry_switch() {
    use crate::platform::webview::{SnapshotFrame, SnapshotHost};

    let frame = |video_id: &str, attempt: u64| SnapshotFrame {
        mode_snapshot: false,
        video: Some(VideoPage {
            video_id: video_id.to_string(),
            file: String::new(),
            poster: None,
            title: "在线视频".to_string(),
            autoplay: true,
            resume_ms: None,
            is_gif: false,
            remote_url: Some("https://cdn.example.com/v1.mp4".to_string()),
            attempt,
        }),
        occluded: false,
        destroy: false,
        item_id: "cap_online".to_string(),
        files_root: std::path::PathBuf::from("C:/tmp/files"),
        source_url: Some("https://example.com/article/1".to_string()),
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 360.0),
        scale: 1.0,
        release_focus: false,
    };
    let error_for = |generation: &str, attempt: u64| {
        format!(
            r#"{{"type":"video-error","video_id":"v1","code":4,"generation":{generation},"attempt":{attempt}}}"#
        )
    };

    let mut host = SnapshotHost::new();
    let first_job = host
        .sync(&frame("v1", 1))
        .create
        .expect("首次在线播放应创建播放页");
    assert!(host.mounted_snapshot().is_some());
    let gen1 = first_job.url.rsplit_once("&g=").unwrap().1.to_string();
    let first_error = error_for(&gen1, 1);
    assert!(matches!(
        host.current_video_event(&first_error, "cap_online", "v1", Some(1)),
        Some(VideoIpcEvent::Error { .. })
    ));
    assert!(
        host.current_video_event(&first_error, "cap_online", "v1", Some(2))
            .is_none(),
        "重试后的新尝试编号必须拒绝旧页迟到错误"
    );

    let retry_job = host
        .sync(&frame("v1", 2))
        .create
        .expect("尝试编号变化必须重建播放页");
    let gen2 = retry_job.url.rsplit_once("&g=").unwrap().1.to_string();
    assert_ne!(gen1, gen2, "重载必须推进页面代次");
    assert!(
        host.current_video_event(&first_error, "cap_online", "v1", Some(2))
            .is_none(),
        "旧页面代次的错误不得串到新播放"
    );
    assert!(matches!(
        host.current_video_event(&error_for(&gen2, 2), "cap_online", "v1", Some(2)),
        Some(VideoIpcEvent::Error { .. })
    ));

    // 切到同条目另一条视频后，旧视频的迟到错误不得命中新播放。
    let switched_job = host
        .sync(&frame("v2", 3))
        .create
        .expect("切换视频必须重建播放页");
    let gen3 = switched_job.url.rsplit_once("&g=").unwrap().1.to_string();
    let v2_error = error_for(&gen3, 3).replace("\"v1\"", "\"v2\"");
    assert!(
        host.current_video_event(&error_for(&gen2, 2), "cap_online", "v2", Some(3))
            .is_none()
    );
    assert!(matches!(
        host.current_video_event(&v2_error, "cap_online", "v2", Some(3)),
        Some(VideoIpcEvent::Error { .. })
    ));

    // 挂起（滚出视口/切纯净阅读等）必须清空旧挂载，令旧中继授权快照立即失效。
    let mut suspended = SnapshotFrame::default();
    suspended.mode_snapshot = false;
    suspended.video = None;
    suspended.destroy = false;
    suspended.item_id = "cap_online".to_string();
    suspended.files_root = std::path::PathBuf::from("C:/tmp/files");
    host.sync(&suspended);
    assert!(
        host.mounted_snapshot().is_none(),
        "suspend 必须清空旧 MountedSnapshot"
    );
}

/// 用隔离测试代理和一次性 CA 复核加密隧道里的真实字节，无系统信任库修改。
#[::core::prelude::v1::test]
#[ignore = "requires isolated FF96_TLS_FIXTURE and FF96_TLS_PORT"]
fn isolated_proxy_tls_range_redirect_and_cancel() {
    use ureq::rustls::{ClientConfig, RootCertStore, pki_types::CertificateDer};

    let fixture = std::path::PathBuf::from(std::env::var_os("FF96_TLS_FIXTURE").unwrap());
    let port: u16 = std::env::var("FF96_TLS_PORT").unwrap().parse().unwrap();
    let root = CertificateDer::from(std::fs::read(fixture.join("ca.der")).unwrap());
    let mut roots = RootCertStore::empty();
    roots.add(root).unwrap();
    let tls = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let proxy = ureq::Proxy::new(format!("http://127.0.0.1:{port}")).unwrap();
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .proxy(proxy)
        .tls_config(Arc::new(tls))
        .redirects(0)
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(Duration::from_secs(3))
        .build();
    let net = RelayNet {
        hop: Box::new(move |_url| Ok(agent.clone())),
        check_target: Box::new(|target| {
            fullfold_core::net::is_public_media_url(target).then_some(()).ok_or(())
        }),
    };
    let request = media_request(
        "fullfold://localhost/item1/__media__?v=v1&g=3",
        Some("bytes=1048576-1048703"),
    );
    let response = |url: &str| {
        let authorized = remote_mount(url);
        let mount = mount_arc(authorized.clone());
        call_relay(&mount, &authorized, url, &request, &net)
    };
    let partial = response("https://video.example.com/range.mp4");
    assert_eq!(partial.status().as_u16(), 206);
    assert!(partial.headers().get("content-range").unwrap().to_str().unwrap().starts_with("bytes 1048576-1048703/"));
    let fixture_bytes = std::fs::read(fixture.join("synthetic.mp4")).unwrap();
    assert_eq!(partial.body().as_ref(), &fixture_bytes[1048576..=1048703]);
    assert_eq!(response("https://video.example.com/redirect-private").status().as_u16(), 403);
    assert_eq!(response("https://video.example.com/redirect-http").status().as_u16(), 403);
    assert_eq!(response("https://wrong.example.com/range.mp4").status().as_u16(), 502);

    let url = "https://video.example.com/slow.mp4";
    let authorized = remote_mount(url);
    let mount = mount_arc(authorized.clone());
    std::thread::scope(|scope| {
        let request = media_request(
            "fullfold://localhost/item1/__media__?v=v1&g=3",
            Some("bytes=0-"),
        );
        let request_mount = mount.clone();
        let response = scope.spawn(move || {
            call_relay(&request_mount, &authorized, url, &request, &net)
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !fixture.join("slow-started").is_file() {
            assert!(Instant::now() < deadline, "mock proxy did not start the slow response");
            std::thread::sleep(Duration::from_millis(10));
        }
        *mount.write().unwrap() = None;
        assert_eq!(response.join().unwrap().status().as_u16(), 503);
    });
}
