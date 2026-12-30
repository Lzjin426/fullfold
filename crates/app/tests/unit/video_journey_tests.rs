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
            avg_percent: Some(50),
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
            avg_percent: Some(70),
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
    assert!(
        !orb.complete_toast
            .as_ref()
            .unwrap()
            .is_expired(t_hover + Duration::from_secs(10))
    );
    orb.complete_toast
        .as_mut()
        .unwrap()
        .set_hovered(false, t_hover + Duration::from_secs(10));
    assert!(orb.complete_toast.as_ref().unwrap().is_expired(
        t_hover + Duration::from_secs(10) + Duration::from_millis(COMPLETE_TOAST_TTL_MS)
    ));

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
    state.orb.start_task(
        "cap_a".into(),
        "v1".into(),
        "A".into(),
        true,
        Some(1000),
        now,
    );
    state.orb.start_task(
        "cap_b".into(),
        "v2".into(),
        "B".into(),
        false,
        Some(1000),
        now,
    );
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
    state.orb.start_task(
        "cap_err".into(),
        "v1".into(),
        "失败视频".into(),
        true,
        Some(1000),
        now,
    );
    state
        .orb
        .mark_failed("cap_err", "v1", "平台限流中断".into(), now);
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
    let (w16, h16) = inline_video_box(1920, 1080, 680.0, 800.0, None, 2.0);
    assert_eq!((w16, h16), (680.0, 382.5));
    assert!((w16 / h16 - 16.0 / 9.0).abs() < 0.02);
    assert_eq!(aspect_label(1920, 1080), "16:9");

    // 2) 9:16 竖屏：高度限制在 560，宽度同步收缩到 315 居中显示（左右零黑边！）。
    let (w9, h9) = inline_video_box(720, 1280, 680.0, 800.0, None, 2.0);
    assert_eq!(h9, 560.0);
    assert_eq!(w9, 315.0);
    assert!((w9 / h9 - 9.0 / 16.0).abs() < 0.01);
    assert_eq!(aspect_label(720, 1280), "9:16");

    // 3) 21:9 超宽：贴满列宽 680，高度精确匹配 287（上下零黑边！）。
    let (w21, h21) = inline_video_box(2560, 1080, 680.0, 800.0, None, 2.0);
    assert_eq!(w21, 680.0);
    assert_eq!(h21, 287.0);
    assert!((w21 / h21 - 2560.0 / 1080.0).abs() < 0.02);
    assert_eq!(aspect_label(2560, 1080), "21:9");

    // 4) 灯箱在三种比例下均严丝合缝贴合。
    for (sw, sh) in [(1920, 1080), (1080, 1920), (2560, 1080)] {
        let expected = effective_aspect_ratio(sw, sh);
        let (lw, lh) = lightbox_video_box(sw, sh, 1280.0, 800.0, 2.0);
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
        state
            .resume_sec
            .get(&("cap_post".into(), "v2".into()))
            .copied(),
        Some(11.0)
    );
}

#[::core::prelude::v1::test]
fn video_ipc_parser_and_native_player_html_cover_all_controls() {
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-prefs","volume":64,"muted":true,"rate_x100":150}"#
        ),
        Some(VideoIpcEvent::Prefs {
            volume: 64,
            muted: true,
            rate_x100: 150,
        })
    );
    // 原生倍速菜单提供 0.5x，必须原样持久化，不能被归一化到 0.75x。
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-prefs","volume":64,"muted":false,"rate_x100":50}"#
        ),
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
        parse_video_ipc_message(
            r#"{"type":"video-meta","video_id":"../bad","width":100,"height":100}"#
        ),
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
        native_controls: true,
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
    assert!(
        html.contains("autoplay"),
        "autoplay=true 必须输出 autoplay 属性"
    );
    assert!(
        html.contains("resumeSec=46.000"),
        "resume_ms 必须注入续播秒数"
    );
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
    assert!(
        !html.contains("addEventListener('click'"),
        "不得监听点击干扰原生控件"
    );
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
        assert!(
            html.contains(expected),
            "必须保留宿主键盘快捷键：{expected}"
        );
    }
    // 原生控件事件驱动的持久化与进度回报必须保留。
    assert!(
        html.contains("volumechange"),
        "原生音量/静音变化必须触发偏好持久化"
    );
    assert!(
        html.contains("ratechange"),
        "原生倍速菜单变化必须触发偏好持久化"
    );
    assert!(html.contains("video-prefs"), "必须回传音量/静音/倍速偏好");
    assert!(html.contains("video-meta"), "必须回报视频尺寸元数据");
    assert!(
        html.contains("video-progress"),
        "播放页必须回传播放进度 IPC"
    );
    assert!(html.contains("seeked"), "原生拖动进度落点必须立即回报进度");
    assert!(html.contains("video-contextmenu"), "右键菜单必须保留");
    assert!(html.contains("video-toggle-lightbox") && html.contains("video-close-lightbox"));
    assert!(html.contains("__ffVideoCmd"), "宿主快捷键命令桥必须保留");
    assert!(html.contains("initVol=60"), "音量偏好必须注入");
    assert!(html.contains("initRate=125"), "倍速偏好必须注入");
    assert!(
        html.contains("v.playbackRate=initRate/100"),
        "载入即应用记忆倍速"
    );
    assert_eq!(html.matches("</script>").count(), 1);
}

#[::core::prelude::v1::test]
fn task_card_expands_dismisses_without_cancelling_and_pins_done_until_closed() {
    let now = Instant::now();
    let mut orb = DownloadOrbState::default();
    orb.start_task(
        "cap_1".into(),
        "v1".into(),
        "海岸的最后一点暮色".into(),
        true,
        Some(1000),
        now,
    );
    orb.update_progress("cap_1", "v1", "download", 420, Some(1000), None, now);
    orb.show_card();
    assert!(
        orb.card_open && orb.popover_open(),
        "新下载自动展开 318px 任务卡"
    );
    orb.dismiss_card();
    assert!(
        !orb.card_open && !orb.popover_open(),
        "点「收起」只折叠任务卡"
    );
    assert_eq!(orb.tasks.len(), 1, "收起不取消下载任务");
    assert!(orb.tasks[0].is_active());
    orb.show_card();
    assert!(orb.card_open, "点击/悬停小球可重新展开");
    orb.mark_done("cap_1", "v1", "v1", 1000, false, now);
    orb.show_card();
    assert!(orb.popover_open());
    let _ = orb.tick(now + Duration::from_secs(30));
    assert_eq!(orb.tasks.len(), 1, "展开态完成后不自动淡出");
    orb.dismiss_card();
    assert!(
        orb.tasks.is_empty(),
        "关闭完成卡只清空临时 orb 任务（会话完成记录由 VideoState 独立保留）"
    );
    assert_eq!(
        orb.visual_phase(now + Duration::from_secs(31)),
        OrbVisualPhase::Hidden
    );
}

#[::core::prelude::v1::test]
fn host_control_labels_failure_copy_and_interrupt_dialog_match_design() {
    use crate::i18n::t;
    use crate::ui::video::labels::{
        VideoFailureUi, classify_failure, clock, clock_ms, failure_card_message,
        failure_card_title, failure_notice, failure_opens_page, failure_status_label,
        interrupt_copy, real_percent, transfer_pair, working_card_detail, working_status_label,
    };
    use crate::video_intake::{VIDEO_LINK_EXPIRED_HINT, VIDEO_LOGIN_REQUIRED_HINT};

    assert_eq!(clock(12.9), "00:12");
    assert_eq!(clock_ms(84_000), "01:24");
    let total = 30 * 1024 * 1024u64;
    let downloaded = (total as f64 * 0.42).round() as u64;
    assert_eq!(real_percent(downloaded, Some(total)), Some(42));
    assert_eq!(transfer_pair(downloaded, total), "12.6 / 30 MB");
    assert_eq!(
        working_status_label(downloaded, Some(total), "download", false),
        "正在下载 · 42%"
    );
    assert_eq!(
        working_card_detail(downloaded, Some(total), false),
        "42% · 12.6 / 30 MB"
    );
    assert_eq!(working_card_detail(0, None, false), "连接中…");
    assert_eq!(working_card_detail(0, None, true), "正在取消…");

    // 三类真实原因不混淆：网络中断 / 登录受限 / 链接失效 / 其它真实原因。
    let login = t(VIDEO_LOGIN_REQUIRED_HINT);
    let expired = t(VIDEO_LINK_EXPIRED_HINT);
    assert_eq!(classify_failure(login), VideoFailureUi::LoginRequired);
    assert_eq!(classify_failure(expired), VideoFailureUi::LinkExpired);
    let network = "网络中断或站点无响应：检查网络（或代理设置）后重试。";
    assert_eq!(classify_failure(network), VideoFailureUi::Network);
    assert_eq!(
        classify_failure("Network interrupted: retry"),
        VideoFailureUi::Network
    );
    let engine = "视频引擎未安装：到 设置 → 高级 → 视频下载引擎 一键安装，或从本地文件导入后重试。";
    assert_eq!(
        classify_failure(engine),
        VideoFailureUi::Other(engine.to_string()),
        "引擎缺失不得伪装成网络中断"
    );

    // 最新稿 37：网络中断「下载中断」+「网络连接中断，文章和封面已保留。」。
    assert_eq!(failure_card_title(&VideoFailureUi::Network), "下载中断");
    assert_eq!(
        failure_card_message(&VideoFailureUi::Network),
        "网络连接中断，文章和封面已保留。"
    );
    assert_eq!(
        failure_status_label(&VideoFailureUi::Network),
        "网络中断，文章和封面已保留"
    );
    assert_eq!(
        failure_notice(&VideoFailureUi::Network, network),
        "下载中断"
    );
    assert!(!failure_opens_page(&VideoFailureUi::Network));

    // 登录受限（77）与链接失效（78）保留各自文案与原网页入口。
    assert_eq!(
        failure_card_title(&VideoFailureUi::LoginRequired),
        "需要登录原网站"
    );
    assert_eq!(
        failure_status_label(&VideoFailureUi::LoginRequired),
        "需要登录原网站"
    );
    assert_eq!(
        failure_card_message(&VideoFailureUi::LoginRequired),
        "打开原网页确认登录。如果网站允许下载，也可以保存后拖入图库。"
    );
    assert!(failure_opens_page(&VideoFailureUi::LoginRequired));
    assert_eq!(
        failure_card_title(&VideoFailureUi::LinkExpired),
        "视频链接已失效"
    );
    assert_eq!(
        failure_status_label(&VideoFailureUi::LinkExpired),
        "视频链接已失效"
    );
    assert_eq!(
        failure_card_message(&VideoFailureUi::LinkExpired),
        "文章与封面还在。回原网页检查视频是否仍可访问。"
    );
    assert!(failure_opens_page(&VideoFailureUi::LinkExpired));

    // 其它真实原因：标题不冒充网络中断，正文原样保留真实说明。
    let other = VideoFailureUi::Other(engine.to_string());
    assert_eq!(failure_card_title(&other), "视频下载失败");
    assert_eq!(failure_card_message(&other), engine);
    assert_eq!(failure_status_label(&other), engine);
    assert_eq!(
        failure_notice(&other, engine),
        format!("视频下载失败：{engine}")
    );
    assert!(!failure_opens_page(&other));

    // 最新稿 38：单条下载，不重复片名，真实进度 + 保留文章和封面。
    let (title, body) = interrupt_copy(1, &[(downloaded, Some(total))]);
    assert_eq!(title, "中断这次下载？");
    assert_eq!(body, "已下载 42%。中断后文章和封面会保留。");
    // 总量未知时写真实已下载量或「正在下载」，绝不造假 42%。
    let (_, unknown_bytes) = interrupt_copy(1, &[(8_808_039, None)]);
    assert_eq!(unknown_bytes, "已下载 8.4 MB。中断后文章和封面会保留。");
    let (_, unknown_zero) = interrupt_copy(1, &[(0, None)]);
    assert_eq!(unknown_zero, "正在下载。中断后文章和封面会保留。");
}

#[::core::prelude::v1::test]
fn multi_download_interrupt_copy_aggregates_all_tasks_not_first_only() {
    use crate::ui::video::labels::interrupt_copy;

    let half_mb = 512 * 1024u64;
    let one_mb = 1024 * 1024u64;
    // 两条都已知总量：按真实加权合计（0.5/1 + 1.5/3 = 2/4 = 50%），不是第一条的 50% 冒充全部。
    let (title, body) = interrupt_copy(
        2,
        &[
            (half_mb, Some(one_mb)),
            (one_mb + half_mb, Some(3 * one_mb)),
        ],
    );
    assert_eq!(title, "中断这 2 个下载？");
    assert!(body.contains("还有 2 个视频正在下载"), "{body}");
    assert!(body.contains("合计已下载 50%"), "{body}");
    assert!(body.contains("中断后文章和封面会保留"), "{body}");
    // 两条都是 10% 与 90% 也不可取单条；真实合计 = (1+9)/20 = 50%。
    let (_, weighted) = interrupt_copy(2, &[(100, Some(1000)), (900, Some(1000))]);
    assert!(weighted.contains("合计已下载 50%"), "{weighted}");
    assert!(weighted.contains("还有 2 个视频正在下载"), "{weighted}");

    // 有任务总量未知：不编合计百分比，只汇总真实已下载字节。
    let (_, partial) = interrupt_copy(2, &[(2 * one_mb, Some(4 * one_mb)), (1 * one_mb, None)]);
    assert!(
        !partial.contains('%'),
        "任一总量未知不得编造百分比：{partial}"
    );
    assert!(partial.contains("还有 2 个视频正在下载"), "{partial}");
    assert!(partial.contains("已下载共 3.0 MB"), "{partial}");
    assert!(partial.contains("中断后文章和封面会保留"), "{partial}");

    // 全部未知且尚未收到字节：只报真实数量。
    let (_, bare) = interrupt_copy(3, &[(0, None), (0, None), (0, None)]);
    assert_eq!(bare, "还有 3 个视频正在下载。中断后文章和封面会保留。");
    // 数量多于已采集快照时不得拿部分快照当作全部。
    let (_, incomplete) = interrupt_copy(2, &[(512, Some(1024))]);
    assert_eq!(
        incomplete,
        "还有 2 个视频正在下载。中断后文章和封面会保留。"
    );
}

#[::core::prelude::v1::test]
fn failed_task_survives_later_and_retry_resets_same_slot_only() {
    use crate::ui::video::orb_state::DownloadOrbTaskStatus;
    let now = Instant::now();
    let mut orb = DownloadOrbState::default();
    orb.start_task(
        "cap_a".into(),
        "v1".into(),
        "海岸".into(),
        true,
        Some(1000),
        now,
    );
    orb.start_task(
        "cap_b".into(),
        "v2".into(),
        "另一条".into(),
        false,
        Some(1000),
        now,
    );
    orb.update_progress("cap_a", "v1", "download", 420, Some(1000), None, now);
    orb.update_progress("cap_b", "v2", "download", 300, Some(1000), None, now);
    orb.mark_failed("cap_a", "v1", "网络中断或站点无响应".into(), now);
    orb.show_card();
    assert!(orb.card_open);
    // 「稍后」只收起任务卡：失败记录与其它活跃任务都不丢，小球汇总仍真实。
    orb.dismiss_card();
    assert!(!orb.card_open);
    assert_eq!(orb.tasks.len(), 2, "稍后不得抹掉失败记录或取消其它任务");
    assert!(orb.tasks.iter().any(|t| t.is_failed()));
    assert_eq!(orb.active_count(), 1, "另一条任务继续下载");
    assert!(matches!(
        orb.visual_phase(now),
        OrbVisualPhase::Active {
            avg_percent: Some(30),
            ..
        }
    ));
    // 小球可再次展开任务卡。
    orb.show_card();
    assert!(orb.card_open && orb.popover_open());
    // 重试同一槽位：只重置该槽位为活跃，不串另一条任务。
    orb.start_task(
        "cap_a".into(),
        "v1".into(),
        "海岸".into(),
        true,
        Some(1000),
        now,
    );
    orb.update_progress("cap_a", "v1", "download", 500, Some(1000), None, now);
    assert!(orb.tasks[0].is_active() || orb.tasks[1].is_active());
    assert_eq!(orb.active_count(), 2);
    assert!(
        orb.tasks
            .iter()
            .all(|t| !matches!(t.status, DownloadOrbTaskStatus::Failed(_)))
    );
    // 全部失败后小球保持错误汇总，不自动淡出。
    orb.mark_failed("cap_a", "v1", "网络中断".into(), now);
    orb.mark_failed("cap_b", "v2", "网络中断".into(), now);
    orb.dismiss_card();
    assert!(matches!(
        orb.visual_phase(now + Duration::from_secs(60)),
        OrbVisualPhase::Error {
            failed_count: 2,
            total_count: 2
        }
    ));
}

#[::core::prelude::v1::test]
fn single_host_bar_and_native_controls_policy_are_enforced_across_entries() {
    fn source(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    // 旧笔记控制条已并入统一宿主控制条：全仓不得再渲染第二条时间轴。
    for rel in [
        "ui/reader_video.rs",
        "ui/video/lightbox.rs",
        "ui/video/preview_stage.rs",
        "ui/video/inline_chrome.rs",
    ] {
        let text = source(rel);
        assert!(
            !text.contains("render_video_notes_bar"),
            "{rel} 不得再渲染旧视频笔记条"
        );
        assert!(
            !text.contains("render_video_controls"),
            "{rel} 不得保留旧版独立播放控制条"
        );
    }
    let bar = source("ui/video/inline_chrome.rs");
    assert!(
        bar.contains("pub(crate) fn render_video_host_bar"),
        "统一宿主控制条唯一实现"
    );
    let reader = source("ui/reader_video.rs");
    assert_eq!(
        reader.matches("render_video_host_bar(").count(),
        1,
        "正文原位只挂一条宿主控制条"
    );
    assert!(reader.contains("VideoBarSkin::Attached"));
    assert!(
        reader.contains("render_idle_video_info_bar("),
        "静息态保留比例/体积/更多菜单信息行"
    );
    assert!(
        reader.contains(".my(px(crate::ui::metrics::SPACE_8))"),
        "正文视频块使用紧凑上下间距"
    );
    let lightbox = source("ui/video/lightbox.rs");
    assert_eq!(
        lightbox.matches("render_video_host_bar(").count(),
        1,
        "放大灯箱复用同一条宿主控制条"
    );
    assert!(lightbox.contains("close-circle"), "灯箱仅保留右上圆形 X");
    assert!(
        !lightbox.contains("top_bar") && !lightbox.contains("child(\"Esc\")"),
        "灯箱不再渲染比例/标题/Esc 顶栏"
    );
    let preview = source("ui/video/preview_stage.rs");
    assert_eq!(
        preview.matches("render_video_host_bar(").count(),
        1,
        "图库快看同一条控制条"
    );
    assert!(
        preview.contains("quicklook_video_uses_host_timeline()"),
        "快看仅在宿主时间轴分支出宿主条"
    );
    assert!(
        preview.contains("VideoBarSkin::Floating"),
        "快看沿用悬浮圆角边界"
    );

    // 有宿主条的播放页绝不输出原生 controls；无宿主条兜底入口保留原生 controls。
    let dir = std::env::temp_dir().join(format!("fullfold-video-page-for-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("v1.mp4");
    std::fs::write(&file, b"mp4").unwrap();
    let page = crate::platform::webview::video_page_for(
        "v1", "示例", None, &file, &dir, true, None, false,
    )
    .expect("video_page_for");
    assert!(
        !page.native_controls,
        "正文原位/灯箱页面规格默认隐藏原生 controls"
    );
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions::default(),
        7,
        true,
    );
    let tag = html
        .split_once("<video ")
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(tag, _)| tag)
        .expect("video tag");
    assert!(
        !tag.contains("controls"),
        "宿主条模式不得输出原生 controls 属性"
    );
    assert!(!html.contains("controls=false") && !html.contains("v.controls"));

    // 兜底（无宿主条能力的外部/Apple/Quiet 快看）仍保留原生 controls。
    let mut fallback = page.clone();
    fallback.native_controls = true;
    let fallback_html = crate::platform::webview::video_player::render_player_html(
        &fallback,
        &VideoPlayerOptions::default(),
        7,
        false,
    );
    assert!(fallback_html.contains("<video id=\"v\" controls playsinline"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[::core::prelude::v1::test]
fn host_controlled_player_page_has_click_toggle_and_no_native_controls() {
    let page = VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: None,
        title: "示例".into(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        native_controls: false,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions::default(),
        7,
        true,
    );
    assert!(
        !html.contains("<video id=\"v\" controls"),
        "宿主控制条模式不叠加原生 controls"
    );
    assert!(
        html.contains("addEventListener('click'"),
        "无原生控件时单击画面可播放/暂停"
    );
    assert!(html.contains("clickTimer"), "单击切换需避让双击放大");
    assert!(html.contains("video-state") && html.contains("video-progress"));
    assert!(!html.contains("<button"), "播放页仍不自绘控制栏");
}

#[::core::prelude::v1::test]
fn stopped_marker_and_playback_state_reset_per_slot() {
    let mut state = VideoState::default();
    state.activate_video("cap_1".into(), "v1".into());
    state.playback_sec = 12.0;
    state.playback_playing = true;
    state.playback_duration_ms = 84_000;
    state.deactivate_video();
    assert_eq!(state.playback_sec, 0.0);
    assert!(!state.playback_playing);
    assert_eq!(state.playback_duration_ms, 0);

    state.mark_stopped(&"cap_1".to_string(), "");
    assert!(state.stopped_for("cap_1", "v1", true), "首条视频兼容空槽键");
    assert!(!state.stopped_for("cap_1", "v2", false));
    state.clear_stopped_slot(&"cap_1".to_string(), "v1", true);
    assert!(!state.stopped_for("cap_1", "v1", true));
}

#[::core::prelude::v1::test]
fn unknown_total_tasks_never_report_synthetic_percentages() {
    let now = Instant::now();
    let mut orb = DownloadOrbState::default();
    orb.start_task(
        "cap_unknown".into(),
        "v1".into(),
        "未知总量视频".into(),
        true,
        None,
        now,
    );
    assert_eq!(orb.tasks[0].percent, None, "新任务不得预置合成百分比");
    for phase in ["resolve", "download", "finalize"] {
        orb.update_progress("cap_unknown", "v1", phase, 0, None, None, now);
        assert_eq!(
            orb.tasks[0].percent, None,
            "phase={phase} 未知总量不得合成百分比"
        );
        assert!(
            matches!(
                orb.visual_phase(now),
                OrbVisualPhase::Active {
                    avg_percent: None,
                    done_count: 0,
                    total_count: 1
                }
            ),
            "phase={phase} 收起球不得产出可展示的假百分比"
        );
    }
    // 已收到真实字节但总量仍未知：只显示真实已下载体积，仍无百分比；任务卡进度为不确定态（无填充）。
    orb.update_progress("cap_unknown", "v1", "download", 8_808_039, None, None, now);
    assert_eq!(orb.tasks[0].percent, None);
    assert!(matches!(
        orb.visual_phase(now),
        OrbVisualPhase::Active {
            avg_percent: None,
            ..
        }
    ));
    assert_eq!(
        crate::ui::video::labels::working_card_detail(8_808_039, None, false),
        "已下载 8.4 MB"
    );
    assert_eq!(
        crate::ui::video::labels::real_percent(8_808_039, None),
        None
    );
    // 已知总量的任务仍按真实字节给百分比。
    orb.start_task(
        "cap_known".into(),
        "v1".into(),
        "已知总量视频".into(),
        false,
        Some(1000),
        now,
    );
    orb.update_progress("cap_known", "v1", "download", 420, Some(1000), None, now);
    assert_eq!(orb.tasks[1].percent, Some(42));
}

#[::core::prelude::v1::test]
fn mixed_known_and_unknown_tasks_average_only_known_totals() {
    let now = Instant::now();
    let mut orb = DownloadOrbState::default();
    orb.start_task(
        "cap_known".into(),
        "v1".into(),
        "已知".into(),
        true,
        Some(1000),
        now,
    );
    orb.start_task(
        "cap_unknown".into(),
        "v1".into(),
        "未知".into(),
        false,
        None,
        now,
    );
    orb.update_progress("cap_known", "v1", "download", 420, Some(1000), None, now);
    orb.update_progress("cap_unknown", "v1", "download", 5000, None, None, now);
    assert_eq!(orb.tasks[0].percent, Some(42));
    assert_eq!(orb.tasks[1].percent, None);
    assert_eq!(
        orb.visual_phase(now),
        OrbVisualPhase::Active {
            avg_percent: Some(42),
            done_count: 0,
            total_count: 2,
        },
        "未知总量任务不得污染平均百分比"
    );
    // 只有未知总量任务时：没有任何可展示百分比，收起球只显示状态图标。
    let mut only_unknown = DownloadOrbState::default();
    only_unknown.start_task("cap_u".into(), "v1".into(), "未知".into(), true, None, now);
    only_unknown.update_progress("cap_u", "v1", "download", 2048, None, None, now);
    assert_eq!(
        only_unknown.visual_phase(now),
        OrbVisualPhase::Active {
            avg_percent: None,
            done_count: 0,
            total_count: 1
        }
    );
}

#[::core::prelude::v1::test]
fn completed_record_survives_dismiss_and_play_and_requires_real_local_file() {
    use crate::ui::video::labels::done_status_visible;
    let now = Instant::now();
    let mut state = VideoState::default();
    let item_id = "cap_done".to_string();
    state.orb.start_task(
        item_id.clone(),
        "v1".into(),
        "海岸的最后一点暮色".into(),
        true,
        Some(1000),
        now,
    );
    state
        .orb
        .update_progress(&item_id, "v1", "download", 420, Some(1000), None, now);
    state.orb.mark_done(&item_id, "v1", "v1", 1000, false, now);
    state.orb.show_card();
    state.mark_completed(&item_id, "v1");
    // 1) 点完成卡 X 收起：临时任务清场，但会话完成记录保留，原位 Done 仍成立。
    state.orb.dismiss_card();
    assert!(state.orb.tasks.is_empty(), "关闭完成卡后临时任务可清空");
    assert!(state.done_for(&item_id, "v1", true));
    assert!(done_status_visible(
        state.done_for(&item_id, "v1", true),
        true
    ));
    // 2) 完成卡「播放本地视频」先 dismiss 再进入文章播放：完成记录仍在，ready 来自真实本地文件。
    state.activate_video(item_id.clone(), "v1".into());
    assert!(state.done_for(&item_id, "v1", true));
    assert!(done_status_visible(
        state.done_for(&item_id, "v1", true),
        true
    ));
    // 本地文件缺失时不显示，绝不伪造 Done。
    assert!(!done_status_visible(
        state.done_for(&item_id, "v1", true),
        false
    ));
    // 3) 重启（新状态无完成记录）且无真实本地文件：不显示 Done。
    let fresh = VideoState::default();
    assert!(!fresh.done_for(&item_id, "v1", true));
    assert!(!done_status_visible(
        fresh.done_for(&item_id, "v1", true),
        false
    ));
    // 4) 其他 active/failed 任务不受关闭完成卡影响；新下载/删除会清掉旧完成记录。
    state.orb.start_task(
        "cap_other".into(),
        "v2".into(),
        "其他".into(),
        false,
        None,
        now,
    );
    state
        .orb
        .mark_failed("cap_other", "v2", "网络中断".into(), now);
    state.orb.dismiss_card();
    assert_eq!(state.orb.tasks.len(), 1);
    assert!(state.orb.tasks[0].is_failed());
    assert!(state.done_for(&item_id, "v1", true));
    state.clear_attempt_marks(&item_id, "v1", true);
    assert!(!state.done_for(&item_id, "v1", true));
    state.mark_completed(&item_id, "v1");
    state.clear_pending_if_in(&[item_id.clone()]);
    assert!(!state.done_for(&item_id, "v1", true));
}

#[::core::prelude::v1::test]
fn inline_video_state_handlers_refresh_reader_text_view() {
    fn source(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    fn fn_block<'a>(src: &'a str, signature: &str) -> &'a str {
        let ix = src
            .find(signature)
            .unwrap_or_else(|| panic!("missing {signature}"));
        let rest = &src[ix..];
        let end = rest[1..]
            .find("\n    pub(crate) fn ")
            .or_else(|| rest[1..].find("\n    pub fn "))
            .or_else(|| rest[1..].find("\n    fn "))
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        &rest[..end]
    }
    fn from_marker<'a>(src: &'a str, marker: &str, next: &str) -> &'a str {
        let ix = src
            .find(marker)
            .unwrap_or_else(|| panic!("missing {marker}"));
        let rest = &src[ix..];
        let end = rest[1..].find(next).map(|i| i + 1).unwrap_or(rest.len());
        &rest[..end]
    }

    let layout = source("app/layout.rs");
    let refresh_helper = from_marker(&layout, "fn refresh_video_ui", "\n    }");
    assert!(refresh_helper.contains("notify_reader_text_view(cx)"));
    assert!(refresh_helper.contains("cx.notify()"));

    let messages = source("app/messages_video.rs");
    assert!(
        fn_block(&messages, "fn handle_video_download_progress").contains("refresh_video_ui(cx)"),
        "下载进度必须刷新原位控制条/状态行"
    );
    let done_fn = fn_block(&messages, "fn handle_video_download_done");
    let done_err = done_fn
        .split_once("Err(message) =>")
        .map(|(_, tail)| tail)
        .expect("missing Err branch");
    assert!(
        done_err.contains("refresh_video_ui(cx)"),
        "失败/取消分支必须刷新原位状态行"
    );

    let notices = source("app/notices_and_capture.rs");
    assert!(fn_block(&notices, "pub fn start_video_download_at").contains("refresh_video_ui(cx)"));
    assert!(fn_block(&notices, "pub fn cancel_video_download_at").contains("refresh_video_ui(cx)"));

    let actions = source("app/video_actions.rs");
    let ipc = fn_block(&actions, "fn handle_video_ipc_event");
    let progress = from_marker(ipc, "self.video.playback_sec = sec;", "VideoIpcEvent::Meta");
    assert!(
        progress.contains("refresh_video_ui(cx)"),
        "播放进度 IPC 必须刷新原位控制条"
    );
    let state = from_marker(
        ipc,
        "self.video.playback_playing = playing;",
        "VideoIpcEvent::Paused",
    );
    assert!(
        state.contains("refresh_video_ui(cx)"),
        "播放/暂停 IPC 必须刷新原位控制条图标"
    );
    let prefs = from_marker(
        ipc,
        "self.apply_video_playback_prefs(volume, muted, rate_x100);",
        "VideoIpcEvent::ToggleLightbox",
    );
    assert!(
        prefs.contains("refresh_video_ui(cx)"),
        "音量/静音偏好回包必须刷新原位音量图标"
    );
    let chrome = source("ui/video/inline_chrome.rs");
    let volume = from_marker(
        &chrome,
        "app.apply_video_playback_prefs(volume, !current_muted, rate);",
        "}",
    );
    assert!(
        volume.contains("refresh_video_ui(cx)"),
        "未播放时切换音量/静音也必须刷新原位图标"
    );
}

#[::core::prelude::v1::test]
fn multi_video_completion_records_are_slot_scoped() {
    let item_id = "cap_multi_done".to_string();
    let mut state = VideoState::default();

    // ① v1 显式键完成 → 开始/重试 v2 不清 v1。
    state.mark_completed(&item_id, "v1");
    state.clear_attempt_marks_for_start(&item_id, "v2", Some("v1"));
    assert!(
        state.done_for(&item_id, "v1", true),
        "开始/重试 v2 后 v1 仍应保持 Done"
    );
    assert!(!state.done_for(&item_id, "v2", false));

    // ② v1 以空键完成（同时带实际 ID 别名）→ 开始 v2 同样不破坏 v1。
    state.mark_completed(&item_id, "");
    state.clear_attempt_marks_for_start(&item_id, "v2", Some("v1"));
    assert!(state.done_for(&item_id, "v1", true));
    assert!(state.completed.contains(&(item_id.clone(), String::new())));
    // 开始首条 v1（无论显式键还是空键）同时清掉 (id,"") 与 (id,"v1") 两个别名。
    state.clear_attempt_marks_for_start(&item_id, "v1", Some("v1"));
    assert!(!state.done_for(&item_id, "v1", true));
    assert!(!state.completed.contains(&(item_id.clone(), String::new())));
    state.mark_completed(&item_id, "v1");
    state.mark_completed(&item_id, "");
    state.clear_attempt_marks_for_start(&item_id, "", Some("v1"));
    assert!(!state.done_for(&item_id, "v1", true));
    assert!(!state.completed.contains(&(item_id.clone(), String::new())));

    // ③ 删除 v2 只清 v2，保留 v1（含空键别名）。
    state.mark_completed(&item_id, "v1");
    state.mark_completed(&item_id, "");
    state.mark_completed(&item_id, "v2");
    state.clear_deleted_done_slot(&item_id, "v2", Some("v1"));
    assert!(state.done_for(&item_id, "v1", true));
    assert!(state.completed.contains(&(item_id.clone(), String::new())));
    assert!(!state.done_for(&item_id, "v2", false));

    // ④ 删除 v1 后清除 v1 与空键别名，不再显示 Done；v2 不受影响。
    state.mark_completed(&item_id, "v2");
    state.mark_completed(&item_id, "v1");
    state.mark_completed(&item_id, "");
    state.clear_deleted_done_slot(&item_id, "v1", Some("v1"));
    assert!(!state.done_for(&item_id, "v1", true));
    assert!(!state.done_for(&item_id, "v1", false));
    assert!(!state.completed.contains(&(item_id.clone(), String::new())));
    assert!(state.done_for(&item_id, "v2", false), "删除 v1 不影响 v2");

    // ⑤ 解析不到实际槽位（空串）时不得扩大清理范围，所有完成记录保持不变。
    state.mark_completed(&item_id, "v1");
    state.clear_deleted_done_slot(&item_id, "", Some("v1"));
    assert!(state.done_for(&item_id, "v1", true));
    assert!(state.done_for(&item_id, "v2", false));
}

#[::core::prelude::v1::test]
fn start_download_and_delete_cleanup_are_slot_scoped_in_source() {
    fn read(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    let notices = read("app/notices_and_capture.rs");
    assert!(
        notices.contains(
            "clear_attempt_marks_for_start(&id, &key_video_id, first_video_id.as_deref())"
        ),
        "开始下载必须走按槽位隔离的尝试标记清理"
    );
    let messages = read("app/messages_video.rs");
    assert!(
        !messages.contains("completed.retain(|(iid, _)| iid != &id)"),
        "删除单个本地视频不得整条清空完成记录"
    );
    assert!(
        messages.contains("clear_deleted_done_slot("),
        "删除本地视频必须按实际被删槽位清完成记录"
    );
    assert!(
        messages.contains("deleted.video_id") && messages.contains("deleted.first_video_id"),
        "删除回调必须直接使用后台回传的实际被删槽位与首条槽位"
    );
    assert!(
        !messages.contains("backend.item(&id)"),
        "删除回调不得读取删除后的 item 反推默认槽位"
    );
    let actions = read("app/video_actions.rs");
    let delete_fn = actions
        .split_once("fn delete_local_video_keep_poster")
        .map(|(_, tail)| tail)
        .and_then(|tail| tail.split_once("\n    pub(crate) fn "))
        .map(|(body, _)| body)
        .expect("missing delete_local_video_keep_poster");
    assert!(
        delete_fn.contains("refresh_video_ui(cx)"),
        "停用活跃视频后必须刷新原位控制条"
    );
}

#[::core::prelude::v1::test]
fn default_local_video_delete_uses_backend_returned_slot_for_completion() {
    use fullfold_core::Backend;

    fn find_item_json(root: &std::path::Path) -> std::path::PathBuf {
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().and_then(|n| n.to_str()) == Some("item.json") {
                    return path;
                }
            }
        }
        panic!("item.json not found under {}", root.display());
    }

    fn seed_multi_video(
        root: &std::path::Path,
        files: [Option<&[u8]>; 2],
    ) -> (fullfold_core::Fullfold, String, std::path::PathBuf) {
        let _ = std::fs::remove_dir_all(root);
        let backend = fullfold_core::Fullfold::open(root).unwrap();
        let saved = backend
            .save_video_clipping(&fullfold_core::video::VideoClippingRequest {
                page_url: "https://x.com/alice/status/888".to_string(),
                media_url: None,
                title: "多视频槽位".to_string(),
                poster: None,
                platform: Some("x".to_string()),
                captured_at: None,
                duration_ms: Some(5_000),
                expected_bytes: None,
                tags: Vec::new(),
                folders: Vec::new(),
                private_url: None,
            })
            .unwrap();
        let item_json_path = find_item_json(root);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&item_json_path).unwrap()).unwrap();
        let base = json["videos"][0].clone();
        let make_slot = |id: &str, bytes: Option<&[u8]>| {
            let mut slot = base.clone();
            slot["id"] = serde_json::Value::String(id.to_string());
            slot["file"] = match bytes {
                Some(_) => serde_json::Value::String(format!("files/videos/{id}.mp4")),
                None => serde_json::Value::Null,
            };
            slot["bytes"] = serde_json::Value::from(bytes.map_or(0, |b| b.len() as u64));
            slot
        };
        json["videos"] =
            serde_json::Value::Array(vec![make_slot("v1", files[0]), make_slot("v2", files[1])]);
        std::fs::write(&item_json_path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
        let item_dir = item_json_path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(item_dir.join("files/videos")).unwrap();
        for (vid, bytes) in [("v1", files[0]), ("v2", files[1])] {
            if let Some(bytes) = bytes {
                std::fs::write(item_dir.join(format!("files/videos/{vid}.mp4")), bytes).unwrap();
            }
        }
        (backend, saved.id, item_dir)
    }

    let root =
        std::env::temp_dir().join(format!("fullfold-video-delete-slot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    // ① 阅读器未匹配（纯后台/状态行为）：v1、v2 均完成就绪，video_id=None 默认删 v1；
    //    只清 v1，v2 完成记录保留且本地文件仍就绪。
    let (backend, item_id, item_dir) =
        seed_multi_video(&root.join("both"), [Some(b"v1-bytes"), Some(b"v2-bytes!")]);
    let mut state = VideoState::default();
    state.mark_completed(&item_id, "v1");
    state.mark_completed(&item_id, "v2");
    let deleted = backend.delete_video_file(&item_id, None).unwrap();
    assert_eq!(deleted.video_id, "v1", "后台默认应删第一个有文件的 v1");
    assert_eq!(deleted.first_video_id, "v1");
    assert!(!item_dir.join("files/videos/v1.mp4").exists());
    let v2_path = item_dir.join("files/videos/v2.mp4");
    assert!(v2_path.is_file());
    let first = (!deleted.first_video_id.is_empty()).then_some(deleted.first_video_id.as_str());
    state.clear_deleted_done_slot(&item_id, &deleted.video_id, first);
    assert!(
        !state.done_for(&item_id, "v1", true),
        "实际被删的 v1 不再 Done"
    );
    assert!(state.done_for(&item_id, "v2", false), "v2 完成记录保留");
    assert!(
        v2_path.is_file() && backend.video_state(&item_id).unwrap().ready,
        "v2 仍 ready，原位应继续显示 Done"
    );

    // ② 仅第二槽有文件：None 默认回退删 v2，只清 v2，v1 记录不被误清。
    let (backend, item_id, item_dir) =
        seed_multi_video(&root.join("second_only"), [None, Some(b"v2-bytes!")]);
    let mut state = VideoState::default();
    state.mark_completed(&item_id, "v1");
    state.mark_completed(&item_id, "v2");
    let deleted = backend.delete_video_file(&item_id, None).unwrap();
    assert_eq!(deleted.video_id, "v2", "仅第二槽有文件时必须回退删除 v2");
    assert_eq!(deleted.first_video_id, "v1");
    assert!(!item_dir.join("files/videos/v2.mp4").exists());
    state.clear_deleted_done_slot(&item_id, &deleted.video_id, Some(&deleted.first_video_id));
    assert!(!state.done_for(&item_id, "v2", false));
    assert!(
        state.done_for(&item_id, "v1", true),
        "v1 完成记录不得被误清"
    );

    // ③ 显式 Some("v2")：只删 v2，v1 仍 done_for && ready。
    let (backend, item_id, item_dir) = seed_multi_video(
        &root.join("explicit"),
        [Some(b"v1-bytes"), Some(b"v2-bytes!")],
    );
    let mut state = VideoState::default();
    state.mark_completed(&item_id, "v1");
    state.mark_completed(&item_id, "v2");
    let deleted = backend.delete_video_file(&item_id, Some("v2")).unwrap();
    assert_eq!(deleted.video_id, "v2");
    assert_eq!(deleted.first_video_id, "v1");
    let v1_path = item_dir.join("files/videos/v1.mp4");
    assert!(v1_path.is_file() && !item_dir.join("files/videos/v2.mp4").exists());
    state.clear_deleted_done_slot(&item_id, &deleted.video_id, Some(&deleted.first_video_id));
    assert!(!state.done_for(&item_id, "v2", false));
    assert!(
        state.done_for(&item_id, "v1", true) && v1_path.is_file(),
        "显式删除 v2 后 v1 仍 done_for && ready"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn playing_host_bar_restores_stop_and_more_without_second_bar() {
    fn source(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    fn fn_block<'a>(src: &'a str, signature: &str) -> &'a str {
        let ix = src
            .find(signature)
            .unwrap_or_else(|| panic!("missing {signature}"));
        let rest = &src[ix..];
        let end = rest[1..]
            .find("\n    pub(crate) fn ")
            .or_else(|| rest[1..].find("\n    pub fn "))
            .or_else(|| rest[1..].find("\n    fn "))
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        &rest[..end]
    }
    let bar = source("ui/video/inline_chrome.rs");
    let menu = format!(
        "{}\n{}",
        source("ui/overlay/menu.rs"),
        source("ui/overlay/inline_video_menu.rs")
    );
    assert!(!bar.contains("rv:stop:{item_id}:{vid}"));
    assert!(menu.contains("收起播放器") && menu.contains("ctx:iv:stop"));
    assert!(
        menu.contains("stop_inline_video_for_action"),
        "收起播放器必须按当前活跃视频目标停播"
    );
    assert!(!source("ui/video/lightbox.rs").contains("vlb:err-close"));
    assert!(bar.contains("show_maximize && !in_lightbox"));
    assert!(
        bar.contains("rv:more:{item_id}:{vid}"),
        "播放态必须恢复更多/菜单入口"
    );
    assert!(
        bar.contains("open_inline_video_context_menu"),
        "更多入口必须打开原有视频菜单"
    );
    assert!(
        menu.contains("deactivate_video();") && menu.contains("refresh_video_ui(cx);"),
        "收起播放器必须停播并刷新列表/状态"
    );
    assert!(!bar.contains("render_ready_bar"), "不得恢复第二条控制条");
}

#[test]
fn failure_cards_offer_retry_and_open_page_and_cancel_is_structured() {
    fn source(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    fn fn_block<'a>(src: &'a str, signature: &str) -> &'a str {
        let ix = src
            .find(signature)
            .unwrap_or_else(|| panic!("missing {signature}"));
        let rest = &src[ix..];
        let end = rest[1..]
            .find("\n    pub(crate) fn ")
            .or_else(|| rest[1..].find("\n    pub fn "))
            .or_else(|| rest[1..].find("\n    fn "))
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        &rest[..end]
    }
    let task = source("ui/video/task_ui.rs");
    let failure = task
        .split_once("else if let Some(kind) = failure_kind")
        .map(|(_, tail)| tail)
        .and_then(|tail| tail.split_once("else if is_done"))
        .map(|(block, _)| block)
        .expect("failure card block");
    assert!(failure.contains("vtask:retry:"), "失败卡必须始终提供重试");
    assert!(
        failure.contains("vtask:open:"),
        "失败卡有原网页时必须提供打开原网页"
    );
    assert!(failure.contains("vtask:later:"), "失败卡保留稍后只收起入口");
    assert!(
        !failure.contains("} else {\n                let retry_key"),
        "重试不能再被放进与打开原网页互斥的分支"
    );

    let messages = source("app/messages_video.rs");
    let done_fn = fn_block(&messages, "fn handle_video_download_done");
    assert!(
        !done_fn.contains("message.contains"),
        "取消判定禁止依赖界面语言文案"
    );
    assert!(done_fn.contains("if cancelled {"), "取消必须走结构化标志");
    let ops = source("bg/video_ops.rs");
    assert!(
        ops.contains("fullfold_core::video::VideoError::Cancelled") && ops.contains("cancelled,"),
        "后台必须按结构化取消错误回传 cancelled"
    );
    let proto = source("bg/protocol_msgs.rs");
    assert!(
        proto.contains("cancelled: bool"),
        "下载完成消息必须携带结构化取消位"
    );

    let guard = source("ui/video/close_guard.rs");
    assert!(
        !guard.contains(".max(self.video.close_guard_count)"),
        "退出守护不得复用可能过时的旧数量"
    );
    assert!(
        guard.contains("tasks.len().max(1)")
            && guard.contains("self.video.close_guard_count = count;"),
        "退出守护必须按即时活跃任务集合同步计数"
    );
}


#[::core::prelude::v1::test]
fn video_scroll_ipc_is_parsed_clamped_and_rejects_invalid_payloads() {
    use crate::platform::webview::{VideoIpcEvent, VideoPage, VideoPlayerOptions};
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-scroll","video_id":"v1","dy":-37.5}"#
        ),
        Some(VideoIpcEvent::Scroll {
            video_id: "v1".into(),
            delta_y: -37.5,
        }),
        "宿主必须能收到视频页回传的滚动增量"
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-scroll","video_id":"v1","dy":99999}"#
        ),
        Some(VideoIpcEvent::Scroll {
            video_id: "v1".into(),
            delta_y: 2000.0,
        }),
        "单次滚动增量必须有上限，避免异常输入把正文甩飞"
    );
    for bad in [
        r#"{"type":"video-scroll","video_id":"v1"}"#,
        r#"{"type":"video-scroll","dy":10}"#,
        r#"{"type":"video-scroll","video_id":"../bad","dy":10}"#,
        r#"{"type":"video-scroll","video_id":"v1","dy":"10"}"#,
    ] {
        assert_eq!(
            crate::platform::webview::parse_video_ipc_message(bad),
            None,
            "非法滚动消息必须被忽略：{bad}"
        );
    }

    let html = crate::platform::webview::video_player::render_player_html(
        &VideoPage {
            video_id: "v1".into(),
            file: "videos/v1.mp4".into(),
            poster: None,
            title: "示例".into(),
            autoplay: false,
            resume_ms: None,
            is_gif: false,
            native_controls: true,
        },
        &VideoPlayerOptions::default(),
        7,
        true,
    );
    assert!(
        !html.contains("#0e1014"),
        "播放页不得再铺深色底，否则黑线/底色环会重新出现"
    );
    assert!(
        html.contains("background:transparent"),
        "视频页底色必须透明，交给 GPUI 外框统一填充"
    );
    for expected in ["syncFit", "objectFit", "addEventListener('wheel'", "video-scroll", "preventDefault"] {
        assert!(html.contains(expected), "播放页应包含 {expected}");
    }
}

#[::core::prelude::v1::test]
fn download_done_uses_real_poster_files_and_refreshes_list_reader_cover() {
    fn read_source(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    fn fn_block<'a>(src: &'a str, signature: &str) -> &'a str {
        let ix = src
            .find(signature)
            .unwrap_or_else(|| panic!("missing {signature}"));
        let rest = &src[ix..];
        let end = rest[1..]
            .find("\n    pub(crate) fn ")
            .or_else(|| rest[1..].find("\n    pub fn "))
            .or_else(|| rest[1..].find("\n    fn "))
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        &rest[..end]
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("files/videos")).unwrap();
    let poster_path = dir.join("files/videos/v1.jpg");
    image::RgbImage::from_pixel(1920, 1080, image::Rgb([40, 80, 120]))
        .save(&poster_path)
        .unwrap();
    let poster_rel = crate::ui::video::poster::downloaded_video_poster_rel(Some(dir), "v1", None);
    assert_eq!(poster_rel.as_deref(), Some("files/videos/v1.jpg"));
    let cover_rel = crate::ui::video::poster::downloaded_cover_rel(Some(dir), "v1", None, None);
    assert_eq!(cover_rel.as_deref(), Some("files/videos/v1.jpg"));
    // 真实 WebP 封面同样可被回执识别，绝不只认 cover.jpg。
    std::fs::write(dir.join("files/videos/v2.webp"), b"RIFF-static-cover").unwrap();
    assert_eq!(
        crate::ui::video::poster::downloaded_cover_rel(
            Some(dir),
            "v2",
            Some("files/videos/v2.webp"),
            None
        )
        .as_deref(),
        Some("files/videos/v2.webp")
    );
    // 后台回执的条目封面（捕获期派生哈希名）优先，且按磁盘实文件核对。
    std::fs::write(dir.join("files/cover-abc.webp"), b"cover").unwrap();
    assert_eq!(
        crate::ui::video::poster::downloaded_cover_rel(
            Some(dir),
            "v1",
            None,
            Some("files/cover-abc.webp")
        )
        .as_deref(),
        Some("files/cover-abc.webp")
    );
    // 旧条目固定封面文件名也按真实扩展名识别，不只认 cover.jpg。
    std::fs::write(dir.join("files/cover.webp"), b"cover").unwrap();
    assert_eq!(
        crate::ui::video::poster::downloaded_cover_rel(Some(dir), "v9", None, None).as_deref(),
        Some("files/cover.webp")
    );
    // 阅读器解析命中真实抽帧封面，并按真实封面宽高/比例显示。
    let v1 = crate::api::ItemVideo {
        id: "v1".into(),
        ..Default::default()
    };
    let resolved = crate::ui::video::poster::resolve_video_poster_for_item(
        Some(dir),
        None,
        Some(&v1),
        None,
        None,
    );
    assert_eq!(resolved.as_deref(), Some(poster_path.as_path()));
    let dims = probe_poster_dimensions(&poster_path).expect("读取封面宽高");
    assert_eq!(dims, (1920, 1080));
    assert_eq!(aspect_label(dims.0, dims.1), "16:9");

    // 源码契约：完成回调按实际落盘封面刷新列表并驱逐旧缩略图，不含硬编码 cover.jpg。
    let messages = read_source("app/messages_video.rs");
    let done = fn_block(&messages, "fn handle_video_download_done");
    assert!(!done.contains("with_file_name(\"cover.jpg\")"));
    assert!(!done.contains("\"files/cover.jpg\""));
    assert!(done.contains("downloaded_video_poster_rel"));
    assert!(done.contains("downloaded_cover_rel"));
    assert!(done.contains("evict_item"));
    assert!(done.contains("slot.has_cover = true"));
}
