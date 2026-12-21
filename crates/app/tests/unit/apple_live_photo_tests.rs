//! iCloud 照片实况（Live Photo）元数据、卡片角标与大图播放状态机回归。

use fullfold_core::quiet_gallery::QuietImage;
use fullfold_core::{ItemKind, ItemSummary};

use crate::state::apple_live::{
    AppleLiveClick, AppleLiveOutcome, AppleLivePhase, AppleLiveReply, AppleLiveState,
    is_library_live_photo, is_live_photo_image, live_photo_audio, media_notes_occlude_live,
    shows_card_live_badge, shows_library_card_live_badge, shows_library_live_control,
    shows_preview_live_control,
};
use crate::platform::live_photo::{FrameApplyState, LiveFrameKey};

#[test]
fn media_notes_panel_or_editor_occlude_native_live_view() {
    assert!(media_notes_occlude_live(true, false));
    assert!(media_notes_occlude_live(false, true));
    assert!(media_notes_occlude_live(true, true));
    assert!(!media_notes_occlude_live(false, false));
}

#[test]
fn live_frame_state_applies_new_layer_on_replay_and_switch_with_same_rect() {
    let mut state = FrameApplyState::default();
    let key = LiveFrameKey::new(10.0, 20.0, 300.0, 400.0, 12.0);
    let first = state.plan(key, 1, true);
    assert!(first.apply_view && first.apply_layer, "首次播放必须设置视图与层 frame");

    let again = state.plan(key, 1, true);
    assert!(!again.apply_view && !again.apply_layer, "同层同矩形不重复下发");

    // 同矩形二次播放 / 切换实况：会新建 AVPlayerLayer，必须重新给新 layer 设 frame。
    let replay = state.plan(key, 2, true);
    assert!(!replay.apply_view, "容器矩形未变无需重设 NSView frame");
    assert!(replay.apply_layer, "新 layer 代次必须设置 AVPlayerLayer frame");

    let resized = LiveFrameKey::new(10.0, 20.0, 500.0, 400.0, 12.0);
    let resize = state.plan(resized, 2, true);
    assert!(resize.apply_view && resize.apply_layer, "缩放后视图与播放层都要同步");

    let radius_only = LiveFrameKey::new(10.0, 20.0, 500.0, 400.0, 4.0);
    let rounded = state.plan(radius_only, 2, true);
    assert!(rounded.apply_view && rounded.apply_layer, "圆角变化需同步容器与播放层");

    state.reset();
    let after_parent = state.plan(radius_only, 2, true);
    assert!(after_parent.apply_view && after_parent.apply_layer, "重新挂载父视图后必须全量应用");
}

#[test]
fn live_photo_audio_follows_global_mute_and_volume_settings() {
    assert_eq!(live_photo_audio(false, 75), (false, 0.75));
    assert_eq!(live_photo_audio(true, 42), (true, 0.42));
    assert_eq!(live_photo_audio(false, 250), (false, 1.0));
}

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
    assert!(
        shows_library_card_live_badge(&live, false),
        "单选态不渲染勾选圆点，Live 角标应保留"
    );
    assert!(
        !shows_library_card_live_badge(&live, true),
        "多选态左上角让位勾选圆点"
    );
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
fn state_machine_non_click_replies_never_enter_preparing_or_playing() {
    // 纯状态机回归：验证代次/目标匹配与 reset；UI 守卫调用点需在 macOS 真机验证。
    let mut state = AppleLiveState::default();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_active_phase());
    assert!(!state.is_preparing_for("item:1", 0));
    assert!(!state.is_playing_for_generation("item:1", 0));

    // 打开 / 重开 / 初始空闲：不点击就收到 Ready 回包也必须被忽略。
    let idle_generation = state.generation();
    assert_eq!(
        state.apply_result("item:1", idle_generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_active_phase());
    assert!(!state.finish_playback("item:1", idle_generation));
    assert!(!state.drop_preparing("item:1", idle_generation));
    assert!(!state.fail_preparing("item:1", idle_generation, "x".into()));
    assert!(!state.fail_playing("item:1", idle_generation, "x".into()));
    assert_eq!(state.phase(), &AppleLivePhase::Idle);

    // 关闭 / 切图 / 切库重置后仍停在静态主图，且代次推进作废旧请求。
    state.reset();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_active_phase());

    // 只有显式点击才进入 Preparing；代次/目标不匹配不得被认作可起播态。
    let first = request_from(state.click("item:1", true));
    assert!(state.is_preparing_for("item:1", first));
    assert!(!state.is_preparing_for("item:1", first + 1));
    assert!(!state.is_preparing_for("item:2", first));
    assert!(!state.is_playing_for_generation("item:1", first));

    assert_eq!(
        state.apply_result("item:1", first, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert!(state.is_playing_for_generation("item:1", first));
    assert!(!state.is_playing_for_generation("item:1", first + 1));
    assert!(!state.is_preparing_for("item:1", first));
}

#[test]
fn state_machine_replay_switch_and_stale_generation_do_not_restart() {
    // 纯状态机回归：播放结束/切图/旧代次回包均不得重新起播；UI 守卫本身需真机复核。
    let mut state = AppleLiveState::default();

    // 播放自然结束回静态主图；重复/迟到的 Ended 与旧回包都不能重新起播。
    let played = request_from(state.click("item:1", true));
    assert_eq!(
        state.apply_result("item:1", played, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert!(state.finish_playback("item:1", played));
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_active_phase());
    assert!(!state.finish_playback("item:1", played));
    assert_eq!(
        state.apply_result("item:1", played, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);

    // 播放中切图 / 关窗：reset 后迟到同代回包作废，不会在下一张图上残留起播。
    let stale = request_from(state.click("item:1", true));
    state.reset();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_active_phase());
    assert_eq!(
        state.apply_result("item:1", stale, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(state.phase(), &AppleLivePhase::Idle);

    // 切到另一目标：必须重新点击才会进入 Preparing，旧目标回包被忽略。
    let old_gen = request_from(state.click("item:1", true));
    state.reset();
    let next_gen = request_from(state.click("item:2", true));
    assert!(next_gen > old_gen);
    assert!(state.is_preparing_for("item:2", next_gen));
    assert!(!state.is_preparing_for("item:1", old_gen));
    assert_eq!(
        state.apply_result("item:1", old_gen, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
    assert_eq!(
        state.apply_result("item:2", next_gen, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    assert_eq!(state.local_id(), Some("item:2"));
}

#[test]
fn compare_window_state_machine_resets_to_idle_after_click() {
    // 纯状态机回归：默认静态，点击后可播放，reset 后回静态且旧代次回包失效。
    // 对照窗真实失焦/关闭是否调用 reset 属于 UI 接线，需在 macOS 真机验证。
    let mut state = AppleLiveState::default();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_active_phase());

    let generation = request_from(state.click("compare-live", true));
    assert!(state.is_preparing_for("compare-live", generation));
    assert_eq!(
        state.apply_result("compare-live", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Playing
    );
    state.reset();
    assert_eq!(state.phase(), &AppleLivePhase::Idle);
    assert!(!state.is_playing_for_generation("compare-live", generation));
    assert_eq!(
        state.apply_result("compare-live", generation, AppleLiveOutcome::Ready, true),
        AppleLiveReply::Ignored
    );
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
