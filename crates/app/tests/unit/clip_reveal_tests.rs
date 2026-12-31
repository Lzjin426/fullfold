//! 事项 312：列表外跳转剪藏的一次性 reveal 生命周期回归（纯状态，不触碰 GPUI 窗口）。

use std::rc::Rc;

use crate::api::{ItemKind, ItemSummary};
use crate::state::collection::{CollectionState, RevealOutcome};
use crate::AppSpace;

fn summary(id: &str) -> ItemSummary {
    ItemSummary {
        id: id.to_string(),
        title: format!("标题 {id}"),
        kind: ItemKind::Article,
        ext: "md".to_string(),
        width: 0,
        height: 0,
        bytes: 0,
        added_at: 1,
        favorite: false,
        tags: Vec::new(),
        palette: Vec::new(),
        source_url: Some("https://example.com/clip".to_string()),
        author: None,
        excerpt: None,
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        read: false,
        highlight_count: 0,
        has_cover: false,
        platform: None,
        video_ready: false,
        site_icon: None,
        origin: None,
        rating: 0,
        is_live_photo: false,
        live_photo_video: None,
    }
}

fn clips_collection(ids: &[&str]) -> CollectionState {
    let mut collection = CollectionState::empty_for_test();
    collection.items = Rc::new(ids.iter().map(|id| summary(id)).collect());
    collection.query_key = "clips-query".to_string();
    collection.applied_query_key = "clips-query".to_string();
    collection.applied_query_gen = 1;
    collection
}

#[::core::prelude::v1::test]
fn external_reveal_waits_for_settled_list_then_fires_once() {
    let mut collection = clips_collection(&["cap_a", "cap_b", "cap_c"]);
    collection.request_reveal("cap_c".to_string(), 7);

    // 查询未落地：即便旧列表里已有目标也绝不提前在旧列表上滚动。
    assert_eq!(
        collection.resolve_reveal(7, AppSpace::Clips, false, true),
        RevealOutcome::Wait
    );
    assert!(collection.pending_reveal.is_some());

    // 列表行模型尚未重建：继续等布局。
    assert_eq!(
        collection.resolve_reveal(7, AppSpace::Clips, true, false),
        RevealOutcome::Wait
    );
    assert!(collection.pending_reveal.is_some());

    // 就绪：返回目标下标并消费请求，第二次裁决为空（一次性，不逐帧拉回）。
    assert_eq!(
        collection.resolve_reveal(7, AppSpace::Clips, true, true),
        RevealOutcome::Reveal(2)
    );
    assert!(collection.pending_reveal.is_none());
    assert_eq!(
        collection.resolve_reveal(7, AppSpace::Clips, true, true),
        RevealOutcome::Idle
    );
}

#[::core::prelude::v1::test]
fn list_interaction_and_manual_scroll_cancel_pending_reveal() {
    let mut collection = clips_collection(&["cap_a", "cap_b"]);
    collection.request_reveal("cap_b".to_string(), 3);
    // 列表内选择 / 用户手动滚动调用同一取消入口：之后即便列表就绪也不再拉回。
    collection.cancel_reveal();
    assert!(collection.pending_reveal.is_none());
    assert_eq!(
        collection.resolve_reveal(3, AppSpace::Clips, true, true),
        RevealOutcome::Idle
    );
}

#[::core::prelude::v1::test]
fn library_switch_or_leaving_clips_drops_old_reveal() {
    let mut collection = clips_collection(&["cap_a", "cap_b"]);
    collection.request_reveal("cap_b".to_string(), 7);
    // 旧库请求：库代次不匹配直接丢弃，不误滚新库。
    assert_eq!(
        collection.resolve_reveal(8, AppSpace::Clips, true, true),
        RevealOutcome::Drop
    );
    assert!(collection.pending_reveal.is_none());

    // 离开剪藏空间：旧请求作废，之后回到剪藏也不会突然跳转。
    collection.request_reveal("cap_b".to_string(), 8);
    assert_eq!(
        collection.resolve_reveal(8, AppSpace::Gallery, true, true),
        RevealOutcome::Drop
    );
    assert!(collection.pending_reveal.is_none());

    // 换库统一重置也会清理待定位请求。
    collection.request_reveal("cap_b".to_string(), 8);
    collection.reset_for_library();
    assert!(collection.pending_reveal.is_none());
}

#[::core::prelude::v1::test]
fn rapid_external_jumps_keep_only_latest_target() {
    let mut collection = clips_collection(&["cap_a", "cap_b", "cap_c"]);
    collection.request_reveal("cap_a".to_string(), 4);
    collection.request_reveal("cap_c".to_string(), 4);
    assert_eq!(
        collection.pending_reveal.as_ref().map(|r| r.id.as_str()),
        Some("cap_c")
    );
    assert_eq!(
        collection.resolve_reveal(4, AppSpace::Clips, true, true),
        RevealOutcome::Reveal(2)
    );
}

#[::core::prelude::v1::test]
fn filtered_out_or_stale_target_drops_without_late_scroll() {
    let mut collection = clips_collection(&["cap_a", "cap_b"]);
    collection.request_reveal("cap_b".to_string(), 5);
    // 新一轮查询尚未落地：旧列表仍有 cap_b，也必须等待。
    assert_eq!(
        collection.resolve_reveal(5, AppSpace::Clips, false, true),
        RevealOutcome::Wait
    );
    // 新查询落地后 cap_b 被筛选排除：丢弃旧请求，之后列表变化也不补滚。
    collection.items = Rc::new(vec![summary("cap_a")]);
    assert_eq!(
        collection.resolve_reveal(5, AppSpace::Clips, true, true),
        RevealOutcome::Drop
    );
    assert!(collection.pending_reveal.is_none());
}

#[::core::prelude::v1::test]
fn list_interactions_never_request_reveal_but_external_entries_do() {
    let item_actions = include_str!("../../src/app/item_actions.rs");
    assert!(
        !item_actions.contains("request_clip_reveal"),
        "列表内选择/滚动不得产生 reveal 请求"
    );
    assert!(
        item_actions.contains("cancel_clip_reveal"),
        "列表内选择必须取消未落地的外部 reveal"
    );
    for (path, source) in [
        ("search_panel/actions.rs", include_str!("../../src/ui/search_panel/actions.rs")),
        ("search_panel/preview.rs", include_str!("../../src/ui/search_panel/preview.rs")),
        ("app/clip_images.rs", include_str!("../../src/app/clip_images.rs")),
        ("app/messages_activity.rs", include_str!("../../src/app/messages_activity.rs")),
        ("app/video_actions.rs", include_str!("../../src/app/video_actions.rs")),
        ("ui/reader_popout/open.rs", include_str!("../../src/ui/reader_popout/open.rs")),
    ] {
        assert!(
            source.contains("request_clip_reveal")
                || source.contains("locate_clip_target_or_query"),
            "{path} 是列表外跳转入口，必须挂起统一 reveal 请求或走统一定位回退"
        );
    }
    let workspace = include_str!("../../src/ui/content/workspace.rs");
    assert!(workspace.contains("sync_pending_clip_reveal"));
    assert!(workspace.contains("cancel_clip_reveal"), "用户手动滚动/空白点击必须取消 pending reveal");
}

fn source_between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let from = source.find(start).unwrap_or_else(|| panic!("缺少片段起点：{start}"));
    let rest = &source[from + start.len()..];
    let to = rest.find(end).unwrap_or_else(|| panic!("缺少片段终点：{end}"));
    &rest[..to]
}

#[::core::prelude::v1::test]
fn external_entries_share_target_or_query_fallback() {
    let reveal = include_str!("../../src/app/clip_reveal.rs");
    let helper = source_between(
        reveal,
        "pub(crate) fn locate_clip_target_or_query(",
        "/// 列表外命中跳转前的统一筛选清理",
    );
    for marker in [
        "self.space == AppSpace::Clips",
        "self.request_clip_reveal(id);",
        "self.clear_filters_for_hit_jump();",
        "self.navigation.nav = NavSel::All;",
        "self.apply_inplace_search_text(\"\", window, cx);",
        "self.navigation.pending_panel_open = Some(id.to_string());",
        "self.set_space(AppSpace::Clips, window, cx);",
        "self.request_query(true);",
    ] {
        assert!(helper.contains(marker), "统一回退 helper 缺少：{marker}");
    }

    let activity = include_str!("../../src/app/messages_activity.rs");
    let bridge = source_between(activity, "Msg::BridgeOpenItem { id } => {", "Msg::Items(mut items) => {");
    assert!(bridge.contains("self.locate_clip_target_or_query(&id, window, cx)"));
    assert!(bridge.contains("self.open_any(ix, window, cx)"));
    assert!(
        !bridge.contains("self.space == AppSpace::Clips"),
        "扩展打开不得再只在剪藏空间挂起 reveal，Gallery 收到时也必须回退切回剪藏"
    );

    let video = include_str!("../../src/app/video_actions.rs");
    let jump = source_between(video, "pub(crate) fn jump_to_video_article(", "pub(crate) fn consume_pending_video_jump(");
    assert!(jump.contains("self.video.pending_jump_play = Some((item_id.clone(), video_id, auto_play));"));
    assert!(jump.contains("self.locate_clip_target_or_query(&item_id, window, cx)"));
    assert!(jump.contains("self.open_clip_in_pane(item_id, cx);"));
    assert!(
        !jump.contains("self.request_clip_reveal(&item_id);"),
        "视频直达目标被筛选/空间隐藏时必须走统一重查回退，不能直接挂 pending reveal 后静默 Drop"
    );

    let popout = include_str!("../../src/ui/reader_popout/open.rs");
    let locate = source_between(popout, "pub(crate) fn locate_clip_in_main(", "pub(crate) fn reader_popout_keys(");
    assert!(locate.contains("window: &mut Window"));
    assert!(locate.contains("self.locate_clip_target_or_query(id, window, cx)"));
    assert!(locate.contains("self.collection.selection = vec![id.to_string()];"));
    assert!(locate.contains("self.collection.anchor_ix = Some(ix);"));
    assert!(locate.contains("self.load_selection();"));
    assert!(locate.contains("self.open_clip_in_pane(id.to_string(), cx);"));
    assert!(locate.contains("self.navigation.pending_reader_snapshot = Some(id.to_string());"));
    assert!(locate.contains("clip.snapshot_available"));
    assert!(locate.contains("self.ensure_reader_snapshot();"));
    assert!(!locate.contains("if self.space == AppSpace::Clips"));

    let popout_window = include_str!("../../src/ui/reader_popout/window.rs");
    assert!(popout_window.contains("main.locate_clip_in_main(&id, prefer_snapshot, window, cx)"));
    let wasm_stub = include_str!("../../src/ui/reader_popout/wasm_stub.rs");
    assert!(wasm_stub.contains("_window: &mut Window"));

    let preview = include_str!("../../src/ui/search_panel/preview.rs");
    assert!(preview.contains("this.locate_clip_target_or_query(&rid_c, window, cx)"));
    let library = include_str!("../../src/app/messages_library.rs");
    assert!(library.contains("self.navigation.nav = NavSel::Archived;"));
    assert!(library.contains("self.apply_inplace_search_text(\"\", window, cx);"));
    assert!(
        library.contains("self.request_clip_reveal(&id);"),
        "剪藏配图归档回退必须重挂 reveal，避免首次查询 Drop 后不定位"
    );
    let loading = include_str!("../../src/ui/reader/loading.rs");
    assert!(loading.contains(".pending_reader_snapshot"));
    assert!(loading.contains("let want_snapshot ="));
    assert!(loading.contains("prefer_snapshot && clip.snapshot_available"));
    assert!(loading.contains("self.ensure_reader_snapshot();"));
}
