//! iCloud 照片实况（Live Photo）元数据、卡片角标与大图播放状态机回归。

use fullfold_core::quiet_gallery::QuietImage;
use fullfold_core::{ItemKind, ItemSummary};

use crate::state::apple_live::{
    AppleLiveClick, AppleLiveOutcome, AppleLivePhase, AppleLiveReply, AppleLiveState,
    is_library_live_photo, is_live_photo_image, shows_card_live_badge, shows_library_card_live_badge,
    shows_library_live_control, shows_preview_live_control,
};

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

fn request_from(click: AppleLiveClick) -> u64 {
    match click {
        AppleLiveClick::Request { generation } => generation,
        other => panic!("应进入 Preparing 请求实况，实际：{other:?}"),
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

    let generation = request_from(state.click("A/L0/1", true));
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(state.local_id(), Some("A/L0/1"));

    let reply = state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, true);
    assert_eq!(reply, AppleLiveReply::Playing);
    assert_eq!(state.phase(), &AppleLivePhase::Playing);
    assert!(state.is_playing_for("A/L0/1"));

    // 播完自动回 Idle 静态主图；代次不符或重复 ended 幂等。
    assert!(!state.finish_playback("A/L0/1", generation + 9));
    assert!(state.finish_playback("A/L0/1", generation));
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    assert!(!state.finish_playback("A/L0/1", generation));
}

#[test]
fn click_while_loading_or_playing_stops_and_discards_late_reply() {
    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    assert_eq!(state.click("A/L0/1", true), AppleLiveClick::Stopped);
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    assert!(state.generation() > generation);
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored,
        "被取消的旧代次回包不得重新拉起播放"
    );

    let next = request_from(state.click("A/L0/1", true));
    assert_eq!(
        state.apply_result("A/L0/1", next, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert_eq!(state.click("A/L0/1", true), AppleLiveClick::Stopped);
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
}

#[test]
fn gate_closed_blocks_start_and_reply_clears_preparing_without_stuck_spinner() {
    let mut blocked = AppleLiveState::default();
    assert_eq!(blocked.click("A/L0/1", false), AppleLiveClick::Blocked);
    assert_eq!(blocked.phase(), &AppleLivePhase::Idle);
    assert!(blocked.local_id().is_none());

    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    // 回包时闸门已关闭（失焦 / 静默复核 / 撤权）：不播放且清掉 Preparing。
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, false),
        AppleLiveReply::Idle
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    // 闸门恢复后可立即重新发起，不卡在加载态。
    let next = request_from(state.click("A/L0/1", true));
    assert!(next > generation);
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
}

#[test]
fn drop_preparing_cleans_loading_state_and_discards_late_reply() {
    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    assert!(state.drop_preparing("A/L0/1", generation));
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    assert!(!state.drop_preparing("A/L0/1", generation));
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
}

#[test]
fn preparing_timeout_turns_failed_only_for_current_generation() {
    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    assert!(!state.fail_preparing("A/L0/1", generation + 1, "超时".into()));
    assert!(!state.fail_preparing("A/L0/2", generation, "超时".into()));
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert!(state.fail_preparing("A/L0/1", generation, "实况加载超时，请重试".into()));
    assert_eq!(
        state.phase(),
        &AppleLivePhase::Failed("实况加载超时，请重试".into())
    );
    assert!(!state.fail_preparing("A/L0/1", generation, "重复".into()));
    // 失败后点击即可重试，旧代次迟到回包不得拉动状态。
    let retry = request_from(state.click("A/L0/1", true));
    assert!(retry > generation);
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
}

#[test]
fn switch_or_close_reset_cancels_request_and_discards_late_reply() {
    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    state.reset();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);

    let playing_gen = request_from(state.click("A/L0/1", true));
    assert_eq!(
        state.apply_result("A/L0/1", playing_gen, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    state.reset();
    assert!(!state.is_playing());
    assert!(state.local_id().is_none());
}

#[test]
fn cloud_only_and_failed_keep_static_image_and_allow_retry() {
    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::CloudOnly, true),
        AppleLiveReply::CloudOnly
    );
    assert_eq!(state.phase(), &AppleLivePhase::CloudOnly);

    // 云端降级后点击仍可重试。
    let retry_generation = request_from(state.click("A/L0/1", true));
    assert!(retry_generation > generation);
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(
        state.apply_result(
            "A/L0/1",
            retry_generation,
            AppleLiveOutcome::Failed("照片读取失败：网络错误".into()),
            true
        ),
        AppleLiveReply::Failed("照片读取失败：网络错误".into())
    );
    assert_eq!(
        state.phase(),
        &AppleLivePhase::Failed("照片读取失败：网络错误".into())
    );

    // 失败后再点重试；系统取消则干净回到 Idle 静态图。
    let cancel_generation = request_from(state.click("A/L0/1", true));
    assert_eq!(
        state.apply_result("A/L0/1", cancel_generation, AppleLiveOutcome::Canceled, true),
        AppleLiveReply::Idle
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(state.local_id().is_none());

    // 原生视图挂载/启动失败转为失败提示，保留重试。
    let playing = request_from(state.click("A/L0/1", true));
    assert_eq!(
        state.apply_result("A/L0/1", playing, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert!(state.fail_playing("A/L0/1", playing, "无法播放实况照片".into()));
    assert_eq!(
        state.phase(),
        &AppleLivePhase::Failed("无法播放实况照片".into())
    );
    assert!(!state.fail_playing("A/L0/1", playing, "重复".into()));
}

#[test]
fn stale_generation_or_other_asset_reply_is_ignored() {
    let mut state = AppleLiveState::default();
    let generation = request_from(state.click("A/L0/1", true));
    assert_eq!(
        state.apply_result("A/L0/2", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(
        state.apply_result("A/L0/1", generation + 7, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Preparing);
    assert_eq!(
        state.apply_result("A/L0/1", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
}

fn library_item(kind: ItemKind, live: bool, video: Option<&str>) -> ItemSummary {
    ItemSummary {
        id: "item-1".into(),
        title: "实况".into(),
        kind,
        ext: "heic".into(),
        width: 10,
        height: 10,
        bytes: 1,
        added_at: 0,
        favorite: false,
        tags: Vec::new(),
        palette: Vec::new(),
        source_url: None,
        author: None,
        excerpt: None,
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        read: true,
        highlight_count: 0,
        has_cover: false,
        platform: None,
        video_ready: false,
        site_icon: None,
        origin: None,
        rating: 0,
        is_live_photo: live,
        live_photo_video: video.map(str::to_string),
    }
}

#[test]
fn library_live_predicates_cover_image_card_and_control_only_for_live_images() {
    let live = library_item(ItemKind::Image, true, Some("files/live.mov"));
    let missing = library_item(ItemKind::Image, true, None);
    let plain = library_item(ItemKind::Image, false, None);
    let video = library_item(ItemKind::Video, true, Some("files/live.mov"));

    assert!(is_library_live_photo(&live));
    assert!(shows_library_live_control(&live));
    assert!(shows_library_card_live_badge(&live, false));
    assert!(!shows_library_card_live_badge(&live, true), "选中态让位勾选圆点");
    // 缺伴生视频仍保留实况标识与入口，点击后再降级提示并可重试。
    assert!(is_library_live_photo(&missing));
    assert!(shows_library_live_control(&missing));
    assert!(!is_library_live_photo(&plain));
    assert!(!shows_library_live_control(&plain));
    assert!(!shows_library_card_live_badge(&plain, false));
    assert!(!is_library_live_photo(&video));
    assert!(!shows_library_live_control(&video));
}

#[test]
fn library_and_apple_live_share_one_state_machine_with_distinct_keys() {
    let mut state = AppleLiveState::default();
    let apple_gen = request_from(state.click("A/L0/1", true));
    assert_eq!(state.local_id(), Some("A/L0/1"));
    assert_eq!(
        state.apply_result("A/L0/1", apple_gen, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert!(state.finish_playback("A/L0/1", apple_gen));

    // 主图库以 item:<id> 作为 key，与 Apple local_id 共用同一套代次/终态语义。
    let lib_gen = request_from(state.click("item:item-1", true));
    assert_eq!(state.local_id(), Some("item:item-1"));
    assert_eq!(
        state.apply_result("item:item-1", lib_gen, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert!(state.is_playing_for("item:item-1"));
    assert!(!state.is_playing_for("A/L0/1"));
    // 切图 / 关窗 reset 后本地实况回静态图。
    state.reset();
    assert!(!state.is_playing());
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
}
