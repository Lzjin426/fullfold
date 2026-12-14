//! 视频剪藏集成回归：秒存（不下载）、索引过滤口径、手动下载升级、DRM/会员拒绝与取消。
//!
//! 下载链路用 rustc 现场编译的假 yt-dlp / ffmpeg 走真实子进程与真实文件系统，
//! 覆盖进度解析、原子落盘与状态持久化；真实网络样本在真机 E2E 里单独取证。

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use fullfold_core::video::{
    VideoClippingRequest, VideoDownloadEvent, VideoDownloadOptions, VideoError, VideoPhase,
    VideoToolset,
};
use fullfold_core::{Backend, Filter, Fullfold, ItemKind, ScopeFilter, Sort};
use image::ImageEncoder;

fn png_data_url() -> String {
    let mut bytes = Vec::new();
    let pixels = [200u8, 50, 50, 255];
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&pixels, 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    format!("data:image/png;base64,{}", base64(&bytes))
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[((b[0] & 0b11) << 4 | b[1] >> 4) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((b[1] & 0b1111) << 2 | b[2] >> 6) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0b111111) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn sample_request(page_url: &str) -> VideoClippingRequest {
    VideoClippingRequest {
        page_url: page_url.to_string(),
        media_url: None,
        title: "测试视频".to_string(),
        poster: Some(png_data_url()),
        platform: None,
        captured_at: None,
        duration_ms: Some(12_500),
        expected_bytes: Some(1_000_000),
        tags: Vec::new(),
        folders: Vec::new(),
    }
}

fn item_files_dir(backend: &Fullfold, id: &str) -> PathBuf {
    // 秒存条目 original_path 回退到封面；父目录就是 files/。
    backend
        .original_path(&id.to_string())
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn video_clipping_saves_poster_and_metadata_without_download() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();

    let outcome = backend
        .save_video_clipping(&sample_request("https://x.com/example/status/123"))
        .unwrap();
    assert!(!outcome.duplicate);

    let item = backend.item(&outcome.id).unwrap();
    assert_eq!(item.kind, ItemKind::Video);
    assert_eq!(item.duration_ms, 12_500);
    assert_eq!(item.expected_bytes, Some(1_000_000));
    assert_eq!(item.cover.as_deref(), Some("files/poster.png"));
    assert_eq!(item.bytes, 0);
    assert_eq!(item.sha256, "");
    let state = backend.video_state(&outcome.id).unwrap();
    assert!(!state.ready, "秒存不得有播放文件");

    let files = item_files_dir(&backend, &outcome.id);
    assert!(files.join("poster.png").is_file(), "封面必须落盘");
    assert!(
        !files.join("original.mp4").exists(),
        "秒存绝不能触发视频下载"
    );

    // 索引口径回归（旧代码在这里会把视频从剪藏/全部里过滤掉，必红）。
    let clips = backend.counts_for(Some(ScopeFilter::Clips)).unwrap();
    assert_eq!(clips.all, 1, "剪藏计数包含视频");
    let gallery = backend.counts_for(Some(ScopeFilter::Gallery)).unwrap();
    assert_eq!(gallery.all, 0, "图库不得计入视频");
    assert_eq!(backend.counts().unwrap().all, 1, "「全部」包含视频");

    let clips_filter = Filter {
        scope: Some(ScopeFilter::Clips),
        ..Default::default()
    };
    let page = backend
        .query(&clips_filter, Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.total, 1);
    let summary = &page.items[0];
    assert_eq!(summary.kind, ItemKind::Video);
    assert_eq!(summary.duration_ms, 12_500);
    assert_eq!(
        summary.expected_bytes,
        Some(1_000_000),
        "摘要行映射必须带出 expected_bytes"
    );
    assert_eq!(summary.platform.as_deref(), Some("x"));
    assert!(summary.has_cover);
    assert!(!summary.video_ready);

    // 搜索面板与分页共用 SUMMARY_COLUMNS，标题组命中同样带出 expected_bytes。
    let groups = backend
        .search_groups("测试视频", Some(ScopeFilter::Clips), 10)
        .unwrap();
    assert_eq!(groups.title_hits.len(), 1);
    assert_eq!(groups.title_hits[0].expected_bytes, Some(1_000_000));

    let gallery_filter = Filter {
        scope: Some(ScopeFilter::Gallery),
        ..Default::default()
    };
    assert_eq!(
        backend
            .query(&gallery_filter, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        0
    );

    // 同来源去重：第二次秒存返回已有条目，不产生第二条。
    let again = backend
        .save_video_clipping(&sample_request("https://x.com/example/status/123"))
        .unwrap();
    assert!(again.duplicate);
    assert_eq!(again.id, outcome.id);
    assert_eq!(backend.counts_for(Some(ScopeFilter::Clips)).unwrap().all, 1);

    // 重启（重开库）后条目与状态保持。
    drop(backend);
    let backend = Fullfold::open(&library).unwrap();
    let page = backend
        .query(&clips_filter, Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].kind, ItemKind::Video);
    assert!(!page.items[0].video_ready);
    assert_eq!(
        page.items[0].expected_bytes,
        Some(1_000_000),
        "重开库读取索引仍带出 expected_bytes"
    );

    // 删索引后从 item.json 全量重建，视频元数据回填不丢。
    drop(backend);
    let index = library.join(".fullfold/index.db");
    let _ = fs::remove_file(&index);
    let _ = fs::remove_file(index.with_extension("db-wal"));
    let _ = fs::remove_file(index.with_extension("db-shm"));
    let backend = Fullfold::open(&library).unwrap();
    let page = backend
        .query(&clips_filter, Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].duration_ms, 12_500);
    assert_eq!(
        page.items[0].expected_bytes,
        Some(1_000_000),
        "索引重建必须从 item.json 回填 expected_bytes"
    );
}

fn fake_tools() -> &'static VideoToolset {
    static TOOLS: OnceLock<VideoToolset> = OnceLock::new();
    static KEEP: OnceLock<tempfile::TempDir> = OnceLock::new();
    TOOLS.get_or_init(|| {
        let dir = KEEP.get_or_init(|| tempfile::tempdir().unwrap());
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let ytdlp_src = dir.path().join("fake_ytdlp.rs");
        let ffmpeg_src = dir.path().join("fake_ffmpeg.rs");
        fs::write(&ytdlp_src, FAKE_YTDLP).unwrap();
        fs::write(&ffmpeg_src, FAKE_FFMPEG).unwrap();
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
        let yt_exe = bin.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" });
        let ff_exe = bin.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
        for (src, out) in [(&ytdlp_src, &yt_exe), (&ffmpeg_src, &ff_exe)] {
            let status = std::process::Command::new(&rustc)
                .args(["--edition", "2021", "-O", "-o"])
                .arg(out)
                .arg(src)
                .status()
                .expect("需要 rustc 编译假引擎");
            assert!(status.success(), "编译假引擎失败：{}", src.display());
        }
        VideoToolset {
            yt_dlp: yt_exe,
            ffmpeg: ff_exe,
        }
    })
}

const FAKE_YTDLP: &str = r#"
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let url = args.last().cloned().unwrap_or_default();
    if args.iter().any(|a| a == "-J") {
        if url.contains("drm") {
            println!("{{\"title\":\"drm clip\",\"formats\":[{{\"vcodec\":\"avc1\",\"ext\":\"mp4\",\"has_drm\":true,\"height\":720,\"filesize\":1000}}]}}");
            return;
        }
        if url.contains("vip") {
            println!("{{\"title\":\"vip clip\",\"availability\":\"subscriber_only\",\"formats\":[{{\"vcodec\":\"avc1\",\"acodec\":\"none\",\"ext\":\"mp4\",\"has_drm\":false,\"height\":720,\"filesize\":1000}}]}}");
            return;
        }
        println!("{{\"title\":\"fake clip\",\"duration\":10.0,\"thumbnail\":\"https://example.com/t.jpg\",\"webpage_url\":\"{url}\",\"extractor_key\":\"Generic\",\"is_live\":false,\"availability\":\"public\",\"width\":1280,\"height\":720,\"formats\":[{{\"vcodec\":\"avc1\",\"acodec\":\"none\",\"ext\":\"mp4\",\"width\":1280,\"height\":720,\"filesize\":60000,\"has_drm\":false}},{{\"vcodec\":\"none\",\"acodec\":\"mp4a\",\"ext\":\"m4a\",\"filesize\":4000}}]}}");
        return;
    }
    if url.contains("faildrm") {
        eprintln!("ERROR: This video is DRM protected");
        std::process::exit(1);
    }
    if url.contains("failnet") {
        eprintln!("ERROR: Unable to download video data: HTTP Error 503");
        std::process::exit(1);
    }
    let mut out: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-o" {
            out = iter.next().cloned();
        }
    }
    let Some(pattern) = out else {
        eprintln!("ERROR: missing -o");
        std::process::exit(2);
    };
    let path = pattern.replace("%(ext)s", "mp4");
    let data = if url.contains("av1bad") {
        b"AV1-BAD".to_vec()
    } else if url.contains("av1") {
        b"AV1".to_vec()
    } else {
        vec![7u8; 65536]
    };
    std::fs::write(&path, data).unwrap();
    // 模拟 yt-dlp 应用 --progress-template 后的真实输出：类型前缀被吞、哨兵保留。
    println!("FULLFOLD_PROG 32768 NA NA");
    println!("FULLFOLD_PROG 65536 65536 65536");
}
"#;

const FAKE_FFMPEG: &str = r#"
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut input: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-i" {
            input = iter.next().cloned();
        }
    }
    let Some(input) = input else { std::process::exit(2) };
    let data = std::fs::read(&input).unwrap_or_default();
    let av1 = data.starts_with(b"AV1");
    // 探测调用（`-hide_banner -i <file>`，没有 -y）按内容伪造真实 ffmpeg 的流信息。
    if !args.iter().any(|a| a == "-y") {
        if av1 {
            eprintln!("Input #0, matroska,webm, from '{}':", input);
            eprintln!("  Stream #0:0: Video: av1 (libdav1d), yuv420p, 640x360, 25 fps");
            eprintln!("  Stream #0:1: Audio: opus, 48000 Hz, stereo");
        } else {
            eprintln!("Input #0, mov,mp4,m4a,3gp,3g2,mj2, from '{}':", input);
            eprintln!("  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1280x720, 30 fps");
            eprintln!("  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706d), 48000 Hz, stereo");
        }
        eprintln!("At least one output file must be specified");
        std::process::exit(1);
    }
    let Some(output) = args.last() else { std::process::exit(2) };
    let transcode = args.iter().any(|a| a == "libx264");
    if transcode && data.starts_with(b"AV1-BAD") {
        // 模拟转码失败：产物仍是 AV1，必须被最终校验拦下。
        std::fs::write(output, b"AV1-BAD-TRANSCODE-FAILED").unwrap();
    } else if transcode {
        std::fs::write(output, b"H264-AAC-FIXED").unwrap();
    } else {
        std::fs::write(output, data).unwrap();
    }
}
"#;

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(data);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn video_download_upgrades_entry_to_playable() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let tools = fake_tools();

    let outcome = backend
        .save_video_clipping(&sample_request("https://example.com/watch/demo"))
        .unwrap();
    let id = outcome.id.clone();
    let files = item_files_dir(&backend, &id);

    let cancel = AtomicBool::new(false);
    let mut events: Vec<VideoDownloadEvent> = Vec::new();
    let options = VideoDownloadOptions::default();
    let summary = backend
        .download_video(&id, tools, &options, &cancel, &mut |event| {
            events.push(event)
        })
        .unwrap();

    assert!(!summary.already_ready);
    assert_eq!(summary.bytes, 65_536);
    assert_eq!(summary.sha256, sha256_hex(&vec![7u8; 65536]));
    assert_eq!(summary.duration_ms, 10_000, "下载时探测会补全时长");
    assert_eq!(summary.width, 1280);
    assert_eq!(summary.height, 720);

    // 播放文件在条目目录、内容与假引擎产出完全一致；临时目录与哨兵都清理干净。
    let video_path = files.join("original.mp4");
    assert_eq!(fs::read(&video_path).unwrap(), vec![7u8; 65536]);
    assert!(!files.join(".video-dl").exists(), "下载工作区必须清理");
    assert!(!files.join(".download.lock").exists(), "下载哨兵必须释放");

    // 事件流覆盖两个阶段与真实进度。
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Downloading))));
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Remuxing))));
    assert!(events.iter().any(|event| matches!(
        event,
        VideoDownloadEvent::Progress { downloaded: 65_536, total: Some(65_536) }
    )));

    // item.json 原地升级。
    let item = backend.item(&id).unwrap();
    assert_eq!(item.bytes, 65_536);
    assert_eq!(item.sha256, summary.sha256);
    assert_eq!(item.duration_ms, 10_000);
    assert_eq!(backend.original_path(&id).unwrap(), video_path);
    let state = backend.video_state(&id).unwrap();
    assert_eq!(state.file.as_deref(), Some(video_path.as_path()), "下载完成后可播放文件就位");

    // 列表摘要的 video_ready 翻转。
    let clips = Filter {
        scope: Some(ScopeFilter::Clips),
        ..Default::default()
    };
    let page = backend.query(&clips, Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].video_ready);
    let state = backend.video_state(&id).unwrap();
    assert!(state.ready);
    assert_eq!(state.bytes, 65_536);

    // 已可播放时再点下载：不重复下载。
    let again = backend
        .download_video(&id, tools, &options, &cancel, &mut |_| {})
        .unwrap();
    assert!(again.already_ready);
    assert_eq!(again.bytes, 65_536);

    // 重启后状态保持。
    drop(backend);
    let backend = Fullfold::open(&library).unwrap();
    let page = backend.query(&clips, Sort::AddedDesc, 0, 10).unwrap();
    assert!(page.items[0].video_ready);
    assert!(backend.video_state(&id).unwrap().ready);
}

#[test]
fn video_download_transcodes_av1_source_to_h264_aac() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let outcome = backend
        .save_video_clipping(&sample_request("https://example.com/av1/clip"))
        .unwrap();
    let cancel = AtomicBool::new(false);
    let mut events: Vec<VideoDownloadEvent> = Vec::new();
    let summary = backend
        .download_video(
            &outcome.id,
            tools,
            &VideoDownloadOptions::default(),
            &cancel,
            &mut |event| events.push(event),
        )
        .unwrap();
    assert!(!summary.already_ready);
    // 假 ffmpeg 的转码产物：校验通过后才会成为 original.mp4。
    let video_path = item_files_dir(&backend, &outcome.id).join("original.mp4");
    assert_eq!(fs::read(&video_path).unwrap(), b"H264-AAC-FIXED");
    assert!(backend.video_state(&outcome.id).unwrap().ready);
    assert!(events
        .iter()
        .any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Remuxing))));
}

#[test]
fn video_download_fails_and_stays_not_ready_when_transcode_is_non_compliant() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let outcome = backend
        .save_video_clipping(&sample_request("https://example.com/av1bad/clip"))
        .unwrap();
    let cancel = AtomicBool::new(false);
    let error = backend
        .download_video(
            &outcome.id,
            tools,
            &VideoDownloadOptions::default(),
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
    assert!(
        matches!(error, VideoError::Other(ref message) if message.contains("编码校验失败")),
        "转码后仍不合规必须明确失败：{error}"
    );
    let files = item_files_dir(&backend, &outcome.id);
    assert!(!files.join("original.mp4").exists(), "不得留下可播放文件");
    assert!(!backend.video_state(&outcome.id).unwrap().ready, "不得标记 ready");
    assert!(!files.join(".video-dl").exists(), "失败也要清理下载工作区");
}

#[test]
fn video_download_rejects_drm_and_vip_content() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let cancel = AtomicBool::new(false);

    let drm = backend
        .save_video_clipping(&sample_request("https://example.com/drm/clip"))
        .unwrap();
    let error = backend
        .download_video(&drm.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VideoError::DrmProtected(_)), "DRM 必须明确拒绝：{error}");

    let vip = backend
        .save_video_clipping(&sample_request("https://example.com/vip/clip"))
        .unwrap();
    let error = backend
        .download_video(&vip.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VideoError::LoginRequired(_)), "VIP 必须拒绝：{error}");

    // 被拒后条目保持秒存状态，可重试；不得留下播放文件。
    for id in [&drm.id, &vip.id] {
        assert!(!backend.video_state(id).unwrap().ready);
        assert!(!item_files_dir(&backend, id).join("original.mp4").exists());
    }

    // 网络类失败归为 Network，同样不落文件。
    let net = backend
        .save_video_clipping(&sample_request("https://example.com/failnet/clip"))
        .unwrap();
    let error = backend
        .download_video(&net.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VideoError::Network(_)), "网络失败分类：{error}");
}

#[test]
fn video_download_cancellation_leaves_card_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();

    let outcome = backend
        .save_video_clipping(&sample_request("https://example.com/cancel/clip"))
        .unwrap();
    let cancel = AtomicBool::new(true);
    let error = backend
        .download_video(&outcome.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VideoError::Cancelled), "取消必须返回 Cancelled：{error}");
    assert!(!backend.video_state(&outcome.id).unwrap().ready);
    assert!(!item_files_dir(&backend, &outcome.id).join("original.mp4").exists());

    // 取消后可重试成功（哨兵已释放）。
    cancel.store(false, Ordering::Relaxed);
    let summary = backend
        .download_video(&outcome.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap();
    assert!(!summary.already_ready);
}

#[test]
fn video_download_sentinel_blocks_concurrent_attempts() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let outcome = backend
        .save_video_clipping(&sample_request("https://example.com/lock/clip"))
        .unwrap();
    let files = item_files_dir(&backend, &outcome.id);
    fs::write(files.join(".download.lock"), b"").unwrap();

    let cancel = AtomicBool::new(false);
    let error = backend
        .download_video(&outcome.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VideoError::Other(_)), "并发下载须被哨兵挡住：{error}");
}

#[test]
fn bridge_video_json_contract_parses_and_roundtrips() {
    // 契约：POST /v1/capture/video 的 JSON {page_url, media_url?, title, poster?, platform, captured_at}
    let full = r#"{
        "page_url": "https://x.com/example/status/1",
        "media_url": "https://video.twimg.com/ext/x.mp4",
        "title": "NASA clip",
        "poster": "https://pbs.twimg.com/cover.jpg",
        "platform": "x",
        "captured_at": "2026-12-12T10:00:00Z"
    }"#;
    let request: VideoClippingRequest = serde_json::from_str(full).unwrap();
    assert_eq!(request.page_url, "https://x.com/example/status/1");
    assert_eq!(request.media_url.as_deref(), Some("https://video.twimg.com/ext/x.mp4"));
    assert_eq!(request.platform.as_deref(), Some("x"));

    // 可选项缺失也必须能解析；标题缺省为空串。
    let minimal = r#"{"page_url": "https://weibo.com/1/2"}"#;
    let request: VideoClippingRequest = serde_json::from_str(minimal).unwrap();
    assert_eq!(request.page_url, "https://weibo.com/1/2");
    assert!(request.media_url.is_none());
    assert!(request.poster.is_none());
    assert!(request.title.is_empty());

    // 序列化字段名与契约一致（蛇形、无嵌套）。
    let text = serde_json::to_string(&VideoClippingRequest {
        page_url: "https://x.com/u/status/9".into(),
        media_url: None,
        title: "t".into(),
        poster: None,
        platform: Some("x".into()),
        captured_at: None,
        duration_ms: None,
        expected_bytes: None,
        tags: Vec::new(),
        folders: Vec::new(),
    })
    .unwrap();
    assert!(text.contains("\"page_url\""));
    assert!(text.contains("\"platform\":\"x\""));
}

#[test]
fn article_video_keeps_markdown_and_upgrades_without_changing_article_identity() {
    use fullfold_core::{AttachedVideoPayload, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource};
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path()).unwrap();
    let mut payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource { url: "https://example.com/post".into(), title: "文章".into(), ..Default::default() },
        article: Some(CaptureArticle { markdown: "# 标题\n\n正文".into(), text: "正文".into(), ..Default::default() }),
        images: vec![CaptureImage { url: png_data_url(), role: "cover".into(), ..Default::default() }],
        video: Some(AttachedVideoPayload { page_url: "https://example.com/post".into(), media_url: Some("https://example.com/movie".into()), platform: Some("generic".into()), duration_ms: Some(12000), ..Default::default() }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = &report.items[0];
    let before = backend.item(id).unwrap();
    assert_eq!(before.kind, ItemKind::Article);
    assert!(before.cover.is_some());
    assert!(!backend.video_state(id).unwrap().ready);
    let doc = backend.article(id).unwrap();
    assert!(fs::read_to_string(&doc.markdown_path).unwrap().contains("正文"));
    let dir = doc.markdown_path.parent().unwrap().parent().unwrap();
    assert!(dir.join("video.json").is_file());
    let cancel = AtomicBool::new(false);
    backend.download_video(id, fake_tools(), &VideoDownloadOptions::default(), &cancel, &mut |_| {}).unwrap();
    let after = backend.item(id).unwrap();
    assert_eq!(after.kind, ItemKind::Article);
    assert_eq!(after.sha256, before.sha256);
    assert_eq!(after.bytes, before.bytes);
    assert_eq!(after.ext, "md");
    assert!(backend.video_state(id).unwrap().ready);
    payload.refresh = false;
    let duplicate = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(duplicate.duplicates, 1);
    assert!(backend.video_state(id).unwrap().ready);
    let page = backend.query(&Filter { scope: Some(ScopeFilter::Clips), ..Default::default() }, Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].video_ready);
}

/// 单请求固定应答的极简 HTTP 服务（只服务一个连接，便于 join）。
fn spawn_fixed_http(
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
) -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        if status == 200 {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        } else {
            let head = format!(
                "HTTP/1.1 {status} Denied\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
        }
        let _ = stream.flush();
    });
    (addr, handle)
}

#[test]
fn direct_media_link_downloads_without_ytdlp_and_reports_real_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    // 直链单文件不得依赖 yt-dlp：给一个不存在的路径当反向证明。
    let tools = VideoToolset {
        yt_dlp: tmp.path().join("missing-yt-dlp"),
        ffmpeg: fake_tools().ffmpeg.clone(),
    };
    // 合法容器前缀（EBML：WebM/MKV），加填充字节；首批字节校验会核对魔数。
    let mut media = vec![0x1A, 0x45, 0xDF, 0xA3];
    media.extend(std::iter::repeat_n(9u8, 24_576));
    let (addr, server) = spawn_fixed_http(200, "video/mp4", media.clone());
    let url = format!("{addr}/clip.mp4");

    let mut request = sample_request("https://github.com/example/repo");
    request.media_url = Some(url);
    request.platform = Some("generic".to_string());
    request.duration_ms = Some(8_000);
    let outcome = backend.save_video_clipping(&request).unwrap();
    let id = outcome.id.clone();

    let cancel = AtomicBool::new(false);
    let mut events: Vec<VideoDownloadEvent> = Vec::new();
    let summary = backend
        .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |event| {
            events.push(event)
        })
        .expect("直链下载不得要求 yt-dlp");
    server.join().unwrap();

    assert!(!summary.already_ready);
    assert_eq!(summary.bytes, media.len() as u64);
    assert_eq!(summary.duration_ms, 8_000, "直链路径沿用剪藏时抓到的时长");
    assert!(
        events.iter().any(|event| matches!(event, VideoDownloadEvent::Progress { downloaded, total }
            if *downloaded == media.len() as u64 && *total == Some(media.len() as u64))),
        "必须按真实响应字节汇报进度：{events:?}"
    );
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Downloading))));
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Remuxing))));

    let files = item_files_dir(&backend, &id);
    assert_eq!(fs::read(files.join("original.mp4")).unwrap(), media);
    assert!(!files.join(".video-dl").exists(), "下载工作区必须清理");
    let state = backend.video_state(&id).unwrap();
    assert!(state.ready);
    assert!(state.file.as_deref().is_some_and(|path| path.ends_with("files/original.mp4")));
}

#[test]
fn known_platform_direct_failure_falls_back_to_ytdlp() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let (addr, server) = spawn_fixed_http(403, "text/plain", Vec::new());
    let url = format!("{addr}/clip.mp4");

    let mut request = sample_request("https://x.com/alice/status/1876345801234567890");
    request.media_url = Some(url);
    request.platform = Some("x".to_string());
    let outcome = backend.save_video_clipping(&request).unwrap();
    let id = outcome.id.clone();

    let cancel = AtomicBool::new(false);
    let mut events: Vec<VideoDownloadEvent> = Vec::new();
    let summary = backend
        .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |event| {
            events.push(event)
        })
        .expect("已知平台直链失败必须回退 yt-dlp 继续下载");
    server.join().unwrap();

    // 假 yt-dlp 的固定产物：65536 字节；证明走的是回退链路而不是直链。
    assert_eq!(summary.bytes, 65_536);
    assert!(backend.video_state(&id).unwrap().ready);
    assert!(
        events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Remuxing))),
        "回退后同样要走封装校验：{events:?}"
    );
}

#[test]
fn direct_media_auth_failure_maps_to_login_required_and_stays_retryable() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let (addr, server) = spawn_fixed_http(403, "text/plain", Vec::new());
    let url = format!("{addr}/clip.mp4");

    let mut request = sample_request("https://example.com/need-login");
    request.media_url = Some(url);
    request.platform = Some("generic".to_string());
    let outcome = backend.save_video_clipping(&request).unwrap();
    let id = outcome.id.clone();

    let cancel = AtomicBool::new(false);
    let error = backend
        .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .expect_err("403 必须失败");
    server.join().unwrap();
    assert!(
        matches!(error, VideoError::LoginRequired(_)),
        "401/403 必须归类为需要登录：{error}"
    );

    // 失败后条目原地保留、可重试：没有播放文件、卡片不消失。
    assert!(!backend.video_state(&id).unwrap().ready);
}
