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

fn png_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    let pixels = [200u8, 50, 50, 255];
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&pixels, 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn png_data_url() -> String {
    format!("data:image/png;base64,{}", base64(&png_bytes()))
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
        private_url: None,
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
    if url.contains("faildrm") || url.contains("/drm/") {
        eprintln!("ERROR: This video is DRM protected");
        std::process::exit(1);
    }
    if url.contains("/vip/") {
        eprintln!("ERROR: Join this channel to get access to members-only content");
        std::process::exit(1);
    }
    if url.contains("failnet") {
        eprintln!("ERROR: Unable to download video data: HTTP Error 503");
        std::process::exit(1);
    }
    if url.contains("fail404") {
        eprintln!("ERROR: unable to download video data: HTTP Error 404: Not Found");
        std::process::exit(1);
    }
    if url.contains("fail410") {
        eprintln!("ERROR: unable to download video data: HTTP Error 410: Gone");
        std::process::exit(1);
    }
    if url.contains("failunsupported") {
        eprintln!("ERROR: Unsupported URL: https://example.com/unavailable");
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
    // 模拟 `--write-info-json`：一次冷启动拿齐元数据（真源优先于探测兜底）。
    let info_path = path.replace(".mp4", ".info.json");
    let info_json = "{\"duration\": 10.0, \"width\": 1280, \"height\": 720, \"filesize\": 65536}";
    std::fs::write(&info_path, info_json).unwrap();
    // 模拟 yt-dlp 应用 --progress-template 后的真实输出：类型前缀被吞、哨兵保留。
    println!("FULLFOLD_PROG 32768 NA NA 2048.0");
    println!("FULLFOLD_PROG 65536 65536 65536 3000.5");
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
            eprintln!("  Duration: 00:00:10.00, start: 0.000000, bitrate: 100 kb/s");
            eprintln!("  Stream #0:0: Video: av1 (libdav1d), yuv420p, 640x360, 25 fps");
            eprintln!("  Stream #0:1: Audio: opus, 48000 Hz, stereo");
        } else {
            eprintln!("Input #0, mov,mp4,m4a,3gp,3g2,mj2, from '{}':", input);
            eprintln!("  Duration: 00:00:10.00, start: 0.000000, bitrate: 1200 kb/s");
            eprintln!("  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1280x720, 30 fps");
            eprintln!("  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706d), 48000 Hz, stereo");
        }
        eprintln!("At least one output file must be specified");
        std::process::exit(1);
    }
    let Some(output) = args.last() else { std::process::exit(2) };
    let transcode = args.iter().any(|a| a == "libx264");
    if transcode && data.starts_with(b"AV1-BAD") {
        // 模拟转码失败：ffmpeg 非零退出，条目必须保持不可播放。
        eprintln!("ERROR: cannot transcode this stream");
        std::process::exit(1);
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
    // 旧版无 OS 租约的哨兵即使刚留下，也可立即回收并重新下载。
    fs::write(files.join(".download.lock"), b"").unwrap();
    fs::create_dir(files.join(".video-dl")).unwrap();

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
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Finalizing))));
    assert!(events.iter().any(|event| matches!(
        event,
        VideoDownloadEvent::Progress { downloaded: 65_536, total: Some(65_536), .. }
    )));

    // item.json 原地升级。
    let item = backend.item(&id).unwrap();
    assert_eq!(item.bytes, 65_536);
    assert_eq!(item.sha256, summary.sha256);
    assert_eq!(item.videos.len(), 1);
    assert_eq!(
        item.videos[0].content_sha256.as_deref(),
        Some(summary.sha256.as_str()),
        "下载完成必须写入完整内容身份 SHA-256"
    );
    assert_eq!(item.videos[0].content_bytes, Some(65_536));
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
        .any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Finalizing))));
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
        matches!(error, VideoError::Other(ref message) if message.contains("转码失败")),
        "转码失败必须明确报错：{error}"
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
fn video_download_lease_blocks_while_held_and_reclaims_immediately_after_exit() {
    use std::time::{Duration, SystemTime};

    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let tools = fake_tools();
    let outcome = backend
        .save_video_clipping(&sample_request("https://example.com/lock/clip"))
        .unwrap();
    let files = item_files_dir(&backend, &outcome.id);
    let sentinel = files.join(".download.lock");
    let token = format!("download_{:026}", 1);
    let workdir = fullfold_core::meta_dir(&library).join("cache/video-downloads")
        .join(&outcome.id).join(&token);
    fs::create_dir_all(&workdir).unwrap();
    let lease = fs::File::create_new(workdir.join("owner.lock")).unwrap();
    lease.lock().unwrap();
    fs::write(&sentinel, &token).unwrap();
    let marker = fs::File::options().write(true).open(&sentinel).unwrap();
    marker.set_modified(SystemTime::now() - Duration::from_secs(3 * 60 * 60)).unwrap();
    fs::write(workdir.join("dl.mp4.part"), b"owner partial").unwrap();

    let cancel = AtomicBool::new(false);
    let second = Fullfold::open(&library).unwrap();
    let error = second
        .download_video(&outcome.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, VideoError::Other(message) if message.contains("正在下载")));
    assert_eq!(second.cleanup_video_partials(&[outcome.id.clone()]), 0);
    assert_eq!(fs::read(workdir.join("dl.mp4.part")).unwrap(), b"owner partial");

    marker.set_modified(SystemTime::now()).unwrap();
    drop(marker);
    // 进程退出语义：OS 关闭租约句柄，磁盘上的哨兵和工作目录来不及清理。
    drop(lease);
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), token);
    assert!(workdir.exists());
    drop(second);
    drop(backend);

    let restarted = Fullfold::open(&library).unwrap();
    assert!(!sentinel.exists(), "维护打开应清理退出留下的哨兵");
    assert!(!workdir.exists(), "维护打开应回收无锁的缓存目录");
    let summary = restarted.download_video(
        &outcome.id, tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {},
    ).unwrap();
    assert!(!summary.already_ready);
    assert_eq!(fs::read(files.join("original.mp4")).unwrap(), vec![7u8; 65_536]);
    assert!(!sentinel.exists());
    assert!(fs::read_dir(&files).unwrap().all(|entry| {
        !entry.unwrap().file_name().to_string_lossy().starts_with(".video-dl")
    }));
}

#[test]
fn active_video_download_can_move_to_trash_without_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let other = Fullfold::open(&library).unwrap();
    let id = backend.save_video_clipping(&sample_request("https://example.com/lock/trash"))
        .unwrap().id;
    let files = item_files_dir(&backend, &id);
    let cache = fullfold_core::meta_dir(&library).join("cache/video-downloads").join(&id);
    let trash = fullfold_core::meta_dir(&library).join("trash").join(&id);
    let mut moved = false;
    let result = backend.download_video(
        &id,
        fake_tools(),
        &VideoDownloadOptions::default(),
        &AtomicBool::new(false),
        &mut |event| {
            if !moved && matches!(event, VideoDownloadEvent::Phase(VideoPhase::Finalizing)) {
                let token = fs::read_to_string(files.join(".download.lock")).unwrap();
                let workdir = cache.join(token);
                assert!(!workdir.starts_with(files.parent().unwrap()));
                let lease = fs::File::options().write(true).open(workdir.join("owner.lock")).unwrap();
                assert!(matches!(lease.try_lock(), Err(fs::TryLockError::WouldBlock)));
                other.clear_cache().unwrap();
                assert!(workdir.exists());
                other.trash(&[id.clone()]).unwrap();
                assert!(!files.exists());
                assert!(trash.join("item.json").exists());
                moved = true;
            }
        },
    );
    assert!(moved);
    assert!(matches!(result, Err(VideoError::Other(message)) if message.contains("条目已移走")));
    assert_eq!(other.counts().unwrap().trashed, 1);
    assert!(!trash.join("files/original.mp4").exists());
    assert!(!trash.join("files/.download.lock").exists());
    assert!(!cache.exists());
    other.restore(&[id.clone()]).unwrap();
    assert!(files.exists());
    assert_eq!(other.counts().unwrap().trashed, 0);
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
        private_url: None,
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
        video: Some(AttachedVideoPayload { page_url: "https://example.com/post".into(), media_url: None, platform: Some("generic".into()), duration_ms: Some(12000), ..Default::default() }),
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
    assert_eq!(
        after.videos[0].content_bytes,
        Some(65_536),
        "文章内嵌视频下载同样写入内容身份字节数"
    );
    assert!(
        after.videos[0]
            .content_sha256
            .as_deref()
            .is_some_and(|sha| sha.len() == 64),
        "文章内嵌视频下载同样流式计算完整 SHA-256"
    );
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

/// 多连接顺序应答的极简 HTTP 服务：按顺序返回 (状态码, 正文)，并统计请求数。
fn spawn_sequence_http(
    responses: Vec<(u16, Vec<u8>)>,
) -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read as _, Write as _};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let count_server = count.clone();
    let handle = std::thread::spawn(move || {
        for (status, body) in responses {
            let Ok((mut stream, _)) = listener.accept() else { return };
            count_server.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            if status == 200 {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            } else {
                let head = format!(
                    "HTTP/1.1 {status} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(head.as_bytes());
            }
            let _ = stream.flush();
        }
    });
    (addr, count, handle)
}

#[test]
fn direct_media_404_and_410_map_to_link_expired_without_auto_retry() {
    fullfold_core::video::allow_loopback_media_for_tests();
    for status in [404u16, 410u16] {
        let tmp = tempfile::tempdir().unwrap();
        let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
        // 没有 yt-dlp 兜底时，直链 404/410 的分类才会直接呈现给用户。
        let tools = VideoToolset {
            yt_dlp: tmp.path().join("missing-yt-dlp"),
            ffmpeg: fake_tools().ffmpeg.clone(),
        };
        let (addr, server) = spawn_fixed_http(status, "text/plain", Vec::new());
        let mut request = sample_request("https://example.com/post/expired");
        request.media_url = Some(format!("{addr}/expired.mp4"));
        request.platform = Some("generic".to_string());
        let outcome = backend.save_video_clipping(&request).unwrap();
        let id = outcome.id.clone();
        let files = item_files_dir(&backend, &id);

        let cancel = AtomicBool::new(false);
        let error = backend
            .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
            .expect_err("来源 404/410 必须失败");
        server.join().unwrap();
        assert!(
            matches!(error, VideoError::LinkExpired(_)),
            "{status} 必须归类为链接可能失效而不是通用不支持：{error}"
        );
        assert!(error.to_string().contains(&status.to_string()), "{error}");
        assert!(!backend.video_state(&id).unwrap().ready, "失败后不得 ready");
        assert!(!files.join("original.mp4").exists(), "失败后不得落盘视频");
        assert!(!files.join(".video-dl").exists(), "下载工作区必须清理");
    }
}

#[test]
fn direct_media_410_and_404_retry_recovers_after_explicit_retry() {
    fullfold_core::video::allow_loopback_media_for_tests();
    for status in [404u16, 410u16] {
        let tmp = tempfile::tempdir().unwrap();
        let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
        let tools = VideoToolset {
            yt_dlp: tmp.path().join("missing-yt-dlp"),
            ffmpeg: fake_tools().ffmpeg.clone(),
        };
        let mut media = vec![0x1A, 0x45, 0xDF, 0xA3];
        media.extend(std::iter::repeat_n(9u8, 24_576));
        let (addr, requests, server) =
            spawn_sequence_http(vec![(status, Vec::new()), (200, media.clone())]);
        let mut request = sample_request("https://example.com/post/retry");
        request.media_url = Some(format!("{addr}/retry.mp4"));
        request.platform = Some("generic".to_string());
        let outcome = backend.save_video_clipping(&request).unwrap();
        let id = outcome.id.clone();
        let files = item_files_dir(&backend, &id);

        let cancel = AtomicBool::new(false);
        let error = backend
            .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
            .expect_err("首次下载应失败");
        assert!(matches!(error, VideoError::LinkExpired(_)), "{error}");
        assert_eq!(requests.load(Ordering::SeqCst), 1, "链接失效不得自动重试");
        assert!(!backend.video_state(&id).unwrap().ready);
        assert!(!files.join("original.mp4").exists());

        // 用户显式点「重试」：上游恢复 200 → 成功落盘，状态恢复 ready。
        let summary = backend
            .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
            .expect("显式重试应恢复成功");
        server.join().unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2, "仅在显式重试时发起第二次请求");
        assert!(!summary.already_ready);
        assert_eq!(summary.bytes, media.len() as u64);
        assert_eq!(fs::read(files.join("original.mp4")).unwrap(), media);
        assert!(backend.video_state(&id).unwrap().ready, "重试成功后必须恢复可播放状态");
    }
}

#[test]
fn direct_media_401_stays_login_required() {
    fullfold_core::video::allow_loopback_media_for_tests();
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = VideoToolset {
        yt_dlp: tmp.path().join("missing-yt-dlp"),
        ffmpeg: fake_tools().ffmpeg.clone(),
    };
    let (addr, server) = spawn_fixed_http(401, "text/plain", Vec::new());
    let mut request = sample_request("https://example.com/post/login");
    request.media_url = Some(format!("{addr}/login.mp4"));
    request.platform = Some("generic".to_string());
    let outcome = backend.save_video_clipping(&request).unwrap();
    let id = outcome.id.clone();

    let cancel = AtomicBool::new(false);
    let error = backend
        .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .expect_err("401 必须失败");
    server.join().unwrap();
    assert!(
        matches!(error, VideoError::LoginRequired(_)),
        "401 仍需登录，不得误归类为链接失效：{error}"
    );
}

#[test]
fn fallback_ytdlp_404_410_map_to_link_expired_and_other_failures_keep_semantics() {
    fullfold_core::video::allow_loopback_media_for_tests();
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let tools = fake_tools();
    let cancel = AtomicBool::new(false);

    // 直链 404 但备用 yt-dlp 正常：原有回退成功路径保持不变。
    let (addr_ok, server_ok) = spawn_fixed_http(404, "text/plain", Vec::new());
    let mut ok_request = sample_request("https://example.com/post/fallback-ok");
    ok_request.media_url = Some(format!("{addr_ok}/gone.mp4"));
    ok_request.platform = Some("generic".to_string());
    let ok_id = backend.save_video_clipping(&ok_request).unwrap().id.clone();
    let summary = backend
        .download_video(&ok_id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .expect("直链失败仍应正常回退 yt-dlp 成功");
    server_ok.join().unwrap();
    assert_eq!(summary.bytes, 65_536);
    assert!(backend.video_state(&ok_id).unwrap().ready);

    // 备用 yt-dlp 明确报 404/410：同样归类为链接可能失效。
    for (status, marker) in [(404u16, "fail404"), (410u16, "fail410")] {
        let (addr, server) = spawn_fixed_http(status, "text/plain", Vec::new());
        let mut request = sample_request(&format!("https://example.com/{marker}"));
        request.media_url = Some(format!("{addr}/gone.mp4"));
        request.platform = Some("generic".to_string());
        let id = backend.save_video_clipping(&request).unwrap().id.clone();
        let error = backend
            .download_video(&id, &tools, &VideoDownloadOptions::default(), &cancel, &mut |_| {})
            .expect_err("来源 404/410 必须失败");
        server.join().unwrap();
        assert!(
            matches!(error, VideoError::LinkExpired(_)),
            "{marker} 应归类为链接可能失效：{error}"
        );
        assert!(!backend.video_state(&id).unwrap().ready);
    }

    // 通用 Unsupported 不得被误判为链接失效。
    let (addr, server) = spawn_fixed_http(404, "text/plain", Vec::new());
    let mut unsupported_req = sample_request("https://example.com/failunsupported");
    unsupported_req.media_url = Some(format!("{addr}/gone.mp4"));
    unsupported_req.platform = Some("generic".to_string());
    let unsupported_id = backend.save_video_clipping(&unsupported_req).unwrap().id.clone();
    let error = backend
        .download_video(
            &unsupported_id,
            &tools,
            &VideoDownloadOptions::default(),
            &cancel,
            &mut |_| {},
        )
        .expect_err("通用不支持必须失败");
    server.join().unwrap();
    assert!(
        matches!(error, VideoError::Unsupported(_)),
        "通用 Unsupported 不得被误判为链接失效：{error}"
    );
}

#[test]
fn direct_media_link_downloads_without_ytdlp_and_reports_real_bytes() {
    fullfold_core::video::allow_loopback_media_for_tests();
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
        events.iter().any(|event| matches!(event, VideoDownloadEvent::Progress { downloaded, total, .. }
            if *downloaded == media.len() as u64 && *total == Some(media.len() as u64))),
        "必须按真实响应字节汇报进度：{events:?}"
    );
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Downloading))));
    assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Finalizing))));

    let files = item_files_dir(&backend, &id);
    assert_eq!(fs::read(files.join("original.mp4")).unwrap(), media);
    assert!(!files.join(".video-dl").exists(), "下载工作区必须清理");
    let state = backend.video_state(&id).unwrap();
    assert!(state.ready);
    assert!(state.file.as_deref().is_some_and(|path| path.ends_with("files/original.mp4")));
}

#[test]
fn known_platform_direct_failure_falls_back_to_ytdlp() {
    fullfold_core::video::allow_loopback_media_for_tests();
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
        events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Finalizing))),
        "回退后同样要走封装校验：{events:?}"
    );
}

#[test]
fn direct_media_auth_failure_maps_to_login_required_and_stays_retryable() {
    fullfold_core::video::allow_loopback_media_for_tests();
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    // 没有 yt-dlp 兜底时，直链 403 的分类才会直接呈现给用户。
    let tools = VideoToolset {
        yt_dlp: tmp.path().join("missing-yt-dlp"),
        ffmpeg: fake_tools().ffmpeg.clone(),
    };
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


/// 工单 #78 §2：多视频文章入库——截帧与借道 images[] 的 http 封面分别落盘，
/// 正文 `<video data-ff-id>` 的 poster 改成相对路径，文章自己的封面不被覆盖。
#[test]
fn multi_video_article_persists_posters_and_rewrites_markdown() {
    use fullfold_core::{
        AttachedVideoPayload, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
        CaptureSource,
    };
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();

    // 第二个视频的封面由浏览器借道 images[] 抓取：只服务一个连接，
    // 若 core 二次下载会失败，从而证明复用了已抓到的字节。
    let (addr, server) = spawn_fixed_http(200, "image/png", png_bytes());
    let borrowed_poster = format!("{addr}/borrowed.png");
    // v2 的 <video poster> 用的正是借道 images[] 的同一个 URL：
    // 全文 contains 会误判成正文图片引用而残留 files/inline，必须按真 Markdown 图片语法判定。
    let markdown = format!(
        "# 多视频\n\n<video data-ff-id=\"v1\" src=\"https://example.com/a.mp4\" controls></video>\n\
<video data-ff-id=\"v2\" src=\"https://example.com/b.mp4\" poster=\"{borrowed_poster}\"></video>\n"
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://x.com/alice/status/1".into(),
            title: "多视频文章".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.clone(),
            text: "多视频".into(),
            ..Default::default()
        }),
        images: vec![
            // 文章自己的配图封面：绝不能被视频封面覆盖。
            CaptureImage {
                url: png_data_url(),
                role: "cover".into(),
                ..Default::default()
            },
            // 视频 2 的封面借道浏览器抓取（正文没有 ![]() 引用它）。
            CaptureImage {
                url: borrowed_poster.clone(),
                role: "poster".into(),
                ..Default::default()
            },
        ],
        videos: vec![
            AttachedVideoPayload {
                id: Some("v1".into()),
                page_url: "https://x.com/alice/status/2".into(),
                media_url: Some("https://video.twimg.com/a.mp4".into()),
                poster_data_base64: Some(png_data_url()),
                platform: Some("x".into()),
                duration_ms: Some(3_000),
                width: Some(720),
                height: Some(1280),
                ..Default::default()
            },
            AttachedVideoPayload {
                id: Some("v2".into()),
                page_url: "https://x.com/alice/status/3".into(),
                poster: Some(borrowed_poster.clone()),
                platform: Some("x".into()),
                is_gif: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    server.join().unwrap();
    let id = &report.items[0];
    let item = backend.item(id).unwrap();
    assert_eq!(item.videos.len(), 2, "两条视频都要落进 item.videos");
    assert_eq!(item.videos[0].id, "v1");
    assert_eq!(item.videos[1].id, "v2");
    assert_eq!(item.videos[0].poster.as_deref(), Some("files/videos/v1.png"));
    assert_eq!(item.videos[1].poster.as_deref(), Some("files/videos/v2.png"));
    assert_eq!(item.videos[0].duration_ms, 3_000);
    assert_eq!((item.videos[0].width, item.videos[0].height), (720, 1280));
    assert!(item.videos[1].is_gif);
    assert_eq!(item.platform.as_deref(), Some("x"));
    assert_eq!(item.duration_ms, 3_000, "兼容字段同步首条视频时长");

    // 普通 PNG 文章封面与正文共用按内容命名的文件，视频封面单独保存。
    let cover_bytes = png_bytes();
    let cover_name = format!("{}.png", &sha256_hex(&cover_bytes)[..8]);
    let cover_path = format!("files/inline/{cover_name}");
    assert_eq!(item.cover.as_deref(), Some(cover_path.as_str()));
    let markdown_path = backend.article(id).unwrap().markdown_path;
    let dir = markdown_path.parent().unwrap();
    assert_eq!(
        fs::read(dir.join("inline").join(&cover_name)).unwrap(),
        cover_bytes,
    );
    assert!(dir.join("videos/v1.png").is_file());
    assert!(dir.join("videos/v2.png").is_file());
    let inline_names: Vec<_> = fs::read_dir(dir.join("inline"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        inline_names,
        vec![std::ffi::OsString::from(cover_name)],
        "正文资源目录应只存文章封面，不能残留视频海报"
    );

    let content = fs::read_to_string(&markdown_path).unwrap();
    assert!(content.contains("poster=\"files/videos/v1.png\""), "{content}");
    assert!(content.contains("poster=\"files/videos/v2.png\""), "{content}");
    assert!(!content.contains(&borrowed_poster), "远程封面必须被替换：{content}");
    assert!(content.contains("data-ff-id=\"v1\""), "标签结构必须保留：{content}");
    assert!(backend.video_state(id).unwrap().ready == false);
}

/// 工单 #78 §2：旧条目零迁移——没有 `videos` 数组时自动合成 `v0`。
#[test]
fn legacy_items_synthesize_v0_effective_videos() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let outcome = backend
        .save_video_clipping(&sample_request("https://x.com/example/status/legacy"))
        .unwrap();
    let id = outcome.id.clone();
    let dir = item_files_dir(&backend, &id).parent().unwrap().to_path_buf();

    // 模拟旧版 item.json：删掉 videos 数组（旧版本没有该字段）。
    let item_path = dir.join("item.json");
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&item_path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("videos");
    fs::write(&item_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();

    let item = backend.item(&id).unwrap();
    assert!(item.videos.is_empty(), "磁盘上确实没有 videos");
    let videos = item.effective_videos();
    assert_eq!(videos.len(), 1);
    assert_eq!(videos[0].id, "v0", "旧条目自动合成 v0");
    assert_eq!(videos[0].page_url, "https://x.com/example/status/legacy");
    assert_eq!(videos[0].platform, "x");
    assert_eq!(videos[0].poster.as_deref(), Some("files/poster.png"));
    assert_eq!(videos[0].duration_ms, 12_500);
    assert!(backend.video_state(&id).unwrap().ready == false);

    // 下载仍沿用 files/original.mp4 兼容槽，并回填单槽字段。
    let cancel = AtomicBool::new(false);
    backend
        .download_video(&id, fake_tools(), &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap();
    let files = item_files_dir(&backend, &id);
    assert!(files.join("original.mp4").is_file(), "旧条目继续用兼容槽");
    assert!(!files.join("videos/v0.mp4").exists());
    let item = backend.item(&id).unwrap();
    assert_eq!(item.video_file.as_deref(), Some("files/original.mp4"));
    assert_eq!(item.duration_ms, 10_000);

    // 旧文章（带 video.json、无 videos 数组）同样合成 v0。
    use fullfold_core::{
        AttachedVideoPayload, CaptureArticle, CaptureKind, CapturePayload, CaptureSource,
    };
    let article = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/legacy-article".into(),
            title: "旧带视频文章".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 旧文章\n\n正文".into(),
            text: "正文".into(),
            ..Default::default()
        }),
        video: Some(AttachedVideoPayload {
            page_url: "https://example.com/legacy-article".into(),
            platform: Some("generic".into()),
            duration_ms: Some(9_000),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&article, &mut |_| {}).unwrap();
    let article_id = report.items[0].clone();
    let article_dir = backend
        .article(&article_id)
        .unwrap()
        .markdown_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(article_dir.join("video.json").is_file());
    let article_json = article_dir.join("item.json");
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&article_json).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("videos");
    fs::write(&article_json, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let old_article = backend.item(&article_id).unwrap();
    assert!(old_article.videos.is_empty());
    let videos = old_article.effective_videos();
    assert_eq!(videos.len(), 1);
    assert_eq!(videos[0].id, "v0");
    assert_eq!(videos[0].page_url, "https://example.com/legacy-article");
    assert_eq!(videos[0].duration_ms, 9_000);
}


/// 带标准 `ftyp` 魔数的 MP4 假字节（直链首批字节校验用）。
fn mp4_body(tag: u8) -> Vec<u8> {
    let mut body = vec![0u8, 0, 0, 24];
    body.extend_from_slice(b"ftypisom");
    body.extend(std::iter::repeat_n(tag, 4096));
    body
}

/// 工单复核对 B3：多视频条目下载 v2 只能用 v2 自己的 media_url，
/// 且绝不能覆盖顶层单槽（item.video_file / item.duration_ms）。
#[test]
fn multi_video_download_v2_uses_own_media_and_keeps_top_slot() {
    fullfold_core::video::allow_loopback_media_for_tests();
    use fullfold_core::{
        AttachedVideoPayload, CaptureArticle, CaptureKind, CapturePayload, CaptureSource,
    };
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let (addr1, server1) = spawn_fixed_http(200, "video/mp4", mp4_body(b'1'));
    let (addr2, server2) = spawn_fixed_http(200, "video/mp4", mp4_body(b'2'));
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/post".into(),
            title: "多视频".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "<video data-ff-id=\"v1\"></video>\n<video data-ff-id=\"v2\"></video>".into(),
            text: "多视频".into(),
            ..Default::default()
        }),
        videos: vec![
            AttachedVideoPayload {
                id: Some("v1".into()),
                page_url: "https://example.com/post".into(),
                media_url: Some(format!("{addr1}/v1.mp4")),
                platform: Some("generic".into()),
                ..Default::default()
            },
            AttachedVideoPayload {
                id: Some("v2".into()),
                page_url: "https://example.com/post".into(),
                media_url: Some(format!("{addr2}/v2.mp4")),
                platform: Some("generic".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let before = backend.item(&id).unwrap();
    assert!(before.video_file.is_none());
    assert_eq!(before.duration_ms, 0);
    let item_dir = backend
        .article(&id)
        .unwrap()
        .markdown_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(
        json["media_url"].as_str(),
        Some(format!("{addr1}/v1.mp4").as_str()),
        "捕获时顶层 media_url 来自 v1，正是旧实现会串给 v2 的坑"
    );

    let tools = VideoToolset {
        yt_dlp: tmp.path().join("missing-yt-dlp"),
        ffmpeg: fake_tools().ffmpeg.clone(),
    };
    let cancel = AtomicBool::new(false);
    let summary = backend
        .download_video_at(
            &id,
            "v2",
            &tools,
            &VideoDownloadOptions::default(),
            &cancel,
            &mut |_| {},
        )
        .expect("v2 必须用自身直链下载成功");
    assert_eq!(summary.video_id, "v2");
    server2.join().unwrap();
    // 唤醒未用到的 v1 server，避免测试线程悬挂。
    let _ = std::net::TcpStream::connect(addr1.trim_start_matches("http://"));
    server1.join().unwrap();

    let files = item_files_dir(&backend, &id);
    assert_eq!(
        fs::read(files.join("videos/v2.mp4")).unwrap(),
        mp4_body(b'2'),
        "v2 必须来自它自己的 media_url，绝不能回退顶层（v1 的）直链"
    );
    assert!(!files.join("videos/v1.mp4").exists(), "不得顺带下载 v1");
    let after = backend.item(&id).unwrap();
    assert!(after.video_file.is_none(), "多视频条目不得覆盖顶层 video_file");
    assert_eq!(after.duration_ms, 0, "多视频条目不得覆盖顶层时长");
    assert_eq!(after.videos[1].file.as_deref(), Some("files/videos/v2.mp4"));
    assert_eq!(after.videos[1].bytes, mp4_body(b'2').len() as u64);
    assert!(after.videos[0].file.is_none());
    assert!(backend.video_state(&id).unwrap().ready);
}

/// 工单复核对 B5：强制重抓必须保留已下载视频与本地封面，并写回 content.md；
/// 刷新后正文引用的实际封面文件也要进 inline_images 尺寸表。
#[test]
fn refresh_keeps_downloaded_videos_and_local_posters() {
    use fullfold_core::{
        AttachedVideoPayload, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
        CaptureSource,
    };
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let cover = png_data_url();
    let first = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/post".into(),
            title: "多视频刷新".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: format!("![封面]({cover})\n\n<video data-ff-id=\"v1\"></video>"),
            text: "多视频刷新".into(),
            ..Default::default()
        }),
        images: vec![CaptureImage {
            url: cover.clone(),
            role: "cover".into(),
            ..Default::default()
        }],
        videos: vec![AttachedVideoPayload {
            id: Some("v1".into()),
            source_key: Some("generic:https://example.com/video-v1.mp4".into()),
            page_url: "https://example.com/post".into(),
            poster_data_base64: Some(png_data_url()),
            platform: Some("generic".into()),
            duration_ms: Some(3_000),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = backend.save_capture(&first, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let cancel = AtomicBool::new(false);
    backend
        .download_video(&id, fake_tools(), &VideoDownloadOptions::default(), &cancel, &mut |_| {})
        .unwrap();
    let downloaded = backend.item(&id).unwrap();
    assert_eq!(
        downloaded.videos[0].file.as_deref(),
        Some("files/videos/v1.mp4")
    );
    assert_eq!(
        downloaded.videos[0].poster.as_deref(),
        Some("files/videos/v1.png")
    );

    // 强制重抓：载荷刻意不带任何 poster（模拟本次抓取失败），只能靠已有本地封面。
    let mut refresh = first;
    refresh.refresh = true;
    refresh.article = Some(CaptureArticle {
        markdown: format!("![封面]({cover})\n\n<video data-ff-id=\"v1\" src=\"https://example.com/a.mp4\"></video>"),
        text: "多视频刷新".into(),
        ..Default::default()
    });
    refresh.videos[0].poster_data_base64 = None;
    refresh.videos[0].media_url = None;
    let refreshed = backend.save_capture(&refresh, &mut |_| {}).unwrap();
    assert_eq!(refreshed.duplicates, 1);

    let item = backend.item(&id).unwrap();
    assert_eq!(
        item.videos[0].file.as_deref(),
        Some("files/videos/v1.mp4"),
        "强制重抓不能丢掉已下载的播放文件"
    );
    assert_eq!(
        item.videos[0].poster.as_deref(),
        Some("files/videos/v1.png"),
        "本次没抓到封面时必须保留旧本地封面"
    );
    let dir = backend
        .article(&id)
        .unwrap()
        .markdown_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let content = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(
        content.contains("poster=\"files/videos/v1.png\""),
        "content.md 必须写回合并后的本地 poster：{content}"
    );
    assert!(dir.join("files/videos/v1.mp4").is_file());
    let cover_path = item.cover.as_deref().expect("刷新后应保留文章封面");
    assert_eq!(downloaded.cover.as_deref(), Some(cover_path));
    assert_eq!(fs::read(dir.join(cover_path)).unwrap(), png_bytes());
    assert!(content.contains(&format!("![封面]({cover_path})")), "{content}");
    assert!(
        item.inline_images
            .iter()
            .any(|image| image.path == cover_path && (image.width, image.height) == (1, 1)),
        "实际封面路径和尺寸必须进 inline_images：{:?}",
        item.inline_images
    );
}


/// 重抓按稳定来源身份而不是 v1/v2 出场顺序继承文件、封面与视频笔记；
/// 认不出的新视频分配新 ID，未匹配的旧视频保留为旧版资源。
#[test]
fn recapture_matches_videos_by_source_identity_and_keeps_legacy_videos() {
    fullfold_core::video::allow_loopback_media_for_tests();
    use fullfold_core::{
        AttachedVideoPayload, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Patch,
        VideoNote,
    };
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let (addr_a, server_a) = spawn_fixed_http(200, "video/mp4", mp4_body(b'A'));
    let (addr_b, server_b) = spawn_fixed_http(200, "video/mp4", mp4_body(b'B'));
    let url_a = format!("{addr_a}/a.mp4");
    let url_b = format!("{addr_b}/b.mp4");
    let key_a = "x:https://video.example/a.mp4";
    let key_b = "x:https://video.example/b.mp4";
    let payload = |refresh: bool, swapped: bool, with_posters: bool| CapturePayload {
        refresh,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/reorder".into(),
            title: "视频换序".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "<video data-ff-id=\"v1\"></video>\n\n<video data-ff-id=\"v2\"></video>"
                .into(),
            text: "视频换序".into(),
            ..Default::default()
        }),
        videos: if swapped {
            vec![
                // 位置互换后扩展仍按新顺序写 v1/v2：B 在前、A 在后。
                AttachedVideoPayload {
                    id: Some("v1".into()),
                    source_key: Some(key_b.into()),
                    page_url: "https://example.com/reorder".into(),
                    media_url: Some(url_b.clone()),
                    poster_data_base64: with_posters.then(png_data_url),
                    platform: Some("x".into()),
                    duration_ms: Some(2_000),
                    ..Default::default()
                },
                AttachedVideoPayload {
                    id: Some("v2".into()),
                    source_key: Some(key_a.into()),
                    page_url: "https://example.com/reorder".into(),
                    media_url: Some(url_a.clone()),
                    poster_data_base64: with_posters.then(png_data_url),
                    platform: Some("x".into()),
                    duration_ms: Some(1_000),
                    ..Default::default()
                },
            ]
        } else {
            vec![
                AttachedVideoPayload {
                    id: Some("v1".into()),
                    source_key: Some(key_a.into()),
                    page_url: "https://example.com/reorder".into(),
                    media_url: Some(url_a.clone()),
                    poster_data_base64: with_posters.then(png_data_url),
                    platform: Some("x".into()),
                    duration_ms: Some(1_000),
                    ..Default::default()
                },
                AttachedVideoPayload {
                    id: Some("v2".into()),
                    source_key: Some(key_b.into()),
                    page_url: "https://example.com/reorder".into(),
                    media_url: Some(url_b.clone()),
                    poster_data_base64: with_posters.then(png_data_url),
                    platform: Some("x".into()),
                    duration_ms: Some(2_000),
                    ..Default::default()
                },
            ]
        },
        ..Default::default()
    };
    let first = backend.save_capture(&payload(false, false, true), &mut |_| {}).unwrap();
    let id = first.items[0].clone();
    let cancel = AtomicBool::new(false);
    for vid in ["v1", "v2"] {
        backend
            .download_video_at(
                &id,
                vid,
                &fake_tools(),
                &VideoDownloadOptions::default(),
                &cancel,
                &mut |_| {},
            )
            .unwrap();
    }
    server_a.join().unwrap();
    server_b.join().unwrap();
    backend
        .patch(
            &id,
            &Patch {
                video_notes: Some(vec![
                    VideoNote {
                        id: "mn_a".into(),
                        video_id: "v1".into(),
                        at_ms: 100,
                        text: "视频 A 笔记".into(),
                        created_at: 1,
                        updated_at: 0,
                    },
                    VideoNote {
                        id: "mn_b".into(),
                        video_id: "v2".into(),
                        at_ms: 200,
                        text: "视频 B 笔记".into(),
                        created_at: 2,
                        updated_at: 0,
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    // 刷新时位置互换：payload 按新顺序仍写 v1=B、v2=A。
    let swapped = backend
        .save_capture(&payload(true, true, false), &mut |_| {})
        .unwrap();
    assert_eq!(swapped.duplicates, 1);
    let item = backend.item(&id).unwrap();
    assert_eq!(item.videos.len(), 2);
    let video_a = item
        .videos
        .iter()
        .find(|video| video.source_key.as_deref() == Some(key_a))
        .expect("视频 A 必须保留");
    let video_b = item
        .videos
        .iter()
        .find(|video| video.source_key.as_deref() == Some(key_b))
        .expect("视频 B 必须保留");
    assert_eq!(video_a.id, "v1", "匹配到的旧视频沿用原 ID");
    assert_eq!(video_b.id, "v2");
    assert_eq!(video_a.file.as_deref(), Some("files/videos/v1.mp4"));
    assert_eq!(video_b.file.as_deref(), Some("files/videos/v2.mp4"));
    assert_eq!(video_a.poster.as_deref(), Some("files/videos/v1.png"));
    assert_eq!(video_b.poster.as_deref(), Some("files/videos/v2.png"));
    let files = item_files_dir(&backend, &id);
    assert_eq!(fs::read(files.join("videos/v1.mp4")).unwrap(), mp4_body(b'A'));
    assert_eq!(fs::read(files.join("videos/v2.mp4")).unwrap(), mp4_body(b'B'));
    let content = fs::read_to_string(files.join("content.md")).unwrap();
    let pos_b = content.find("data-ff-id=\"v2\"").expect("B 现在排第一，正文标签应改成 v2");
    let pos_a = content.find("data-ff-id=\"v1\"").expect("A 现在排第二，正文标签应改成 v1");
    assert!(pos_b < pos_a, "标签顺序必须随新正文顺序：{content}");
    assert_eq!(
        item.video_notes
            .iter()
            .find(|note| note.video_id == "v1")
            .map(|note| note.text.as_str()),
        Some("视频 A 笔记"),
        "视频笔记必须仍跟原视频 ID"
    );
    assert_eq!(
        item.video_notes
            .iter()
            .find(|note| note.video_id == "v2")
            .map(|note| note.text.as_str()),
        Some("视频 B 笔记")
    );

    // 页面换成认不出的新视频 C：不得复用 A 的槽位资源，A/B 保留为旧版资源。
    let mut new_payload = payload(true, false, false);
    new_payload.article = Some(CaptureArticle {
        markdown: "<video data-ff-id=\"v1\"></video>".into(),
        text: "只剩新视频".into(),
        ..Default::default()
    });
    new_payload.videos = vec![AttachedVideoPayload {
        id: Some("v1".into()),
        source_key: Some("x:https://video.example/c.mp4".into()),
        page_url: "https://example.com/reorder".into(),
        media_url: Some("https://video.example/c.mp4".into()),
        platform: Some("x".into()),
        ..Default::default()
    }];
    let refreshed = backend.save_capture(&new_payload, &mut |_| {}).unwrap();
    assert_eq!(refreshed.duplicates, 1);
    let item = backend.item(&id).unwrap();
    assert_eq!(item.videos.len(), 3, "未匹配的旧视频必须保留：{:?}", item.videos);
    let new_video = item
        .videos
        .iter()
        .find(|video| video.source_key.as_deref() == Some("x:https://video.example/c.mp4"))
        .expect("新视频 C 必须存在");
    assert_ne!(new_video.id, "v1");
    assert_ne!(new_video.id, "v2");
    assert!(new_video.file.is_none(), "新视频不得继承旧文件的播放路径");
    assert!(new_video.poster.is_none(), "新视频不得继承旧视频封面");
    let old_a = item
        .videos
        .iter()
        .find(|video| video.source_key.as_deref() == Some(key_a))
        .unwrap();
    let old_b = item
        .videos
        .iter()
        .find(|video| video.source_key.as_deref() == Some(key_b))
        .unwrap();
    assert_eq!((old_a.id.as_str(), old_a.file.as_deref()), ("v1", Some("files/videos/v1.mp4")));
    assert_eq!((old_b.id.as_str(), old_b.file.as_deref()), ("v2", Some("files/videos/v2.mp4")));
    assert_eq!(fs::read(files.join("videos/v1.mp4")).unwrap(), mp4_body(b'A'));
    assert_eq!(fs::read(files.join("videos/v2.mp4")).unwrap(), mp4_body(b'B'));
    let content = fs::read_to_string(files.join("content.md")).unwrap();
    assert!(
        content.contains(&format!("data-ff-id=\"{}\"", new_video.id)),
        "新正文标签必须改成分配的新 ID：{content}"
    );
    assert!(!content.contains("data-ff-id=\"v1\">"), "{content}");
    assert!(item.video_notes.iter().any(|n| n.video_id == "v1" && n.text == "视频 A 笔记"));
    assert!(item.video_notes.iter().any(|n| n.video_id == "v2" && n.text == "视频 B 笔记"));
}

/// 视频封面派生到列表封面使用内容寻址文件：换封面后引用、尺寸、配色与字节一起更新。
#[test]
fn refresh_replaces_derived_video_cover_with_new_content_and_dimensions() {
    use fullfold_core::{
        AttachedVideoPayload, CaptureArticle, CaptureKind, CapturePayload, CaptureSource,
    };
    fn colored_png(width: u32, height: u32, rgba: [u8; 4]) -> String {
        let mut bytes = Vec::new();
        let pixels: Vec<u8> = (0..(width * height)).flat_map(|_| rgba).collect();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .unwrap();
        format!("data:image/png;base64,{}", base64(&bytes))
    }
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let make_payload = |refresh: bool, poster: String| CapturePayload {
        refresh,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/only-video".into(),
            title: "纯视频文章".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "<video data-ff-id=\"v1\"></video>".into(),
            text: "正文".into(),
            ..Default::default()
        }),
        videos: vec![AttachedVideoPayload {
            id: Some("v1".into()),
            source_key: Some("x:https://video.example/only.mp4".into()),
            page_url: "https://example.com/only-video".into(),
            poster_data_base64: Some(poster),
            platform: Some("x".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let first_poster = colored_png(2, 1, [220, 30, 30, 255]);
    let saved = backend
        .save_capture(&make_payload(false, first_poster), &mut |_| {})
        .unwrap();
    let id = saved.items[0].clone();
    let before = backend.item(&id).unwrap();
    let before_cover = before.cover.clone().expect("应生成派生封面");
    let files = item_files_dir(&backend, &id);
    let item_root = files.parent().unwrap().to_path_buf();
    let before_bytes = fs::read(item_root.join(&before_cover)).unwrap();
    assert_eq!((before.width, before.height), (2, 1));
    assert!(before_cover.starts_with("files/cover-"), "{before_cover}");

    let second_poster = colored_png(3, 2, [20, 90, 230, 255]);
    let refreshed = backend
        .save_capture(&make_payload(true, second_poster), &mut |_| {})
        .unwrap();
    assert_eq!(refreshed.duplicates, 1);
    let after = backend.item(&id).unwrap();
    let after_cover = after.cover.clone().expect("仍应有派生封面");
    assert_ne!(after_cover, before_cover, "新封面必须使用新的内容寻址派生文件");
    assert_eq!((after.width, after.height), (3, 2), "尺寸必须对应新封面");
    let after_bytes = fs::read(item_root.join(&after_cover)).unwrap();
    assert_ne!(after_bytes, before_bytes, "派生封面字节必须更新");
    let decoded = image::load_from_memory(&after_bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (3, 2));
    assert!(!item_root.join(&before_cover).exists(), "旧派生封面应随替换清理");
    let content = fs::read_to_string(files.join("content.md")).unwrap();
    assert!(content.contains("data-ff-id=\"v1\""));
    assert!(files.join("videos/v1.png").is_file());
}
