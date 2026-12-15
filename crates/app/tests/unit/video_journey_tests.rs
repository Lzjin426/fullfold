//! 视频全旅程体验与交互细节打磨单元测试：
//! - 右下角 38px 安静进度小球状态机（排队 / 进度 / 失败 / 完成变勾停留淡出 / 悬停暂停 / 跨页提示 / 关闭拦截）；
//! - 16:9 / 9:16 竖屏 / 21:9 超宽全比例零黑边几何（正文原位 / 放大灯箱 / 独立悬浮窗）；
//! - 多视频单例互斥与续播秒数隔离；
//! - 定制 HTML5 播放器与全量 IPC 协议（音量/静音/倍速记忆、灯箱、悬浮窗、右键菜单）。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use web_time::Instant;

use crate::platform::webview::{
    VideoIpcEvent, VideoPage, VideoPlayerMode, VideoPlayerOptions, parse_video_ipc_message,
};
use crate::state::video::VideoState;
use crate::ui::video::geometry::{
    aspect_label, effective_aspect_ratio, inline_video_box, lightbox_video_box, pip_video_box,
    probe_poster_dimensions,
};
use crate::ui::video::orb_state::{
    COMPLETE_TOAST_TTL_MS, DownloadOrbState, DownloadOrbTaskStatus, ORB_DONE_FADE_MS,
    ORB_DONE_HOLD_MS, ORB_LEAVE_DEBOUNCE_MS, OrbVisualPhase,
};

#[::core::prelude::v1::test]
fn download_orb_tracks_queue_progress_completion_fade_and_cross_page_toast() {
    let mut orb = DownloadOrbState::default();
    let t0 = Instant::now();
    assert_eq!(orb.visual_phase(t0), OrbVisualPhase::Hidden);

    orb.start_task(
        "cap_1".into(),
        "v1".into(),
        "极简桌面动效实录.mp4".into(),
        true,
        Some(1000),
        t0,
    );
    orb.start_task(
        "cap_2".into(),
        "v1".into(),
        "触控板手势录屏.mp4".into(),
        true,
        Some(1000),
        t0,
    );
    assert_eq!(orb.active_count(), 2);

    orb.update_progress(
        "cap_1",
        "v1",
        "download",
        600,
        Some(1000),
        Some(6_000_000),
        t0 + Duration::from_millis(200),
    );
    orb.update_progress(
        "cap_2",
        "v1",
        "download",
        400,
        Some(1000),
        Some(4_000_000),
        t0 + Duration::from_millis(200),
    );
    assert_eq!(
        orb.visual_phase(t0 + Duration::from_millis(200)),
        OrbVisualPhase::Active {
            avg_percent: 50,
            done_count: 0,
            total_count: 2,
        }
    );

    // 第一条跨页完成：触发右上角素雅轻提示，但小球仍处于活跃态（1/2）。
    let t1 = t0 + Duration::from_secs(1);
    orb.mark_done("cap_1", "v1", "v1", 1000, true, t1);
    assert!(orb.complete_toast.is_some());
    assert_eq!(
        orb.visual_phase(t1),
        OrbVisualPhase::Active {
            avg_percent: 70,
            done_count: 1,
            total_count: 2,
        }
    );

    // 悬停轻提示期间不自动过期，离开后按剩余时长过期。
    let t_hover = t1 + Duration::from_millis(1000);
    orb.complete_toast
        .as_mut()
        .unwrap()
        .set_hovered(true, t_hover);
    assert!(!orb.complete_toast.as_ref().unwrap().is_expired(t_hover + Duration::from_secs(10)));
    orb.complete_toast
        .as_mut()
        .unwrap()
        .set_hovered(false, t_hover + Duration::from_secs(10));
    assert!(
        orb.complete_toast
            .as_ref()
            .unwrap()
            .is_expired(t_hover + Duration::from_secs(10) + Duration::from_millis(COMPLETE_TOAST_TTL_MS))
    );

    // 第二条完成：进入 AllDone（静静变勾停留 3.2s），悬停时暂停淡出，离开后淡出并自动清场。
    let t2 = t1 + Duration::from_secs(1);
    orb.mark_done("cap_2", "v1", "v1", 1000, false, t2);
    assert_eq!(
        orb.visual_phase(t2),
        OrbVisualPhase::AllDone {
            total_count: 2,
            alpha: 1.0,
        }
    );

    // 悬停展开浮卡：即使超过 3.2s 也不淡出。
    orb.set_hovered(true, t2 + Duration::from_secs(1));
    assert!(orb.popover_open());
    assert!(orb.tick(t2 + Duration::from_secs(10)));
    assert_eq!(orb.tasks.len(), 2);

    // 鼠标离开经过 160ms 防抖后收起并重新开始 3.2s 停留 + 240ms 淡出。
    let t_leave = t2 + Duration::from_secs(11);
    orb.set_hovered(false, t_leave);
    assert!(orb.popover_open(), "160ms 防抖期内浮卡保持打开");
    let t_after_debounce = t_leave + Duration::from_millis(ORB_LEAVE_DEBOUNCE_MS + 10);
    assert!(orb.tick(t_after_debounce));
    assert!(!orb.popover_open());

    let t_mid_fade =
        t_after_debounce + Duration::from_millis(ORB_DONE_HOLD_MS + ORB_DONE_FADE_MS / 2);
    match orb.visual_phase(t_mid_fade) {
        OrbVisualPhase::AllDone { alpha, .. } => {
            assert!(alpha > 0.1 && alpha < 0.9, "淡出中途 alpha={alpha}");
        }
        other => panic!("expected AllDone mid-fade, got {other:?}"),
    }

    let t_end = t_after_debounce + Duration::from_millis(ORB_DONE_HOLD_MS + ORB_DONE_FADE_MS + 50);
    orb.tick(t_end);
    assert_eq!(orb.visual_phase(t_end), OrbVisualPhase::Hidden);
    assert!(orb.tasks.is_empty());
}

#[::core::prelude::v1::test]
fn download_orb_error_state_persists_for_retry_and_close_guard_cancels_all() {
    let mut state = VideoState::default();
    let now = Instant::now();
    let c1 = Arc::new(AtomicBool::new(false));
    let c2 = Arc::new(AtomicBool::new(false));
    state.downloads.insert(
        ("cap_a".into(), "v1".into()),
        crate::VideoDlUi {
            cancel: c1.clone(),
            downloaded: 200,
            total: Some(1000),
            speed_bps: Some(500),
            phase: "download",
            cancelling: false,
            auto_play: true,
        },
    );
    state.downloads.insert(
        ("cap_b".into(), "v2".into()),
        crate::VideoDlUi {
            cancel: c2.clone(),
            downloaded: 100,
            total: Some(1000),
            speed_bps: Some(300),
            phase: "download",
            cancelling: false,
            auto_play: false,
        },
    );
    state.orb.start_task("cap_a".into(), "v1".into(), "A".into(), true, Some(1000), now);
    state.orb.start_task("cap_b".into(), "v2".into(), "B".into(), false, Some(1000), now);
    assert!(state.has_active_downloads());
    assert_eq!(state.active_download_count(), 2);

    // 模拟中断并退出：取消全部在飞下载并返回受影响条目用于清理 .part 残片。
    let mut ids = state.cancel_all_active_downloads();
    ids.sort();
    assert_eq!(ids, vec!["cap_a".to_string(), "cap_b".to_string()]);
    assert!(c1.load(Ordering::Relaxed));
    assert!(c2.load(Ordering::Relaxed));
    assert!(state.downloads.is_empty());

    // 失败态不自动消失，便于用户点重试。
    state.orb.clear();
    state.orb.start_task("cap_err".into(), "v1".into(), "失败视频".into(), true, Some(1000), now);
    state.orb.mark_failed("cap_err", "v1", "平台限流中断".into(), now);
    assert_eq!(
        state.orb.visual_phase(now + Duration::from_secs(60)),
        OrbVisualPhase::Error {
            failed_count: 1,
            total_count: 1,
        }
    );
    assert_eq!(
        state.orb.tasks[0].status,
        DownloadOrbTaskStatus::Failed("平台限流中断".into())
    );
}

#[::core::prelude::v1::test]
fn aspect_ratio_geometry_has_zero_black_bars_for_16_9_9_16_and_21_9() {
    // 1) 16:9 横屏：贴满列宽 680，高度 383，误差 < 1%。
    let (w16, h16) = inline_video_box(1920, 1080, 680.0, 800.0, None);
    assert_eq!((w16, h16), (680.0, 383.0));
    assert!((w16 / h16 - 16.0 / 9.0).abs() < 0.02);
    assert_eq!(aspect_label(1920, 1080), "16:9");

    // 2) 9:16 竖屏：高度限制在 560，宽度同步收缩到 315 居中显示（左右零黑边！）。
    let (w9, h9) = inline_video_box(720, 1280, 680.0, 800.0, None);
    assert_eq!(h9, 560.0);
    assert_eq!(w9, 315.0);
    assert!((w9 / h9 - 9.0 / 16.0).abs() < 0.01);
    assert_eq!(aspect_label(720, 1280), "9:16");

    // 3) 21:9 超宽：贴满列宽 680，高度精确匹配 287（上下零黑边！）。
    let (w21, h21) = inline_video_box(2560, 1080, 680.0, 800.0, None);
    assert_eq!(w21, 680.0);
    assert_eq!(h21, 287.0);
    assert!((w21 / h21 - 2560.0 / 1080.0).abs() < 0.02);
    assert_eq!(aspect_label(2560, 1080), "21:9");

    // 4) 灯箱与悬浮小窗在三种比例下均严丝合缝贴合。
    for (sw, sh) in [(1920, 1080), (1080, 1920), (2560, 1080)] {
        let expected = effective_aspect_ratio(sw, sh);
        let (lw, lh) = lightbox_video_box(sw, sh, 1280.0, 800.0);
        assert!(
            ((lw / lh) - expected).abs() < 0.03,
            "lightbox ratio mismatch for {sw}x{sh}: {lw}x{lh}"
        );
        let (pw, ph) = pip_video_box(sw, sh, 320.0);
        assert!(
            ((pw / ph) - expected).abs() < 0.03,
            "pip ratio mismatch for {sw}x{sh}: {pw}x{ph}"
        );
    }

    // 5) 元数据缺失宽高时可从本地封面文件头探测真实比例。
    let dir = std::env::temp_dir().join(format!("fullfold-poster-ratio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let vertical_poster = dir.join("v.png");
    image::RgbaImage::from_pixel(540, 960, image::Rgba([20, 24, 30, 255]))
        .save(&vertical_poster)
        .unwrap();
    assert_eq!(probe_poster_dimensions(&vertical_poster), Some((540, 960)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn multi_video_mutex_and_progress_memory_work_across_slots() {
    let mut state = VideoState::default();
    state.activate_video("cap_post".into(), "v1".into());
    state.record_progress("v1", 24.5);

    // 同帖切到 v2：单例自动替换 v1 且保留 v1 的 24.5s 续播秒数。
    state.activate_video("cap_post".into(), "v2".into());
    assert_eq!(state.active_video, Some(("cap_post".into(), "v2".into())));
    state.record_progress("v2", 11.0);

    // 回到 v1 自动取出 24.5s；跨帖切到 cap_other 同样互斥并记住 v2 的 11.0s。
    state.activate_video("cap_post".into(), "v1".into());
    assert_eq!(state.active_video_resume_sec, Some(24.5));
    state.activate_video("cap_other".into(), "v0".into());
    assert_eq!(state.active_video, Some(("cap_other".into(), "v0".into())));
    assert_eq!(
        state.resume_sec.get(&("cap_post".into(), "v2".into())).copied(),
        Some(11.0)
    );

    // 显式按 (item_id, video_id) 记录（供悬浮小窗回传）并拒绝非法 NaN/负数。
    state.record_progress_for("cap_post", "v2", 46.2);
    state.record_progress_for("cap_post", "v2", f64::NAN);
    state.record_progress_for("cap_post", "v2", -5.0);
    assert_eq!(
        state.resume_sec.get(&("cap_post".into(), "v2".into())).copied(),
        Some(46.2)
    );
}

#[::core::prelude::v1::test]
fn video_ipc_parser_and_custom_player_html_cover_all_controls() {
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-prefs","volume":64,"muted":true,"rate_x100":150}"#),
        Some(VideoIpcEvent::Prefs {
            volume: 64,
            muted: true,
            rate_x100: 150,
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-meta","video_id":"v1","width":1080,"height":1920,"duration_ms":30000}"#
        ),
        Some(VideoIpcEvent::Meta {
            video_id: "v1".into(),
            width: 1080,
            height: 1920,
            duration_ms: 30000,
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-toggle-lightbox","video_id":"v1","sec":18.5}"#),
        Some(VideoIpcEvent::ToggleLightbox {
            video_id: "v1".into(),
            sec: 18.5,
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"pip-return","video_id":"v2","sec":46.0,"playing":true}"#),
        Some(VideoIpcEvent::PipReturn {
            video_id: "v2".into(),
            sec: 46.0,
            playing: true,
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"pip-move","dx":12.0,"dy":-8.0}"#),
        Some(VideoIpcEvent::PipMove { dx: 12.0, dy: -8.0 })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"pip-resize","dw":24.0}"#),
        Some(VideoIpcEvent::PipResize { dw: 24.0 })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-contextmenu","video_id":"v1","x":120,"y":84}"#),
        Some(VideoIpcEvent::ContextMenu {
            video_id: "v1".into(),
            x: 120.0,
            y: 84.0,
        })
    );
    // 非法输入一律安全拒绝。
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-meta","video_id":"../bad","width":100,"height":100}"#),
        None
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"pip-move","dx":null,"dy":1}"#),
        None
    );

    let page = VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: Some("videos/v1.jpg".into()),
        title: "示例".into(),
        autoplay: true,
        resume_ms: Some(46_000),
        is_gif: false,
    };
    let html_pip = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions {
            mode: VideoPlayerMode::Pip,
            volume: 60,
            muted: false,
            playback_rate_x100: 125,
        },
    );
    assert!(html_pip.contains("mode='pip'"));
    assert!(html_pip.contains("curVol=60"));
    assert!(html_pip.contains("indexOf(125)"));
    assert!(html_pip.contains("pip-return"));
    assert!(html_pip.contains("pip-resize"));
    assert_eq!(html_pip.matches("</script>").count(), 1);
}
