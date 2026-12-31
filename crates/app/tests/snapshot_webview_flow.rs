//! `snapshot_webview` 状态机与自定义协议集成测试：路径穿越防护、MIME、灯箱归属、
//! native surface 分层几何、overlay 常驻与代际管理。

#![cfg(not(target_family = "wasm"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fullfold_app::snapshot_webview::*;

/// 1×1 静态 PNG：灯箱入口会嗅探文件头，夹具必须是可判定的真实 PNG。
const STATIC_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1,
    0, 0, 0, 1, 8, 4, 0, 0, 0, 0xb5, 0x1c, 0x0c, 0x02, 0, 0, 0, 11, b'I', b'D', b'A', b'T', 0x78,
    0xda, 0x63, 0x64, 0xf8, 0x0f, 0x00, 0x01, 0x05, 0x01, 0x01, 0x27, 0x18, 0xe3, 0x66, 0, 0, 0,
    0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

fn mount() -> (tempfile::TempDir, MountedSnapshot) {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("files");
    std::fs::create_dir_all(files.join("inline")).unwrap();
    std::fs::write(files.join("snapshot.html"), b"<html></html>").unwrap();
    std::fs::write(files.join("inline").join("a 图.png"), STATIC_PNG).unwrap();
    let mount = MountedSnapshot {
        item_id: "cap_123".to_string(),
        files_root: files,
        source_url: Some("https://example.com/post".to_string()),
        video: None,
        video_generation: 0,
        allowed_file: None,
    };
    (dir, mount)
}

#[test]
fn builds_snapshot_url_inside_custom_protocol() {
    assert_eq!(
        snapshot_url("cap_123"),
        "fullfold://localhost/cap_123/snapshot.html"
    );
}

#[test]
fn splits_requests_from_both_platform_schemes() {
    assert_eq!(
        split_request("fullfold://localhost/cap_123/snapshot.html"),
        Some(("cap_123".to_string(), "snapshot.html".to_string()))
    );
    assert_eq!(
        split_request("http://fullfold.localhost/cap_123/inline/a.png?x=1#y"),
        Some(("cap_123".to_string(), "inline/a.png".to_string()))
    );
    assert_eq!(split_request("https://evil.example/cap_123/x"), None);
    assert_eq!(split_request("fullfold://localhost/"), None);
}

#[test]
fn resolves_files_inside_the_mount_only() {
    let (_dir, mount) = mount();
    let ok = resolve_request(&mount, "fullfold://localhost/cap_123/snapshot.html")
        .expect("合法文件应放行");
    assert!(ok.ends_with("snapshot.html"));
    let spaced = resolve_request(&mount, "fullfold://localhost/cap_123/inline/a%20%E5%9B%BE.png")
        .expect("percent-encoded 相对路径应放行");
    assert!(spaced.is_file());

    // 路径穿越的各种写法
    for uri in [
        "fullfold://localhost/cap_123/../secret.txt",
        "fullfold://localhost/cap_123/%2e%2e/secret.txt",
        "fullfold://localhost/cap_123/inline/../../secret.txt",
        "fullfold://localhost/cap_123/%2E%2E%2Fsecret.txt",
    ] {
        assert!(resolve_request(&mount, uri).is_none(), "应拒绝穿越：{uri}");
    }
    // 绝对路径 / 盘符 / 其他条目
    assert!(resolve_request(&mount, "fullfold://localhost/cap_123//etc/passwd").is_none());
    assert!(resolve_request(&mount, "fullfold://localhost/cap_123/C%3A%5CWindows").is_none());
    assert!(resolve_request(&mount, "fullfold://localhost/other/snapshot.html").is_none());
    // 不存在的文件
    assert!(resolve_request(&mount, "fullfold://localhost/cap_123/nope.png").is_none());
}

#[test]
fn serves_libraries_whose_path_has_spaces() {
    // 真实场景：库目录含空格（甚至中文），WebView2 仍必须按 UTF-8 路径读盘。
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Snapshot 验证库").join("2026-12");
    let files = lib.join("cap space 9").join("files");
    std::fs::create_dir_all(files.join("inline 图")).unwrap();
    std::fs::write(files.join("snapshot.html"), b"<html></html>").unwrap();
    std::fs::write(files.join("inline 图").join("a b.png"), b"png").unwrap();
    let mount = MountedSnapshot {
        item_id: "cap_space_9".to_string(),
        files_root: files.clone(),
        source_url: None,
        video: None,
        video_generation: 0,
        allowed_file: None,
    };
    let html = resolve_request(&mount, "fullfold://localhost/cap_space_9/snapshot.html")
        .expect("含空格的库路径应解析成功");
    assert_eq!(html.canonicalize().unwrap(), files.join("snapshot.html").canonicalize().unwrap());
    let img = resolve_request(
        &mount,
        "fullfold://localhost/cap_space_9/inline%20%E5%9B%BE/a%20b.png",
    )
        .expect("含空格与中文的相对路径应解析成功");
    assert!(img.is_file());
    // 含空格也不能让 `..` 逃逸
    assert!(resolve_request(&mount, "fullfold://localhost/cap_space_9/../secret.txt").is_none());
}

#[test]
fn maps_content_types_for_snapshot_assets() {
    assert_eq!(
        mime_for_path(Path::new("snapshot.html")),
        "text/html; charset=utf-8"
    );
    assert_eq!(mime_for_path(Path::new("a.JPG")), "image/jpeg");
    assert_eq!(mime_for_path(Path::new("a.png")), "image/png");
    assert_eq!(mime_for_path(Path::new("a.webp")), "image/webp");
    assert_eq!(mime_for_path(Path::new("a.svg")), "image/svg+xml");
    assert_eq!(mime_for_path(Path::new("a.css")), "text/css; charset=utf-8");
    assert_eq!(mime_for_path(Path::new("f.woff2")), "font/woff2");
    assert_eq!(
        mime_for_path(Path::new("blob.bin")),
        "application/octet-stream"
    );
}

#[test]
fn allows_only_internal_navigation() {
    assert!(navigation_allowed(
        "fullfold://localhost/cap_123/snapshot.html"
    ));
    assert!(navigation_allowed(
        "http://fullfold.localhost/cap_123/snapshot.html"
    ));
    assert!(navigation_allowed("about:blank"));
    assert!(!navigation_allowed("https://example.com/a"));
    assert!(!navigation_allowed("mailto:a@b.com"));
    assert_eq!(
        external_link("https://example.com/a?b=1#c").as_deref(),
        Some("https://example.com/a?b=1#c")
    );
    assert_eq!(external_link("mailto:a@b.com").as_deref(), Some("mailto:a@b.com"));
    assert_eq!(
        external_link("www.example.com/a?b=1").as_deref(),
        Some("https://www.example.com/a?b=1")
    );
    assert!(external_link("fullfold://localhost/cap/x.html").is_none());
    assert!(external_link("about:blank").is_none());
    assert_eq!(
        new_window_action("https://example.com/x"),
        NewWindowAction::OpenExternal("https://example.com/x".to_string())
    );
    assert_eq!(
        new_window_action("fullfold://localhost/cap_1/x.html"),
        NewWindowAction::Allow
    );
    assert_eq!(new_window_action("javascript:void(0)"), NewWindowAction::Deny);
}

#[test]
fn parses_only_image_preview_ipc_messages() {
    assert_eq!(
        parse_image_preview_message(
            r#"{"type":"image-preview","src":"fullfold://localhost/cap_123/inline/a.png"}"#
        )
        .as_deref(),
        Some("fullfold://localhost/cap_123/inline/a.png")
    );
    assert_eq!(
        parse_image_preview_message(
            r#"{"src":" http://fullfold.localhost/cap_123/a.png ","type":"image-preview"}"#
        )
        .as_deref(),
        Some("http://fullfold.localhost/cap_123/a.png"),
        "字段顺序无关，地址两侧空白要裁掉"
    );
    assert_eq!(parse_image_preview_message(r#"{"type":"other","src":"x"}"#), None);
    assert_eq!(parse_image_preview_message(r#"{"type":"image-preview","src":"   "}"#), None);
    assert_eq!(parse_image_preview_message(r#"{"type":"image-preview"}"#), None);
    assert_eq!(parse_image_preview_message("not json"), None);
    assert_eq!(parse_image_preview_message(""), None);
}

#[test]
fn preview_gate_resolves_snapshot_images_and_blocks_animated() {
    let (_dir, mount) = mount();
    std::fs::write(mount.files_root.join("inline").join("anim.gif"), b"gif").unwrap();
    std::fs::write(mount.files_root.join("inline").join("anim.webp"), b"webp").unwrap();
    std::fs::write(mount.files_root.join("inline").join("pic.svg"), b"<svg/>").unwrap();
    std::fs::write(mount.files_root.join("inline").join("doc.pdf"), b"%PDF").unwrap();

    // 两种 scheme、query/fragment 与百分号路径都归一
    let ok = preview_path_for(
        &mount,
        "http://fullfold.localhost/cap_123/inline/a%20%E5%9B%BE.png?x=1#y",
    )
    .expect("静态图应放行");
    assert!(ok.is_file());
    assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/inline/pic.svg").is_some());

    // 动图扩展名（大小写不敏感）与非图片文件一律拒绝
    assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/inline/anim.gif").is_none());
    assert!(
        preview_path_for(&mount, "http://fullfold.localhost/cap_123/inline/anim.WEBP").is_none()
    );
    assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/inline/doc.pdf").is_none());

    // data:/外链/越权/其他条目：绝不解析
    assert!(preview_path_for(&mount, "data:image/png;base64,AAAA").is_none());
    assert!(preview_path_for(&mount, "blob:http://fullfold.localhost/deadbeef").is_none());
    assert!(preview_path_for(&mount, "https://example.com/a.png").is_none());
    assert!(preview_path_for(&mount, "http://127.0.0.1:8931/img/a.png").is_none());
    assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/../secret.png").is_none());
    assert!(preview_path_for(
        &mount,
        "http://fullfold.localhost/other/inline/a%20%E5%9B%BE.png"
    )
    .is_none());
}

#[test]
fn local_lightbox_source_gate_accepts_only_snapshot_schemes() {
    // 两种平台形态都放行（大小写不敏感，容忍首尾空白）
    assert!(is_local_lightbox_src(
        "fullfold://localhost/cap_123/inline/a.png"
    ));
    assert!(is_local_lightbox_src(
        "http://fullfold.localhost/cap_123/inline/a.png"
    ));
    assert!(is_local_lightbox_src(
        "https://fullfold.localhost/cap_123/inline/a.png"
    ));
    assert!(is_local_lightbox_src(
        "  HTTP://FULLFOLD.LOCALHOST/cap_123/a.png "
    ));

    // 远程未本地化图 / data: / blob: / 站外协议一律不归灯箱管
    for src in [
        "https://example.com/a.png",
        "http://127.0.0.1:8931/img/a.png",
        "data:image/png;base64,AAAA",
        "blob:http://fullfold.localhost/deadbeef",
        "file:///C:/Windows/web/a.png",
        "//127.0.0.1/a.png",
        // 前缀钓鱼域名绝不能放行
        "fullfold://localhost.evil.example/cap_123/a.png",
        "http://fullfold.localhost.evil.example/cap_123/a.png",
        "http://evilfullfold.localhost/cap_123/a.png",
    ] {
        assert!(!is_local_lightbox_src(src), "不应放行：{src}");
    }
}

#[test]
fn injected_script_gates_url_ownership_before_swallowing_clicks() {
    // 回归网（A 线补审缺陷）：注入脚本必须内嵌与宿主同源的本地协议清单，
    // 且在 preventDefault 之前判定归属——否则远程未本地化图被外层 <a> 包裹时
    // 点击会被吞掉：链接打不开、灯箱也解不出路径。
    let js = image_preview_js();
    assert!(
        !js.contains("__LOCAL_PREFIXES__"),
        "占位符必须已被协议清单替换"
    );
    for prefix in LOCAL_SRC_PREFIXES {
        assert!(
            js.contains(&format!("'{prefix}'")),
            "JS 缺少本地协议前缀：{prefix}"
        );
    }
    let gate = js
        .find("if (!isLocal(src)) { return; }")
        .expect("JS 必须在拦截前做归属判定");
    let prevent = js
        .find("ev.preventDefault();")
        .expect("JS 仍须拦截本地图点击");
    assert!(gate < prevent, "归属判定必须位于 preventDefault 之前");
    // 既有规则不回归：扩展名必为动图的格式（gif/apng）放行仍在拦截之前；
    // webp/avif 可能是静态图，交由宿主按文件头判定，脚本不再一刀切。
    let animated = js
        .find("(gif|apng)")
        .expect("gif/apng 放行规则必须保留");
    assert!(animated < prevent, "动图放行必须位于 preventDefault 之前");
}

#[test]
fn host_snapshot_and_video_frames_create_and_bind_generation() {
    let mut host = SnapshotHost::new();
    let mut frame = SnapshotFrame {
        mode_snapshot: true,
        video: None,
        visible: true,
        destroy: false,
        item_id: "cap_1".to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: Some("https://example.com/post".to_string()),
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 480.0),
        scale: 1.0,
        page: None,
    };
    let job = host.sync(&frame).create.expect("测量后应请求创建");
    assert!(job.url.ends_with("/cap_1/snapshot.html"));
    assert_eq!(job.item_id, "cap_1");
    assert_eq!(host.state(), SnapshotState::Creating);
    assert!(host.create_is_current(job.generation, "cap_1"));
    assert!(host.sync(&frame).create.is_none(), "创建中不重复发起");
    host.fail(job.generation, "测试用失败".to_string());
    assert!(matches!(host.state(), SnapshotState::Failed(_)));
    host.destroy();
    assert_eq!(host.state(), SnapshotState::Idle);
    assert!(host.mounted_item().is_none());

    // 视频帧走 __player__ 播放页。
    frame.mode_snapshot = false;
    frame.video = Some(VideoPage {
        video_id: "v0".to_string(),
        file: "original.mp4".to_string(),
        poster: Some("poster.jpg".to_string()),
        title: "示例视频".to_string(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        native_controls: true,
    });
    let video_job = host.sync(&frame).create.expect("视频模式应请求创建");
    assert!(video_job.url.contains("/cap_1/__player__"));
}

fn frame_snapshot(item: &str) -> SnapshotFrame {
    SnapshotFrame {
        mode_snapshot: true,
        video: None,
        visible: true,
        destroy: false,
        item_id: item.to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: Some("https://example.com/post".to_string()),
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 480.0),
        scale: 1.0,
        page: None,
    }
}

fn frame_video(item: &str, video_id: &str) -> SnapshotFrame {
    SnapshotFrame {
        mode_snapshot: false,
        video: Some(VideoPage {
            video_id: video_id.to_string(),
            file: "original.mp4".to_string(),
            poster: Some("poster.jpg".to_string()),
            title: "遮挡视频".to_string(),
            autoplay: true,
            resume_ms: None,
            is_gif: false,
            native_controls: true,
        }),
        visible: true,
        destroy: false,
        item_id: item.to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: None,
        allowed_file: None,
        origin: (10.0, 20.0),
        size: (640.0, 360.0),
        scale: 1.0,
        page: None,
    }
}

#[test]
fn applied_state_reapplies_visibility_after_suspend() {
    let mut applied = AppliedState::default();
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
    applied.commit_rect((0, 0, 1120, 840));
    applied.commit_visible(true);
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (false, false));
    assert_eq!(applied.plan((0, 0, 1120, 840), false), (false, true));
    applied.reset();
    assert_eq!(applied.visible(), None);
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
}

#[test]
fn applied_state_failure_does_not_commit_native_state() {
    let mut applied = AppliedState::default();
    let (set_rect, set_visible) = applied.plan((10, 20, 640, 480), true);
    assert!(set_rect && set_visible);
    let (again_rect, again_visible) = applied.plan((10, 20, 640, 480), true);
    assert!(again_rect && again_visible, "失败后必须继续重试而非记为已应用");
    applied.commit_visible(false);
    assert_eq!(applied.plan((10, 20, 640, 480), true), (true, true));
    assert_eq!(applied.visible(), Some(false));
}

#[test]
fn applied_state_tracks_page_geometry_and_scale() {
    let mut applied = AppliedState::default();
    let page = Some(PageGeometry {
        full_w: 640.0,
        full_h: 900.0,
        hidden_top: 120.0,
        scale: 1.0,
    });
    assert!(applied.plan_page(page));
    applied.commit_page(page);
    assert!(!applied.plan_page(page));
    assert!(applied.plan_page(Some(PageGeometry {
        full_w: 640.0,
        full_h: 900.0,
        hidden_top: 80.0,
        scale: 1.0,
    })));
    assert!(applied.plan_scale(2.0));
    applied.commit_scale(2.0);
    assert!(!applied.plan_scale(2.0));
    applied.reset();
    assert!(applied.plan_page(page));
    assert!(applied.plan_scale(1.0));
}

#[test]
fn suspend_invalidates_pending_create_and_clears_applied() {
    let mut host = SnapshotHost::new();
    let frame = frame_snapshot("cap_1");
    let job = host.sync(&frame).create.expect("应请求创建");
    host.applied_mut().commit_rect((0, 0, 1120, 840));
    host.applied_mut().commit_visible(true);
    assert_eq!(host.applied_mut().visible(), Some(true));

    let clean = SnapshotFrame {
        mode_snapshot: false,
        ..frame.clone()
    };
    assert!(host.sync(&clean).create.is_none());
    assert_eq!(host.state(), SnapshotState::Idle);
    assert!(!host.create_is_current(job.generation, "cap_1"));
    assert_eq!(host.applied_mut().visible(), None, "挂起必须清空已下发状态");

    let job2 = host.sync(&frame).create.expect("切回快照应重新创建");
    assert_ne!(job2.generation, job.generation, "每次创建都要推进代际");
    assert!(host.create_is_current(job2.generation, "cap_1"));
    assert!(!host.create_is_current(job.generation, "cap_1"));
    let (_, set_visible) = host.applied_mut().plan((0, 0, 1120, 840), true);
    assert!(set_visible);
}

#[test]
fn switching_item_invalidates_inflight_create() {
    let mut host = SnapshotHost::new();
    let first = frame_snapshot("cap_a");
    let job = host.sync(&first).create.expect("应请求创建");
    let second = frame_snapshot("cap_b");
    let job_b = host.sync(&second).create.expect("换文章后应为新文章创建");
    assert_eq!(job_b.item_id, "cap_b");
    assert_ne!(job_b.generation, job.generation);
    assert!(!host.create_is_current(job.generation, "cap_a"));
    assert!(!host.create_is_current(job_b.generation, "cap_a"));
    assert!(host.create_is_current(job_b.generation, "cap_b"));
}

#[test]
fn stale_generation_is_ignored() {
    assert_eq!(install_verdict(1, 2, Some("cap_1"), "cap_1"), InstallVerdict::Stale);
    assert_eq!(
        install_verdict(2, 2, Some("cap_other"), "cap_1"),
        InstallVerdict::Abandoned
    );
    assert_eq!(install_verdict(2, 2, Some("cap_1"), "cap_1"), InstallVerdict::Accept);

    let mut host = SnapshotHost::new();
    let frame = frame_snapshot("cap_1");
    let job = host.sync(&frame).create.expect("应请求创建");
    host.destroy();
    assert_eq!(host.state(), SnapshotState::Idle);
    host.fail(job.generation, "旧任务失败".to_string());
    assert_eq!(host.state(), SnapshotState::Idle);
    assert!(!host.create_is_current(job.generation, "cap_1"));
    // 创建失败后切换条目可重新进入 Idle 并重试。
    let fail_job = host.sync(&frame.clone()).create.expect("重新创建");
    host.fail(fail_job.generation, "缺少 WebView2 Runtime".into());
    assert!(matches!(host.state(), SnapshotState::Failed(_)));
    let mut other = frame_snapshot("cap_2");
    other.origin = (0.0, 0.0);
    let retry = host.sync(&other).create.expect("失败后切条目应允许重试");
    assert_eq!(retry.item_id, "cap_2");
}

#[test]
fn host_never_creates_before_measuring() {
    let mut host = SnapshotHost::new();
    let frame = SnapshotFrame {
        mode_snapshot: true,
        video: None,
        visible: true,
        destroy: false,
        item_id: "cap_1".to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: None,
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (0.0, 0.0),
        scale: 1.0,
        page: None,
    };
    assert!(host.sync(&frame).create.is_none(), "0×0 不该创建 WebView");
    assert_eq!(host.state(), SnapshotState::Idle);
    let frame = SnapshotFrame {
        size: (640.0, 480.0),
        ..frame
    };
    let job = host.sync(&frame).create.expect("测量后应请求创建");
    assert!(job.url.ends_with("/cap_1/snapshot.html"));
    assert_eq!(job.item_id, "cap_1");
    assert_eq!(host.state(), SnapshotState::Creating);
    assert!(host.create_is_current(job.generation, "cap_1"));
}

#[test]
fn hovering_tip_is_rendered_only_without_typography_or_popup() {
    assert!(should_render_reader_hover_tip(false, false, false));
    assert!(should_render_reader_hover_tip(true, false, false));
    assert!(!should_render_reader_hover_tip(false, true, false));
    assert!(!should_render_reader_hover_tip(false, false, true));
    assert!(!should_render_reader_hover_tip(true, true, true));
}

#[test]
fn stale_captured_pointer_and_outside_clicks_never_forward_to_native_surface() {
    let bounds = LogicalRect::new(100.0, 100.0, 400.0, 300.0);
    // 正常内部按下：进入拖拽捕获。
    let press = native_pointer_decision((150.0, 150.0), bounds, true, false, PointerKind::Down);
    assert_eq!(press, PointerDecision { forward: true, clamp: false, set_capture: Some(true) });
    // 拖拽越界移动/松开：允许夹紧转发并结束捕获。
    let drag = native_pointer_decision((520.0, 150.0), bounds, true, true, PointerKind::Move);
    assert_eq!(drag, PointerDecision { forward: true, clamp: true, set_capture: None });
    let release = native_pointer_decision((-5.0, 150.0), bounds, true, true, PointerKind::Up);
    assert_eq!(release, PointerDecision { forward: true, clamp: true, set_capture: Some(false) });
    // stale capture 下，native surface 外的 MouseDown/Scroll 不得误投给 WebView；
    // 未处于拖拽捕获时的越界 Move 同样必须忽略。
    let stale_scroll = native_pointer_decision((800.0, 700.0), bounds, true, true, PointerKind::Scroll);
    assert!(!stale_scroll.forward, "越界滚轮不得转发");
    let stale_move = native_pointer_decision((800.0, 700.0), bounds, true, false, PointerKind::Move);
    assert!(!stale_move.forward, "无拖拽捕获的越界 Move 不得转发");
    let stale_down = native_pointer_decision((800.0, 700.0), bounds, true, true, PointerKind::Down);
    assert!(!stale_down.forward);
    assert_eq!(stale_down.set_capture, Some(false), "越界按下必须清掉 stale capture");
    // 不可见/零尺寸：全部拒绝。
    assert!(!native_pointer_decision((150.0, 150.0), bounds, false, false, PointerKind::Down).forward);
    assert!(!native_pointer_decision(
        (150.0, 150.0),
        LogicalRect::new(0.0, 0.0, 0.0, 0.0),
        true,
        false,
        PointerKind::Down
    )
    .forward);
}

#[test]
fn composition_is_wired_for_layered_base_native_overlay_rendering() {
    let window_render = include_str!("../src/app/window_render.rs");
    let popout = include_str!("../src/ui/reader_popout/window.rs");
    let pane = include_str!("../src/ui/reader/pane.rs");
    let bottom = include_str!("../src/ui/reader/bottom.rs");
    let article = include_str!("../src/ui/reader/article.rs");
    let preview = include_str!("../src/ui/overlay/preview.rs");
    let lightbox = include_str!("../src/ui/video/lightbox.rs");
    let composition = include_str!("../src/platform/composition.rs");
    assert!(composition.contains("enable_window_composition"));
    assert!(composition.contains("create_native_surface"));
    assert!(composition.contains("on_input"));
    assert!(composition.contains("with_composition_surface"));
    for key in [
        "compose_overlay_opt(overlay)",
        "compose_overlay_opt(ctx_menu)",
        "compose_overlay_opt(image_pick)",
        "compose_overlay_opt(dialog)",
        "compose_overlay_opt(settings_dlg)",
        "compose_overlay_opt(search_panel)",
        "let notice_layers: Vec<AnyElement> = notice_layers",
        "compose_overlay_opt(media_notes_panel)",
        "compose_overlay_opt(media_notes_editor)",
        "compose_overlay_opt(video_lightbox)",
    ] {
        assert!(window_render.contains(key), "主窗前景层必须走 overlay：{key}");
    }
    assert!(window_render.contains("overlay_base"));
    assert!(window_render.contains("video_lightbox_base"));
    for key in [
        "let notice_layers: Vec<AnyElement> = notice_layers",
        "compose_overlay_opt(dialog)",
        "compose_overlay_opt(search_panel)",
    ] {
        assert!(popout.contains(key), "独立阅读窗前景层必须走 overlay：{key}");
    }
    for key in [
        "compose_overlay(layer)",
        "compose_overlay(panel)",
        "compose_overlay(find_bar)",
        "compose_overlay(bubble.into_any_element())",
        "compose_overlay(self.render_typography_popover(cx).into_any_element())",
        "compose_overlay(menu)",
    ] {
        assert!(pane.contains(key), "阅读区前景层必须走 overlay：{key}");
    }
    assert!(bottom.contains("compose_overlay(popup_el)"));
    assert!(article.contains("compose_overlay(toc)"));
    assert!(preview.contains("ql:chrome"));
    assert!(lightbox.contains("vlb:chrome"));
}

#[test]
fn webview_backends_use_composition_contract_without_rect_holes() {
    let windows = include_str!("../src/platform/webview/windows.rs");
    let windows_input = include_str!("../src/platform/webview/windows_input.rs");
    let macos = include_str!("../src/platform/webview/macos.rs");
    let stub = include_str!("../src/platform/webview/stub.rs");
    let protocol = include_str!("../src/platform/webview/protocol.rs");
    assert!(windows.contains("CreateCoreWebView2CompositionController"));
    assert!(windows.contains("SetRootVisualTarget"));
    assert!(windows.contains("SetShouldDetectMonitorScaleChanges(false)"));
    assert!(windows.contains("SetRasterizationScale"));
    assert!(windows.contains("AddWebResourceRequestedFilter"));
    assert!(windows.contains("AcceleratorKeyPressedEventHandler"));
    assert!(windows.contains("SetAreBrowserAcceleratorKeysEnabled(false)"));
    assert!(windows.contains("set_compositor_recreated_callback"));
    assert!(windows_input.contains("native_pointer_decision"));
    assert!(windows_input.contains("SendMouseInput"));
    assert!(windows.contains("commit()"));
    assert!(!windows.contains("SetWindowRgn"));
    assert!(!windows.contains("SetClip"));
    assert!(!windows.contains("set_clip_rects"));
    assert!(macos.contains("build_as_child"));
    assert!(macos.contains("platform_handle"));
    assert!(!macos.contains("layer_mask_piece_frame"));
    assert!(!macos.contains("hit_region_contains"));
    assert!(!macos.contains("FullfoldWebViewClipHost"));
    assert!(stub.contains("impl NativeWebView"));
    assert!(macos.contains("build_wry_webview"));
    assert!(!windows.contains("build_wry_webview"));
    let _ = protocol;
    assert!(!include_str!("../src/ui/reader/find.rs").contains("snapshot_find_clip_excludes"));
    assert!(!include_str!("../src/ui/media_notes_panel.rs").contains("exclude_rects"));
}

#[test]
fn player_html_escapes_and_encodes() {
    let html = player_html(&VideoPage {
        video_id: "v1".to_string(),
        file: "files or 目录/视频 1.mp4".to_string(),
        poster: Some("封面.jpg".to_string()),
        title: "<script>alert('x')</script>".to_string(),
        autoplay: true,
        resume_ms: Some(12_500),
        is_gif: false,
        native_controls: true,
    });
    assert!(!html.contains("<script>alert"), "标题必须转义");
    assert!(html.contains("&lt;script&gt;"), "标题必须转义为实体");
    assert!(
        html.contains("files%20or%20%E7%9B%AE%E5%BD%95/%E8%A7%86%E9%A2%91%201.mp4"),
        "视频路径必须百分号编码"
    );
    assert!(html.contains("poster=\"%E5%B0%81%E9%9D%A2.jpg\""));
    assert!(html.contains("<video"), "播放页必须是原生 video 元素");
    assert!(html.contains("controls"), "必须带系统原生控制条");
    assert!(!html.contains("controls=false"), "不得禁用原生控制条");
    assert!(!html.contains("class=\"hud\""), "不得绘制覆盖原生控件的自绘层");
    assert!(html.contains("autoplay"), "autoplay=true 必须输出 autoplay 属性");
    assert!(html.contains("resumeSec=12.500"), "resume_ms 必须注入续播秒数");
    assert!(html.contains("video-progress"), "播放页必须回传播放进度 IPC");
    assert!(html.contains("__ffSetGeometry"), "播放页必须支持 native bounds 页面几何");
}

#[test]
fn range_parsing_covers_media_requests() {
    assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
    assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
    assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
    assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
    assert_eq!(parse_range("bytes=-500", 100), Some((0, 99)));
    assert_eq!(parse_range("bytes=100-", 100), None, "起点越界视为无效");
    assert_eq!(parse_range("bytes=5-2", 100), None);
    assert_eq!(parse_range("bytes=-0", 100), None);
    assert_eq!(parse_range("items=0-1", 100), None);
    assert_eq!(parse_range("bytes=0-", 0), None);
    assert_eq!(parse_range("bytes=0-9, 20-29", 100), Some((0, 9)), "只取单段");
}

#[test]
fn native_controls_mode_change_reloads_page_but_resume_does_not() {
    let base = VideoPage {
        video_id: "v0".to_string(),
        file: "original.mp4".to_string(),
        poster: None,
        title: "快看视频".to_string(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        native_controls: false,
    };
    let mut native = base.clone();
    native.native_controls = true;
    assert!(
        video_mount_changed(
            Some("cap_1"),
            Some(&base),
            None,
            "cap_1",
            Some(&native),
            None,
        ),
        "快看宿主时间轴与原控件分支切换必须重载播放页"
    );
    let mut resumed = base.clone();
    resumed.resume_ms = Some(9_000);
    assert!(
        !video_mount_changed(
            Some("cap_1"),
            Some(&base),
            None,
            "cap_1",
            Some(&resumed),
            None,
        ),
        "进度续播不得因 native_controls 相同触发重载"
    );
}

#[test]
fn video_progress_ipc_parser_and_pause_script_stay_valid() {
    assert_eq!(
        parse_video_progress_message(r#"{"type":"video-progress","video_id":"v1","sec":14.25}"#),
        Some(("v1".to_string(), 14.25))
    );
    assert_eq!(
        parse_video_progress_message(r#"{"type":"video-progress","video_id":"","sec":1.0}"#),
        None
    );
    assert_eq!(
        parse_video_progress_message(r#"{"type":"video-progress","video_id":"v1","sec":-2.0}"#),
        None
    );
    let script = pause_video_js();
    assert!(script.contains("pause()"));
    assert!(script.contains("__ffVideoCmd"));
}

#[test]
fn reaps_only_after_thirty_idle_seconds() {
    let now = Instant::now();
    assert!(!idle_expired(now, now));
    assert!(!idle_expired(now, now + Duration::from_secs(29)));
    assert!(idle_expired(now, now + Duration::from_secs(30)));
    assert!(idle_expired(now, now + Duration::from_secs(90)));
}

#[test]
fn percent_decoding_keeps_unknown_escapes() {
    assert_eq!(percent_decode("a%20b"), "a b");
    assert_eq!(percent_decode("a%2Fb"), "a/b");
    assert_eq!(percent_decode("100%"), "100%");
    assert_eq!(percent_decode("a%zzb"), "a%zzb");
    assert_eq!(percent_decode("a%2"), "a%2");
    assert_eq!(percent_decode("%"), "%");
}

#[test]
fn percent_decoding_never_slices_multibyte_chars() {
    assert_eq!(percent_decode("增长50%图.png"), "增长50%图.png");
    assert_eq!(percent_decode("foo%a中.jpg"), "foo%a中.jpg");
    assert_eq!(percent_decode("%中"), "%中");
    assert_eq!(percent_decode("100%图%20a.png"), "100%图 a.png");
    assert_eq!(percent_decode("%E5%9B%BE%20a"), "图 a");
}
