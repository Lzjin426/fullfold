//! `snapshot_webview` 状态机与自定义协议集成测试：路径穿越防护、MIME、灯箱归属、遮挡矩阵、冻结帧与代际管理。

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
fn occlusion_matrix_hides_on_any_overlay() {
    let base = OcclusionInput {
        space_clips: true,
        mode_snapshot: true,
        has_snapshot: true,
        is_article: true,
        ..Default::default()
    };
    assert!(should_show_webview(&base));
    // 每个遮挡开关单独打开都必须隐藏
    let toggles: [(&str, fn(&mut OcclusionInput)); 25] = [
        ("welcome", |i| i.welcome = true),
        ("settings", |i| i.settings = true),
        ("quiet_dialog", |i| i.quiet_dialog = true),
        ("dialog", |i| i.dialog = true),
        ("overlay", |i| i.overlay = true),
        ("reader", |i| i.reader = true),
        ("drag", |i| i.drag = true),
        ("context_menu", |i| i.context_menu = true),
        ("popup", |i| i.popup = true),
        ("typography", |i| i.typography = true),
        ("bottom_folder", |i| i.bottom_folder = true),
        ("notices", |i| i.notices = true),
        ("clipboard_prompt", |i| i.clipboard_prompt = true),
        ("pair_prompt", |i| i.pair_prompt = true),
        ("inspector_popover", |i| i.inspector_popover = true),
        ("image_pick", |i| i.image_pick = true),
        ("recapture_dialog", |i| i.recapture_dialog = true),
        ("quiet_repo_picker", |i| i.quiet_repo_picker = true),
        ("obsidian_picker", |i| i.obsidian_picker = true),
        ("hover_tip", |i| i.hover_tip = true),
        ("selection_popover", |i| i.selection_popover = true),
        ("image_preview", |i| i.image_preview = true),
        ("search_panel", |i| i.search_panel = true),
        ("archive_confirm", |i| i.archive_confirm = true),
        ("quiet_versions", |i| i.quiet_versions = true),
    ];
    for (label, set) in toggles {
        let mut input = base.clone();
        set(&mut input);
        assert!(!should_show_webview(&input), "{label} 必须隐藏内嵌快照");
    }
    // 前置条件不满足也一律隐藏
    for (label, set) in [
        ("space", (|i: &mut OcclusionInput| i.space_clips = false) as fn(&mut OcclusionInput)),
        ("mode", |i: &mut OcclusionInput| i.mode_snapshot = false),
        ("loading", |i: &mut OcclusionInput| i.loading = true),
        ("error", |i: &mut OcclusionInput| i.has_error = true),
        ("no_snapshot", |i: &mut OcclusionInput| i.has_snapshot = false),
        ("not_article", |i: &mut OcclusionInput| i.is_article = false),
    ] {
        let mut input = base.clone();
        set(&mut input);
        assert!(!should_show_webview(&input), "{label} 必须隐藏内嵌快照");
    }
}

#[test]
fn video_mode_visibility_and_player_page() {
    // 视频播放模式：与快照互斥，只要求「剪藏空间 + 视频条目 + 无遮挡」。
    let mut input = OcclusionInput {
        space_clips: true,
        mode_video: true,
        is_video: true,
        ..Default::default()
    };
    assert!(should_show_webview(&input), "已下载视频应显示内嵌播放器");
    input.settings = true;
    assert!(!should_show_webview(&input), "设置遮挡时必须隐藏播放器");
    let input = OcclusionInput {
        space_clips: true,
        mode_video: true,
        is_video: false,
        ..Default::default()
    };
    assert!(!should_show_webview(&input), "非视频条目不能进入播放模式");

    // 宿主：视频帧走 __player__ 导航，不加载 snapshot.html。
    let mut host = SnapshotHost::new();
    let frame = SnapshotFrame {
        mode_snapshot: false,
        video: Some(VideoPage {
            video_id: "v0".to_string(),
            file: "original.mp4".to_string(),
            poster: Some("poster.jpg".to_string()),
            title: "示例视频".to_string(),
            autoplay: true,
            resume_ms: None,
            is_gif: false,
            native_controls: true,
        }),
        occluded: false,
        destroy: false,
        item_id: "cap_v1".to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: None,
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 360.0),
        scale: 1.0,
        clip_rects: None,
    };
    let job = host.sync(&frame).create.expect("视频模式应请求创建");
    assert!(
        job.url.contains("/cap_v1/__player__"),
        "视频必须加载播放页：{}",
        job.url
    );
    // 创建在飞时不重复创建；代际仍对当前条目有效。
    assert!(host.sync(&frame).create.is_none());
    assert!(host.create_is_current(job.generation, "cap_v1"));
}

#[test]
fn occluded_video_first_mount_and_reload_defer_autoplay_until_unoccluded() {
    // 纯判定：遮挡态首次挂载 / 切换视频重载均延迟；解除遮挡后恢复加载。
    assert_eq!(
        video_load_gate(true, true, false, false),
        VideoLoadGate::DeferCreate,
        "遮挡态首次挂载必须延迟创建/加载 autoplay 页面"
    );
    assert_eq!(
        video_load_gate(true, true, true, true),
        VideoLoadGate::DeferReload,
        "遮挡态切换视频重载必须延迟，不得立刻 live.load autoplay 新页"
    );
    assert_eq!(
        video_load_gate(true, false, false, false),
        VideoLoadGate::Allow,
        "解除遮挡后首次挂载应正常创建加载"
    );
    assert_eq!(
        video_load_gate(true, false, true, true),
        VideoLoadGate::Allow,
        "解除遮挡后切换视频应正常重载"
    );
    assert_eq!(
        video_load_gate(true, true, true, false),
        VideoLoadGate::Allow,
        "同视频进入遮挡只暂停隐藏，不触发重载"
    );
    assert_eq!(
        video_load_gate(false, true, false, true),
        VideoLoadGate::Allow,
        "快照模式遮挡行为保持原流程"
    );

    let make_frame = |video_id: &str, occluded: bool| SnapshotFrame {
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
        occluded,
        destroy: false,
        item_id: "cap_occ".to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: None,
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 360.0),
        scale: 1.0,
        clip_rects: None,
    };

    // 宿主实跑：遮挡态首次挂载完全不创建 WebView；解除遮挡后才下发播放页创建任务。
    let mut host = SnapshotHost::new();
    let mut frame = make_frame("v0", true);
    assert!(
        host.sync(&frame).create.is_none(),
        "遮挡态首次挂载不得创建/加载 WebView"
    );
    assert_eq!(host.state(), SnapshotState::Idle);
    frame.occluded = false;
    let job = host.sync(&frame).create.expect("解除遮挡后应正常创建播放页");
    assert!(job.url.contains("/cap_occ/__player__"), "应加载视频播放页：{}", job.url);
    assert!(host.create_is_current(job.generation, "cap_occ"));

    // Different entries can share v0, and returning to the first entry is a new load.
    let message = |job: &CreateJob| {
        let generation = job.url.rsplit_once("&g=").unwrap().1;
        format!(r#"{{"type":"video-progress","video_id":"v0","sec":12,"generation":{generation}}}"#)
    };
    let first_progress = message(&job);
    assert!(host.current_video_event(&first_progress, "cap_occ", "v0").is_some());
    frame.origin = (30.0, 60.0);
    frame.size = (900.0, 506.0);
    frame.video.as_mut().unwrap().resume_ms = Some(12_000);
    assert!(host.sync(&frame).create.is_none());
    assert!(host.current_video_event(&first_progress, "cap_occ", "v0").is_some());
    frame.item_id = "cap_second".to_string();
    let second = host.sync(&frame).create.expect("switch to another v0");
    assert!(host.current_video_event(&first_progress, "cap_second", "v0").is_none());
    assert!(host.current_video_event(&message(&second), "cap_second", "v0").is_some());
    frame.item_id = "cap_occ".to_string();
    let reopened = host.sync(&frame).create.expect("return to the original v0");
    assert!(host.current_video_event(&first_progress, "cap_occ", "v0").is_none());
    assert!(host.current_video_event(&message(&reopened), "cap_occ", "v0").is_some());

    // 创建在飞时进入遮挡：必须作废在飞创建，防旧任务晚到安装后漏声。
    let mut racing = SnapshotHost::new();
    let mut racing_frame = make_frame("v0", false);
    let initial = racing.sync(&racing_frame).create.expect("未遮挡首次挂载应创建");
    racing_frame.occluded = true;
    assert!(racing.sync(&racing_frame).create.is_none());
    assert_eq!(racing.state(), SnapshotState::Idle);
    assert!(
        !racing.create_is_current(initial.generation, "cap_occ"),
        "进入遮挡必须作废在飞创建任务"
    );

    // 遮挡态切换视频（item_changed）走 DeferReload 销毁分支；解除遮挡后按新视频重建。
    let mut switched = make_frame("v1", true);
    assert_eq!(
        video_load_gate(true, switched.occluded, true, true),
        VideoLoadGate::DeferReload
    );
    switched.occluded = false;
    let mut fresh = SnapshotHost::new();
    let new_job = fresh.sync(&switched).create.expect("解除遮挡后切换视频应正常加载");
    assert!(new_job.url.contains("/cap_occ/__player__"));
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
fn video_progress_ipc_parser_and_occlusion_find_bar() {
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
    let mut input = OcclusionInput {
        space_clips: true,
        mode_video: true,
        is_video: true,
        ..Default::default()
    };
    assert!(should_show_webview(&input));
    input.find_bar = true;
    assert!(!should_show_webview(&input), "页内查找条打开时必须隐藏原生视频");
    input.find_bar = false;
    input.toc_open = true;
    assert!(!should_show_webview(&input), "目录浮卡展开时必须隐藏原生视频");
    input.toc_open = false;
    input.anno_overlay = true;
    assert!(!should_show_webview(&input), "批注浮层抽屉展开时必须隐藏原生视频");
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
    // 末尾只剩一个十六进制字符
    assert_eq!(percent_decode("a%2"), "a%2");
    assert_eq!(percent_decode("%"), "%");
}

#[test]
fn percent_decoding_never_slices_multibyte_chars() {
    // 用户真实文件名：`%` 紧跟中文，旧实现会 `[i+1..i+3]` 切在多字节字符中间 panic。
    assert_eq!(percent_decode("增长50%图.png"), "增长50%图.png");
    assert_eq!(percent_decode("foo%a中.jpg"), "foo%a中.jpg");
    assert_eq!(percent_decode("%中"), "%中");
    assert_eq!(percent_decode("100%图%20a.png"), "100%图 a.png");
    // 合法转义与中文混排仍然正确解码
    assert_eq!(percent_decode("%E5%9B%BE%20a"), "图 a");
}

fn frame_snapshot(item: &str) -> SnapshotFrame {
    SnapshotFrame {
        mode_snapshot: true,
        video: None,
        occluded: false,
        destroy: false,
        item_id: item.to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: Some("https://example.com/post".to_string()),
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (640.0, 480.0),
        scale: 1.0,
        clip_rects: None,
    }
}

#[test]
fn applied_state_reapplies_visibility_after_suspend() {
    // 回归：挂起后 30 秒内切回，若 `applied` 仍记着 visible=true，
    // 就会跳过 set_visible(true) → 永久白屏。
    let mut applied = AppliedState::default();
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
    // 未提交前仍是待应用：失败时不会误记成已生效。
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
    applied.commit_rect((0, 0, 1120, 840));
    applied.commit_visible(true);
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (false, false));
    // 真正隐藏（挂起）时先下发 false，再清空记录
    assert_eq!(applied.plan((0, 0, 1120, 840), false), (false, true));
    applied.reset();
    assert_eq!(applied.visible(), None);
    // 恢复：必须重新下发尺寸与可见性
    assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
}

#[test]
fn applied_state_failure_does_not_commit_native_state() {
    let mut applied = AppliedState::default();
    // 模拟 set_rect 失败：不提交尺寸，下一帧仍要求重试。
    let (set_rect, set_visible) = applied.plan((10, 20, 640, 480), true);
    assert!(set_rect && set_visible);
    let (again_rect, again_visible) = applied.plan((10, 20, 640, 480), true);
    assert!(again_rect && again_visible, "失败后必须继续重试而非记为已应用");
    // 只成功提交隐藏状态：下一帧只重试尺寸与显示。
    applied.commit_visible(false);
    assert_eq!(applied.plan((10, 20, 640, 480), true), (true, true));
    assert_eq!(applied.visible(), Some(false));
}

#[test]
fn applied_state_tracks_native_clip_changes_without_duplicate_calls() {
    let mut applied = AppliedState::default();
    let clip = vec![(0, 0, 640, 300)];
    // 未提交前每次都需要重试；原生成功提交后才稳定不重复。
    assert!(applied.plan_clip(Some(clip.clone())));
    assert!(applied.plan_clip(Some(clip.clone())));
    applied.commit_clip(Some(clip.clone()));
    assert!(!applied.plan_clip(Some(clip.clone())));
    // 滚动导致交集变化：重新下发并提交。
    let scrolled = Some(vec![(0, 40, 640, 260)]);
    assert!(applied.plan_clip(scrolled.clone()));
    applied.commit_clip(scrolled);
    // 完全滚出视口：空区域表示隐藏。
    assert!(applied.plan_clip(Some(Vec::new())));
    applied.commit_clip(Some(Vec::new()));
    // 恢复完整显示：清除裁剪。
    assert!(applied.plan_clip(None));
    applied.commit_clip(None);
    assert!(!applied.plan_clip(None));
    // reset 后未知状态必须重新下发。
    applied.reset();
    assert!(applied.plan_clip(Some(clip.clone())));
    applied.commit_clip(Some(clip));
}

#[test]
fn suspend_invalidates_pending_create_and_clears_applied() {
    let mut host = SnapshotHost::new();
    let frame = frame_snapshot("cap_1");
    let job = host.sync(&frame).create.expect("应请求创建");
    // 模拟「此前已经显示过」
    host.applied_mut().commit_rect((0, 0, 1120, 840));
    host.applied_mut().commit_visible(true);
    assert_eq!(host.applied_mut().visible(), Some(true));

    let clean = SnapshotFrame {
        mode_snapshot: false,
        ..frame.clone()
    };
    assert!(host.sync(&clean).create.is_none());
    // 创建被作废、状态回到 Idle，30 秒内切回可以重新创建
    assert_eq!(host.state(), SnapshotState::Idle);
    assert!(!host.create_is_current(job.generation, "cap_1"));
    assert_eq!(host.applied_mut().visible(), None, "挂起必须清空已下发状态");

    let job2 = host.sync(&frame).create.expect("切回快照应重新创建");
    assert_ne!(job2.generation, job.generation, "每次创建都要推进代际");
    assert!(host.create_is_current(job2.generation, "cap_1"));
    assert!(!host.create_is_current(job.generation, "cap_1"));
    // 恢复可见：plan 必须要求重新下发 set_visible
    let (_, set_visible) = host.applied_mut().plan((0, 0, 1120, 840), true);
    assert!(set_visible);
}

#[test]
fn switching_item_invalidates_inflight_create() {
    let mut host = SnapshotHost::new();
    let first = frame_snapshot("cap_a");
    let job = host.sync(&first).create.expect("应请求创建");
    // 创建还没回来就换了文章：旧创建作废，并立刻为新文章发起新的创建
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
    // 旧任务晚到：不动当前状态、不记录过期错误。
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
    // 销毁后旧任务到达：既不能装上实例，也不能把状态改成 Failed
    host.fail(job.generation, "旧任务失败".to_string());
    assert_eq!(host.state(), SnapshotState::Idle);
    assert!(!host.create_is_current(job.generation, "cap_1"));
}

#[test]
fn host_never_creates_before_measuring() {
    let mut host = SnapshotHost::new();
    let frame = SnapshotFrame {
        mode_snapshot: true,
        video: None,
        occluded: false,
        destroy: false,
        item_id: "cap_1".to_string(),
        files_root: PathBuf::from("C:/tmp/files"),
        source_url: None,
        allowed_file: None,
        origin: (0.0, 0.0),
        size: (0.0, 0.0),
        scale: 1.0,
        clip_rects: None,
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
    // 创建中不重复发起
    assert!(host.sync(&frame).create.is_none());
    // 切回纯净阅读（destroy=false/mode=false）不会立刻销毁，留待 30s 回收
    host.fail(job.generation, "测试用失败".to_string());
    assert!(matches!(host.state(), SnapshotState::Failed(_)));
    host.destroy();
    assert_eq!(host.state(), SnapshotState::Idle);
    assert!(host.mounted_item().is_none());
}

fn dummy_render_image(width: u32, height: u32) -> Arc<gpui_kit::RenderImage> {
    let buf = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 255, 255]));
    Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(buf)]))
}

#[test]
fn hover_tip_is_suppressed_in_snapshot_mode() {
    // 顶栏向下悬停气泡在快照模式下必须被抑制，避免鼠标移过顶栏图标时整页闪白。
    assert!(should_render_reader_hover_tip(false, false, false));
    // 气泡收在顶栏带内，快照模式不再抑制。
    assert!(should_render_reader_hover_tip(true, false, false));
    assert!(!should_render_reader_hover_tip(false, true, false));
    assert!(!should_render_reader_hover_tip(false, false, true));
}

#[test]
fn freeze_lifecycle_paints_before_hiding_and_restores_on_unocclude() {
    let mut fc = FreezeController::default();
    let captured_size = (720.0, 540.0);

    // 1) 未遮挡：保持可见，无冻结帧。
    let s0 = fc.step(false, true, "cap_1", captured_size);
    assert_eq!(
        s0,
        FreezeStep {
            effective_visible: true,
            start_capture: None,
            request_next_frame: false,
            pause_video: false,
        }
    );
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));

    // 2) 打开浮层（occluded=true）：先发起异步截图，暂保持 WebView 可见避免闪白。
    let s1 = fc.step(true, true, "cap_1", captured_size);
    let generation = s1.start_capture.expect("应发起异步截图");
    assert!(s1.effective_visible, "抓取期间 WebView 必须保持可见");
    assert!(!s1.request_next_frame);
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));

    // 等待期间重复 step 不重复抓图、仍保持可见。
    let s1b = fc.step(true, true, "cap_1", captured_size);
    assert!(s1b.effective_visible);
    assert!(s1b.start_capture.is_none());

    // 3) 截图回调到达：进入 ReadyToPaint，底层垫图立即可供渲染并锁定抓取时的逻辑宽高。
    let img = dummy_render_image(4, 4);
    let img_id = img.id;
    assert!(fc.finish(generation, "cap_1", FreezeOutcome::Ready(img)));
    assert!(matches!(
        fc.backdrop(),
        FrozenBackdrop::Image { ref image, size } if image.id == img_id && size == captured_size
    ));

    // 4) 帧 N：GPUI 本帧绘制冻结帧，仍保持 WebView 可见 1 帧并请求下一帧。
    let s2 = fc.step(true, true, "cap_1", captured_size);
    assert!(s2.effective_visible, "画冻结帧的同一帧先保持 WebView 可见");
    assert!(s2.request_next_frame, "必须请求下一帧完成隐藏切换");
    assert!(matches!(
        fc.backdrop(),
        FrozenBackdrop::Image { ref image, size } if image.id == img_id && size == captured_size
    ));

    // 5) 帧 N+1：即便此时窗口缩放或拖分栏，冻结帧仍锁定抓取时的 1:1 逻辑宽高防拉伸。
    let resized = (960.0, 620.0);
    let s3 = fc.step(true, true, "cap_1", resized);
    assert!(!s3.effective_visible, "冻结帧落地后必须隐藏原生 WebView");
    assert!(!s3.request_next_frame);
    assert!(matches!(
        fc.backdrop(),
        FrozenBackdrop::Image { ref image, size } if image.id == img_id && size == captured_size
    ));

    // 6) 关闭浮层（occluded=false）：同一帧立刻恢复 WebView 可见并释放冻结帧纹理！
    let s4 = fc.step(false, true, "cap_1", resized);
    assert!(s4.effective_visible, "遮挡解除后必须立即恢复可见");
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
    let retired = fc.drain_retired();
    assert_eq!(retired.len(), 1, "旧冻结帧必须进入待释放队列以 drop_image");
    assert_eq!(retired[0].id, img_id);
    assert!(fc.drain_retired().is_empty());
}

#[test]
fn freeze_timeout_and_failure_always_hide_webview_with_fallback() {
    for outcome_kind in ["timeout", "failed"] {
        let mut fc = FreezeController::default();
        let sz = (640.0, 480.0);
        let s1 = fc.step(true, true, "cap_1", sz);
        let generation = s1.start_capture.expect("应发起异步截图");
        assert!(s1.effective_visible);

        let outcome = if outcome_kind == "timeout" {
            FreezeOutcome::TimedOut
        } else {
            FreezeOutcome::Failed("模拟失败".to_string())
        };
        assert!(fc.finish(generation, "cap_1", outcome));
        assert!(matches!(fc.backdrop(), FrozenBackdrop::Fallback));

        // 帧 N 先画柔和兜底提示并请求下一帧，帧 N+1 必定隐藏 WebView（绝不挡住弹窗）。
        let s2 = fc.step(true, true, "cap_1", sz);
        assert!(s2.request_next_frame);
        let s3 = fc.step(true, true, "cap_1", sz);
        assert!(!s3.effective_visible, "{outcome_kind} 后必须隐藏 WebView");
        assert!(matches!(fc.backdrop(), FrozenBackdrop::Fallback));
    }
}

#[test]
fn fast_unocclude_during_capture_discards_stale_callback_without_hiding() {
    let mut fc = FreezeController::default();
    let sz = (640.0, 480.0);
    let s1 = fc.step(true, true, "cap_1", sz);
    let generation = s1.start_capture.expect("应发起异步截图");
    assert!(s1.effective_visible);

    // 回调尚未到达，用户就关掉了菜单（occluded=false）。
    let s2 = fc.step(false, true, "cap_1", sz);
    assert!(s2.effective_visible);
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));

    // 晚到的回调必须被代际判定丢弃，不能隐藏 WebView，也不能留下纹理。
    let stale_img = dummy_render_image(2, 2);
    assert!(!fc.finish(generation, "cap_1", FreezeOutcome::Ready(stale_img)));
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
    assert!(fc.drain_retired().is_empty());

    // 再次保持未遮挡，持续可见。
    let s3 = fc.step(false, true, "cap_1", sz);
    assert!(s3.effective_visible);
}

#[test]
fn freeze_without_live_capture_hides_immediately_with_fallback() {
    // 非 macOS 平台或 WebView 尚不可见时：不等待截图，立刻隐藏并提供柔和占位。
    let mut fc = FreezeController::default();
    let sz = (640.0, 480.0);
    let s1 = fc.step(true, false, "cap_1", sz);
    assert!(!s1.effective_visible);
    assert!(s1.start_capture.is_none());
    assert!(!s1.request_next_frame);
    assert!(matches!(fc.backdrop(), FrozenBackdrop::Fallback));

    // 解除遮挡恢复可见。
    let s2 = fc.step(false, false, "cap_1", sz);
    assert!(s2.effective_visible);
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
}

#[test]
fn clearing_freeze_on_item_switch_or_destroy_retires_texture_and_invalidates_gen() {
    let mut fc = FreezeController::default();
    let sz = (640.0, 480.0);
    let generation = fc.step(true, true, "cap_a", sz).start_capture.unwrap();
    let img = dummy_render_image(4, 4);
    assert!(fc.finish(generation, "cap_a", FreezeOutcome::Ready(img)));
    let _ = fc.step(true, true, "cap_a", sz);
    let _ = fc.step(true, true, "cap_a", sz);
    assert!(matches!(fc.backdrop(), FrozenBackdrop::Image { .. }));

    // 换文章 / 切回纯净阅读 / 销毁时调用 clear()
    fc.clear();
    assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
    assert_eq!(fc.drain_retired().len(), 1);

    // 旧文章回调不会污染新状态
    let late = dummy_render_image(4, 4);
    assert!(!fc.finish(generation, "cap_a", FreezeOutcome::Ready(late)));
}


#[test]
fn occlusion_freeze_pauses_video_once_and_pause_script_is_valid() {
    let mut fc = FreezeController::default();
    let sz = (640.0, 360.0);
    // 首次进入遮挡：状态机发出暂停视频指令。
    let enter = fc.step(true, true, "pv_1", sz);
    assert!(enter.pause_video, "遮挡首帧必须触发暂停指令");
    // 同一遮挡期后续抓图/隐藏帧不重复刷暂停脚本。
    let next = fc.step(true, true, "pv_1", sz);
    assert!(!next.pause_video);
    let _ = fc.step(false, true, "pv_1", sz);
    assert!(fc.step(true, false, "pv_1", sz).pause_video);
    let script = pause_video_js();
    assert!(script.contains("pause()"), "暂停脚本必须直接调用 video.pause()：{script}");
    assert!(script.contains("__ffVideoCmd"), "暂停脚本需同步播放页进度：{script}");
}

#[test]
fn macos_webview_clip_visibility_and_overlay_occlusion_wiring_stays_single_source() {
    let layout = include_str!("../src/app/layout.rs");
    let standalone = include_str!("../src/app/standalone_video.rs");
    let panel = include_str!("../src/ui/media_notes_panel.rs");
    let clip = include_str!("../src/ui/clipboard_prompt.rs");
    let macos = include_str!("../src/platform/webview/macos.rs");
    for key in [
        "clipboard_prompt: self.clipboard_prompt.prompt.is_some()",
        "pair_prompt: self.pair_prompt.is_some()",
        "inspector_popover: self.navigation.inspector_popover.is_some()",
        "image_pick: self.clip_images.pick.is_some()",
        "recapture_dialog: !self.modal.recapture_queue.is_empty()",
        "quiet_repo_picker: self.quiet.repo_picker.is_some()",
        "obsidian_picker: self.quiet.obsidian_picker.is_some()",
    ] {
        assert!(layout.contains(key), "主窗口遮挡矩阵缺少：{key}");
        assert!(standalone.contains(key), "独立视频遮挡矩阵缺少：{key}");
    }
    assert!(layout.contains("anno_overlay: self.annotation_drawer_visible()"));
    assert!(panel.contains("clipboard_prompt_exclude_rect"));
    assert!(clip.contains("clipboard_prompt_exclude_rect"));
    // macOS 原生层：视觉裁剪落在自建命中宿主层，setGeometryFlipped 沿用视图 isFlipped，
    // 但 mask 子层 frame 实测按 bottom-up 解释，故固定走 layer_mask_piece_frame(..., false)
    // 翻转 y；隐藏时同时收起宿主与 WKWebView，并把子层裁在 frame 内避免底部漏条。
    for marker in [
        "setMasksToBounds: YES",
        "setGeometryFlipped:",
        "anchor, isFlipped",
        "layer_mask_piece_frame",
        "parent_frame_origin_y",
        "setHidden: hidden",
        "setWantsLayer: YES",
    ] {
        assert!(macos.contains(marker), "macOS 裁剪/隐藏实现缺少：{marker}");
    }
    assert!(
        macos.contains("bounds.size.height,\n                        false,"),
        "macOS mask 子层 frame 必须固定传 false 按 bottom-up 翻转 y"
    );
    assert!(!macos.contains("isGeometryFlipped];"), "不得用 CALayer.isGeometryFlipped 决定 mask 方向");
    assert!(!macos.contains("geometryFlipped];"), "不得调用不存在的 geometryFlipped getter");
}
