//! 视频全旅程体验与交互细节打磨单元测试：
//! - 右下角 38px 安静进度小球状态机（排队 / 进度 / 失败 / 完成变勾停留淡出 / 悬停暂停 / 跨页提示 / 关闭拦截）；
//! - 16:9 / 9:16 竖屏 / 21:9 超宽全比例零黑边几何（正文原位 / 放大灯箱）；
//! - 多视频单例互斥与续播秒数隔离；
//! - 定制 HTML5 播放器与全量 IPC 协议（音量/静音/倍速记忆、灯箱、右键菜单）。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use web_time::Instant;

use crate::platform::webview::{
    VideoIpcEvent, VideoPage, VideoPlayerOptions, parse_video_ipc_message,
};
use crate::state::video::VideoState;
use crate::ui::video::geometry::{
    aspect_label, effective_aspect_ratio, inline_video_box, lightbox_video_box,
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

    // 4) 灯箱在三种比例下均严丝合缝贴合。
    for (sw, sh) in [(1920, 1080), (1080, 1920), (2560, 1080)] {
        let expected = effective_aspect_ratio(sw, sh);
        let (lw, lh) = lightbox_video_box(sw, sh, 1280.0, 800.0);
        assert!(
            ((lw / lh) - expected).abs() < 0.03,
            "lightbox ratio mismatch for {sw}x{sh}: {lw}x{lh}"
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
}

#[::core::prelude::v1::test]
fn video_ipc_parser_and_native_player_html_cover_all_controls() {
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-prefs","volume":64,"muted":true,"rate_x100":150}"#),
        Some(VideoIpcEvent::Prefs {
            volume: 64,
            muted: true,
            rate_x100: 150,
        })
    );
    // 原生倍速菜单提供 0.5x，必须原样持久化，不能被归一化到 0.75x。
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-prefs","volume":64,"muted":false,"rate_x100":50}"#),
        Some(VideoIpcEvent::Prefs {
            volume: 64,
            muted: false,
            rate_x100: 50,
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
        parse_video_ipc_message(r#"{"type":"video-close-lightbox","video_id":"v1","sec":19.0}"#),
        Some(VideoIpcEvent::CloseLightbox {
            video_id: "v1".into(),
            sec: 19.0,
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-contextmenu","video_id":"v1","x":120,"y":84}"#),
        Some(VideoIpcEvent::ContextMenu {
            video_id: "v1".into(),
            x: 120.0,
            y: 84.0,
        })
    );
    // 非法输入与已移除的浮窗协议一律安全拒绝。
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-meta","video_id":"../bad","width":100,"height":100}"#),
        None
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-open-pip","video_id":"v1","sec":1.0}"#),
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
        remote_url: None,
        attempt: 0,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions {
            volume: 60,
            muted: false,
            playback_rate_x100: 125,
        },
        42,
        true,
    );
    // 原生控制条：必须存在 controls，且不得被脚本禁用。
    assert!(
        html.contains("<video id=\"v\" controls playsinline"),
        "播放页必须使用原生 video controls"
    );
    assert!(!html.contains("controls=false"), "禁止禁用原生控制条");
    assert!(!html.contains("v.controls"), "禁止脚本改写 controls 属性");
    assert!(html.contains("autoplay"), "autoplay=true 必须输出 autoplay 属性");
    assert!(html.contains("resumeSec=46.000"), "resume_ms 必须注入续播秒数");
    // 禁止仿制：不得绘制自绘播放栏、重复按钮或覆盖原生控件的遮挡层。
    for forbidden in [
        "class=\"hud\"",
        "id=\"hud\"",
        "bPlay",
        "bBack",
        "bFwd",
        "bMute",
        "bSpd",
        "bZoom",
        "scrub",
        "mainBar",
        "topChip",
        "type=\"range\"",
        "<button",
        "video-open-pip",
    ] {
        assert!(
            !html.contains(forbidden),
            "禁止自绘控制条/重复按钮/遮挡层或浮窗入口：{forbidden}"
        );
    }
    // 不得覆盖原生控件或吞点击/拖动/键盘：无单击处理，无自绘拖动；
    // 宿主播放快捷键在焦点不落在原生控件/视频本体时才接管，原生控件键盘优先。
    assert!(!html.contains("addEventListener('click'"), "不得监听点击干扰原生控件");
    assert!(html.contains("addEventListener('dblclick'"));
    for forbidden in ["pointerdown", "pointermove", "setPointerCapture"] {
        assert!(!html.contains(forbidden), "不得吞原生指针交互：{forbidden}");
    }
    assert!(
        html.contains("e.target!==v&&document.activeElement!==v"),
        "页面快捷键必须避开原生控件/视频焦点"
    );
    for expected in [
        "e.key===' '",
        "ArrowLeft",
        "ArrowRight",
        "ArrowUp",
        "ArrowDown",
    ] {
        assert!(html.contains(expected), "必须保留宿主键盘快捷键：{expected}");
    }
    // 原生控件事件驱动的持久化与进度回报必须保留。
    assert!(html.contains("volumechange"), "原生音量/静音变化必须触发偏好持久化");
    assert!(html.contains("ratechange"), "原生倍速菜单变化必须触发偏好持久化");
    assert!(html.contains("video-prefs"), "必须回传音量/静音/倍速偏好");
    assert!(html.contains("video-meta"), "必须回报视频尺寸元数据");
    assert!(html.contains("video-progress"), "播放页必须回传播放进度 IPC");
    assert!(html.contains("seeked"), "原生拖动进度落点必须立即回报进度");
    assert!(html.contains("video-contextmenu"), "右键菜单必须保留");
    assert!(
        html.contains("video-toggle-lightbox") && html.contains("video-close-lightbox")
    );
    assert!(html.contains("__ffVideoCmd"), "宿主快捷键命令桥必须保留");
    assert!(html.contains("initVol=60"), "音量偏好必须注入");
    assert!(html.contains("initRate=125"), "倍速偏好必须注入");
    assert!(html.contains("v.playbackRate=initRate/100"), "载入即应用记忆倍速");
    assert_eq!(html.matches("</script>").count(), 1);
}
