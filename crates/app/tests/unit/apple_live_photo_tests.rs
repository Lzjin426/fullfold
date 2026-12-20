//! iCloud 照片实况（Live Photo）元数据、卡片角标与大图播放状态机回归。

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use fullfold_core::quiet_gallery::QuietImage;

use crate::platform::webview::{VideoIpcEvent, parse_video_ipc_message};
use crate::state::apple_live::{
    APPLE_LIVE_KEY_PREFIX, AppleLiveClick, AppleLiveOutcome, AppleLivePhase, AppleLiveReply,
    AppleLiveState, apple_live_video_key, is_apple_live_video_key, is_live_photo_image,
    shows_card_live_badge, shows_preview_live_control,
};
use crate::state::quiet::ApplePhotosState;
use crate::ui::overlay::live_photo::{AppleLiveSurface, apple_live_stage_rect};

fn qimage(live: bool, video: bool, source_id: &str) -> QuietImage {
    QuietImage {
        rel: "apple-photo/x".into(),
        name: "x.HEIC".into(),
        is_video: video,
        is_live_photo: live,
        source_id: source_id.into(),
        ..Default::default()
    }
}

fn export_from(click: AppleLiveClick) -> (u64, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    match click {
        AppleLiveClick::Export {
            generation,
            cancel,
        } => (generation, cancel),
        other => panic!("应进入 Preparing 导出，实际：{other:?}"),
    }
}

#[test]
fn live_metadata_predicates_show_card_badge_and_preview_control_only_for_live_photos() {
    let live = qimage(true, false, "A/L0/1");
    let plain = qimage(false, false, "A/L0/2");
    let video = qimage(true, true, "A/L0/3");
    let non_apple = qimage(true, false, "");

    assert!(is_live_photo_image(&live));
    assert!(shows_card_live_badge(&live, false));
    assert!(
        !shows_card_live_badge(&live, true),
        "选中态左上角让位勾选圆点，Live 角标不得与多选框重叠"
    );
    assert!(!shows_card_live_badge(&plain, false));
    assert!(!is_live_photo_image(&video));
    assert!(!shows_card_live_badge(&video, false));
    assert!(!shows_card_live_badge(&plain, true));

    assert!(shows_preview_live_control(&live));
    assert!(!shows_preview_live_control(&plain));
    assert!(!shows_preview_live_control(&video));
    assert!(!shows_preview_live_control(&non_apple));
}

#[test]
fn live_state_defaults_to_static_then_prepares_plays_and_returns_to_idle_on_end() {
    let mut state = AppleLiveState::default();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    assert!(state.playing_path().is_none());

    let (generation, cancel) = export_from(state.click("A/L0/1", None, true));
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(state.local_id(), Some("A/L0/1"));
    assert!(!cancel.load(Ordering::Relaxed));

    let path = PathBuf::from("/tmp/cache/apple-photos/live/a.mov");
    let reply = state.apply_result(
        "A/L0/1",
        generation,
        AppleLiveOutcome::Ready(path.clone()),
        true,
    );
    assert_eq!(reply, AppleLiveReply::Playing(path.clone()));
    assert_eq!(state.phase(), &AppleLivePhase::Playing);
    assert_eq!(state.playing_path(), Some(path.as_path()));
    assert!(state.is_playing_for("A/L0/1"));

    // 播完自动回 Idle 静态主图；重复 ended 幂等。
    assert!(state.finish_playback("A/L0/1"));
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.playing_path().is_none());
    assert!(state.local_id().is_none());
    assert!(!state.finish_playback("A/L0/1"));
}

#[test]
fn replay_reuses_existing_cache_without_new_export() {
    let mut state = AppleLiveState::default();
    let path = PathBuf::from("/tmp/cache/apple-photos/live/a.mov");
    let before = state.generation();
    match state.click("A/L0/1", Some(path.clone()), true) {
        AppleLiveClick::PlayCached(cached) => assert_eq!(cached, path),
        other => panic!("本地缓存应秒播不重下，实际：{other:?}"),
    }
    assert_eq!(state.phase(), &AppleLivePhase::Playing);
    assert_eq!(state.generation(), before + 1);
    assert!(state.finish_playback("A/L0/1"));

    // 播完再次点击仍直接复用缓存秒播，不退回 Preparing。
    match state.click("A/L0/1", Some(path.clone()), true) {
        AppleLiveClick::PlayCached(cached) => assert_eq!(cached, path),
        other => panic!("再次点击应复用缓存重播，实际：{other:?}"),
    }
    assert_eq!(state.phase(), &AppleLivePhase::Playing);
    assert_eq!(state.playing_path(), Some(path.as_path()));
}

#[test]
fn click_while_loading_or_playing_stops_and_cancels_in_flight() {
    let mut state = AppleLiveState::default();
    let (generation, cancel) = export_from(state.click("A/L0/1", None, true));
    assert!(matches!(
        state.click("A/L0/1", None, true),
        AppleLiveClick::Stopped
    ));
    assert!(cancel.load(Ordering::Relaxed), "停止加载必须置取消旗标");
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.playing_path().is_none());
    assert!(state.generation() > generation);
    assert_eq!(
        state.apply_result(
            "A/L0/1",
            generation,
            AppleLiveOutcome::Ready(PathBuf::from("/tmp/a.mov")),
            true
        ),
        AppleLiveReply::Ignored,
        "被取消的旧代次回包不得重新拉起播放"
    );

    let path = PathBuf::from("/tmp/a.mov");
    assert!(matches!(
        state.click("A/L0/1", Some(path), true),
        AppleLiveClick::PlayCached(_)
    ));
    assert!(matches!(
        state.click("A/L0/1", None, true),
        AppleLiveClick::Stopped
    ));
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.playing_path().is_none());
}

#[test]
fn gate_closed_blocks_start_and_reply_clears_preparing_without_stuck_spinner() {
    let path = PathBuf::from("/tmp/a.mov");
    let mut blocked = AppleLiveState::default();
    assert!(matches!(
        blocked.click("A/L0/1", None, false),
        AppleLiveClick::Blocked
    ));
    assert!(matches!(
        blocked.click("A/L0/1", Some(path.clone()), false),
        AppleLiveClick::Blocked
    ));
    assert_eq!(blocked.phase(), &AppleLivePhase::Idle);
    assert!(blocked.local_id().is_none());

    let mut state = AppleLiveState::default();
    let (generation, _cancel) = export_from(state.click("A/L0/1", None, true));
    // 回包时闸门已关闭（失焦 / 静默复核 / 撤权）：不播放且清掉 Preparing。
    assert_eq!(
        state.apply_result(
            "A/L0/1",
            generation,
            AppleLiveOutcome::Ready(path),
            false
        ),
        AppleLiveReply::Idle
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.playing_path().is_none());
    assert!(state.local_id().is_none());
    // 闸门恢复后可立即重新发起，不卡在加载态。
    let (next_generation, _) = export_from(state.click("A/L0/1", None, true));
    assert!(next_generation > generation);
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
}

#[test]
fn drop_live_result_cleans_preparing_on_apple_state_wrapper() {
    let mut apple = ApplePhotosState::default();
    let (generation, cancel) = export_from(apple.live.click("A/L0/1", None, true));
    assert!(apple.drop_live_result("A/L0/1", generation));
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(apple.live.phase(), &AppleLivePhase::Idle);
    assert!(apple.live.local_id().is_none());
    assert!(!apple.drop_live_result("A/L0/1", generation));
}

#[test]
fn switch_or_close_reset_cancels_request_and_discards_late_reply() {
    let mut state = AppleLiveState::default();
    let (generation, cancel) = export_from(state.click("A/L0/1", None, true));
    state.reset();
    assert!(cancel.load(Ordering::Relaxed), "切图/关窗必须取消在途导出");
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    assert_eq!(
        state.apply_result(
            "A/L0/1",
            generation,
            AppleLiveOutcome::Ready(PathBuf::from("/tmp/a.mov")),
            true
        ),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);

    let path = PathBuf::from("/tmp/a.mov");
    assert!(matches!(
        state.click("A/L0/1", Some(path), true),
        AppleLiveClick::PlayCached(_)
    ));
    state.reset();
    assert!(!state.is_playing());
    assert!(state.playing_path().is_none());
    assert!(state.local_id().is_none());
}

#[test]
fn cloud_only_and_failed_keep_static_image_and_allow_retry() {
    let mut state = AppleLiveState::default();
    let (generation, _) = export_from(state.click("A/L0/1", None, true));
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::CloudOnly, true),
        AppleLiveReply::CloudOnly
    );
    assert_eq!(state.phase(), &AppleLivePhase::CloudOnly);
    assert!(state.playing_path().is_none(), "云端降级不得残留播放路径");

    // 云端降级后点击仍可重试导出。
    let (retry_generation, _) = export_from(state.click("A/L0/1", None, true));
    assert!(retry_generation > generation);
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(
        state.apply_result(
            "A/L0/1",
            retry_generation,
            AppleLiveOutcome::Failed("原件导出失败：网络错误".into()),
            true
        ),
        AppleLiveReply::Failed("原件导出失败：网络错误".into())
    );
    assert_eq!(
        state.phase(),
        &AppleLivePhase::Failed("原件导出失败：网络错误".into())
    );
    assert!(state.playing_path().is_none());

    // 失败后再点重试；系统取消则干净回到 Idle 静态图。
    let (cancel_generation, _) = export_from(state.click("A/L0/1", None, true));
    assert_eq!(
        state.apply_result(
            "A/L0/1",
            cancel_generation,
            AppleLiveOutcome::Canceled,
            true
        ),
        AppleLiveReply::Idle
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
}

#[test]
fn stale_generation_or_other_asset_reply_is_ignored() {
    let mut state = AppleLiveState::default();
    let (generation, _) = export_from(state.click("A/L0/1", None, true));
    let path = PathBuf::from("/tmp/a.mov");
    assert_eq!(
        state.apply_result("A/L0/2", generation, AppleLiveOutcome::Ready(path.clone()), true),
        AppleLiveReply::Ignored
    );
    assert_eq!(
        state.apply_result("A/L0/1", generation + 7, AppleLiveOutcome::Ready(path.clone()), true),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready(path.clone()), true),
        AppleLiveReply::Playing(path)
    );
}

#[test]
fn live_stage_rect_avoids_live_button_nav_and_bottom_controls() {
    // QuickLook 横图：矩形必须避开左上 Live 按钮（20..54）、左右切图与底部胶囊。
    let (x, y, w, h) = apple_live_stage_rect(AppleLiveSurface::QuickLook, 1360.0, 861.0, 1100.0, 2400, 1200)
        .expect("合法尺寸应得到舞台矩形");
    assert!(x >= 56.0, "左侧让位切图按钮：{x}");
    assert!(y >= 55.0, "顶部避开 Live / 关闭按钮：{y}");
    assert!(x + w <= 1360.0 - 56.0, "右侧让位切图按钮：{x}+{w}");
    assert!(y + h <= 861.0 - 58.0, "底部让位缩放胶囊：{y}+{h}");
    assert!((w / h - 2.0).abs() < 0.05, "保持图片原始比例：{w}x{h}");

    // 竖图在同样安全区内居中。
    let (x, y, w, h) = apple_live_stage_rect(AppleLiveSurface::QuickLook, 1360.0, 861.0, 1100.0, 1200, 1600)
        .expect("竖图应有舞台矩形");
    assert!(x >= 56.0 && y >= 55.0);
    assert!(x + w <= 1304.0 && y + h <= 803.0);
    assert!((w / h - 0.75).abs() < 0.05);
    // 与左上 Live 按钮（20..54 x 20..54）完全不相交。
    assert!(x >= 54.0 || y >= 54.0);

    // Detail 画布：左右切图按钮（12..40）与上下边缘均留出安全距离。
    let (x, y, w, h) = apple_live_stage_rect(AppleLiveSurface::Detail, 1360.0, 861.0, 1100.0, 1600, 1200)
        .expect("详情画布应得到舞台矩形");
    let canvas_h = 861.0 - 52.0 - 76.0;
    assert!(x >= 48.0 && x + w <= 1100.0 - 48.0);
    assert!(y >= 12.0 && y + h <= canvas_h - 12.0);
    assert!((w / h - 4.0 / 3.0).abs() < 0.02);
    assert!(
        apple_live_stage_rect(AppleLiveSurface::QuickLook, 0.0, 861.0, 1100.0, 1200, 800).is_none()
    );
}

#[test]
fn ended_ipc_event_and_live_key_prefix_round_trip() {
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-ended","video_id":"v0"}"#),
        Some(VideoIpcEvent::Ended {
            video_id: "v0".into()
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-ended","video_id":"../bad"}"#),
        None
    );
    let key = apple_live_video_key("A/L0/1");
    assert_eq!(key, format!("{APPLE_LIVE_KEY_PREFIX}A/L0/1"));
    assert!(is_apple_live_video_key(&key));
    assert!(!is_apple_live_video_key("apple:A/L0/1"));
    assert!(!is_apple_live_video_key("gallery:item"));
}
