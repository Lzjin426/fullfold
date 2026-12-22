//! Clips ↔ Gallery 切空间防闪烁链路的状态机回归（不触碰 GPUI 窗口）。

use std::rc::Rc;

use crate::api::{ItemKind, ItemSummary};
use crate::state::collection::{
    CollectionState, ListChange, apply_list_update, diff_items_rc, layout_snapshot, list_change,
};

fn summary(id: &str, kind: ItemKind) -> ItemSummary {
    ItemSummary {
        id: id.to_string(),
        title: format!("标题 {id}"),
        kind,
        ext: "jpg".to_string(),
        width: 1200,
        height: 800,
        bytes: 1024,
        added_at: 1,
        favorite: false,
        tags: Vec::new(),
        palette: Vec::new(),
        source_url: (kind == ItemKind::Article).then(|| "https://example.com/a".to_string()),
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

#[::core::prelude::v1::test]
fn space_cache_restores_only_matching_space_and_query() {
    let mut collection = CollectionState::empty_for_test();
    let clips = Rc::new(vec![summary("cap_clip", ItemKind::Article)]);
    collection.base_items = clips.clone();
    collection.base_total = 1;
    collection.applied_query_key = "clips-key".to_string();
    collection.remember_space_list(crate::AppSpace::Clips);

    // 切到 Gallery：没有对应缓存时必须给出空列表，绝不能沿用 Clips 的 items。
    assert!(!collection.restore_space_list(crate::AppSpace::Gallery, "gallery-key"));
    assert!(collection.base_items.is_empty(), "首帧不得把上一空间条目带进 Gallery");
    assert_eq!(collection.base_total, 0);
    assert!(collection.applied_query_key.is_empty(), "恢复未命中必须清掉旧 applied_query_key");

    // 切回 Clips 且查询键一致：同步恢复 Clips 自己的列表。
    assert!(collection.restore_space_list(crate::AppSpace::Clips, "clips-key"));
    assert_eq!(collection.base_items.len(), 1);
    assert_eq!(collection.base_items[0].id, "cap_clip");
    assert_eq!(collection.applied_query_key, "clips-key");

    // 筛选/排序变化导致查询键不一致时不得展示旧结果。
    assert!(!collection.restore_space_list(crate::AppSpace::Clips, "clips-key-other"));
    assert!(collection.base_items.is_empty());
    assert!(collection.applied_query_key.is_empty());
}

#[::core::prelude::v1::test]
fn space_cache_separates_both_spaces() {
    let mut collection = CollectionState::empty_for_test();
    collection.base_items = Rc::new(vec![summary("cap_img", ItemKind::Image)]);
    collection.base_total = 1;
    collection.applied_query_key = "gallery-key".to_string();
    collection.remember_space_list(crate::AppSpace::Gallery);

    collection.base_items = Rc::new(vec![summary("cap_clip", ItemKind::Article)]);
    collection.base_total = 1;
    collection.applied_query_key = "clips-key".to_string();
    collection.remember_space_list(crate::AppSpace::Clips);

    assert!(collection.restore_space_list(crate::AppSpace::Gallery, "gallery-key"));
    assert_eq!(collection.base_items[0].id, "cap_img");
    assert!(collection.restore_space_list(crate::AppSpace::Clips, "clips-key"));
    assert_eq!(collection.base_items[0].id, "cap_clip");
}

#[::core::prelude::v1::test]
fn query_diff_reuses_rc_for_same_ids_and_content() {
    let prev = Rc::new(vec![
        summary("cap_a", ItemKind::Image),
        summary("cap_b", ItemKind::Image),
    ]);
    let next = (*prev).clone();
    let (merged, change) = diff_items_rc(&prev, next, crate::AppSpace::Gallery);
    assert_eq!(change, ListChange::Unchanged);
    assert!(Rc::ptr_eq(&merged, &prev), "同 id 同内容必须沿用旧列表 Rc，不重建条目/行");

    // 仅展示字段变化（标题）不改变行高模型：走 ContentOnly，不触发 Relayout。
    let mut renamed = (*prev).clone();
    renamed[0].title = "新标题".to_string();
    let (merged, change) = diff_items_rc(&prev, renamed, crate::AppSpace::Gallery);
    assert_eq!(change, ListChange::ContentOnly);
    assert!(!Rc::ptr_eq(&merged, &prev));

    // 宽高变化会改变瀑布流行高：必须 Relayout。
    let mut resized = (*prev).clone();
    resized[1].height = 2000;
    assert_eq!(
        list_change(&prev, &resized, crate::AppSpace::Gallery),
        ListChange::Relayout
    );

    // 剪藏卡片：摘要出现会改变卡片高度，必须 Relayout；顺序变化也必须 Relayout。
    let clips_prev = vec![summary("cap_c", ItemKind::Article)];
    let mut with_excerpt = clips_prev.clone();
    with_excerpt[0].excerpt = Some("摘要".to_string());
    assert_eq!(
        list_change(&clips_prev, &with_excerpt, crate::AppSpace::Clips),
        ListChange::Relayout
    );
    let reordered = vec![
        summary("cap_b", ItemKind::Image),
        summary("cap_a", ItemKind::Image),
    ];
    assert_eq!(
        list_change(&prev, &reordered, crate::AppSpace::Gallery),
        ListChange::Relayout
    );
    assert_eq!(
        list_change(&prev, &reordered[..1], crate::AppSpace::Gallery),
        ListChange::Relayout
    );
}

#[::core::prelude::v1::test]
fn layout_diff_uses_last_rebuilt_snapshot_despite_in_place_item_mutation() {
    // 复现 VideoDownloadDone：先原地把展示列表里的视频宽高改掉（旧 rows/mason 仍按旧尺寸），
    // 随后 Query 回包带来相同的新宽高；diff 必须对照上次 rebuild_rows 的不可变快照判定
    // Relayout，而不是对照已被原地改写的 collection.items 误判为 Unchanged/ContentOnly。
    let old_item = summary("cap_video", ItemKind::Video);
    let basis = layout_snapshot(&[old_item.clone()]);
    let old_full = Rc::new(vec![old_item.clone()]);
    let mut mutated = old_item;
    mutated.width = 1920;
    mutated.height = 1080;
    mutated.has_cover = true;
    mutated.video_ready = true;
    let live = Rc::new(vec![mutated.clone()]);
    let query_items = vec![mutated];

    let (display, change) =
        apply_list_update(&live, &basis, query_items, crate::AppSpace::Gallery);
    assert_eq!(
        change,
        ListChange::Relayout,
        "尺寸/封面变化必须对照上次布局快照触发 Relayout"
    );
    assert!(Rc::ptr_eq(&display, &live), "展示内容与 live 一致时仍复用旧 Rc");

    // 首帧布局重建后快照更新为新尺寸；后续同 id 无变化回包复用 Rc 且不重建行。
    let rebuilt_basis = layout_snapshot(&display);
    let rebuilt_full = display.clone();
    let same = (*display).clone();
    let (display2, change2) =
        apply_list_update(&display, &rebuilt_basis, same, crate::AppSpace::Gallery);
    assert_eq!(change2, ListChange::Unchanged);
    assert!(Rc::ptr_eq(&display2, &display));
    assert!(Rc::ptr_eq(&display2, &rebuilt_full));

    // 对照旧基线直接比较也会识别宽高变化；同内容仍为 Unchanged。
    assert_eq!(
        list_change(&old_full, &display2, crate::AppSpace::Gallery),
        ListChange::Relayout
    );
    assert_eq!(
        list_change(&rebuilt_full, &display2, crate::AppSpace::Gallery),
        ListChange::Unchanged
    );
}

#[::core::prelude::v1::test]
fn scroll_restore_waits_for_latest_query_generation() {
    let mut collection = CollectionState::empty_for_test();
    collection.pending_scroll_restore = Some(420.0);
    collection.reset_scroll_pending = true;
    collection.arm_scroll_restore_query(7);

    assert!(!collection.scroll_restore_ready(), "查询未落地前不得消费滚动恢复");
    assert!(collection.scroll_restore_due(7));

    // 落地的是更早代际：仍不可消费，避免在旧 rows 上夹取跳动。
    collection.note_query_applied(6);
    assert!(!collection.scroll_restore_ready());

    // 等待期间又发出新查询：等待目标顺延到最新代际。
    collection.note_query_requested(8);
    collection.note_query_applied(7);
    assert!(!collection.scroll_restore_ready());
    assert!(!collection.scroll_restore_due(7));

    // 最新代际落地后才允许消费。
    collection.note_query_applied(8);
    assert!(collection.scroll_restore_ready());
    assert!(collection.scroll_restore_due(8));
    assert_eq!(collection.pending_scroll_restore, Some(420.0));

    // 未显式等待查询的普通回顶仍立即可用。
    let plain = CollectionState::empty_for_test();
    assert!(plain.scroll_restore_ready());
}
