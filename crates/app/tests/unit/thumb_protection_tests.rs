//! 可见缩略图保护区、切空间滚动恢复与紧凑布局快照回归（无 GPUI 窗口）。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use crate::api::{ItemKind, ItemSummary};
use crate::state::collection::{
    CollectionState, ListChange, apply_list_update, layout_snapshot, mark_items_read,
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
        tags: vec!["tag-a".to_string()],
        palette: vec!["#112233".to_string()],
        source_url: None,
        author: None,
        excerpt: Some("摘要".to_string()),
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        read: false,
        highlight_count: 0,
        has_cover: true,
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
fn bounded_protected_paths_keep_first_visible_items_in_order() {
    let paths: Vec<PathBuf> = (0..80)
        .map(|i| PathBuf::from(format!("/cache/thumb-{i}.jpg")))
        .collect();
    let bounded = super::bounded_protected_thumb_paths(paths, super::PROTECTED_THUMB_MAX);
    assert_eq!(bounded.len(), super::PROTECTED_THUMB_MAX);
    // 必须保留最先（最靠上/靠左）的可见项，绝不因 pop_front 丢掉队首。
    assert_eq!(bounded.front(), Some(&PathBuf::from("/cache/thumb-0.jpg")));
    assert_eq!(bounded.back(), Some(&PathBuf::from("/cache/thumb-63.jpg")));
    assert!(!bounded.contains(&PathBuf::from("/cache/thumb-64.jpg")));

    // 重复路径保留首次出现顺序，不把旧项挤到队尾。
    let dedup = super::bounded_protected_thumb_paths(
        vec![
            PathBuf::from("/a.jpg"),
            PathBuf::from("/b.jpg"),
            PathBuf::from("/a.jpg"),
            PathBuf::from("/c.jpg"),
        ],
        2,
    );
    let dedup: Vec<PathBuf> = dedup.into_iter().collect();
    assert_eq!(
        dedup,
        vec![PathBuf::from("/a.jpg"), PathBuf::from("/b.jpg")]
    );
}

#[::core::prelude::v1::test]
fn visible_row_range_tracks_current_scroll_offset() {
    let heights = vec![100.0, 100.0, 100.0, 100.0, 100.0];
    assert_eq!(super::visible_row_range(&heights, 0.0, 200.0), 0..2);
    assert_eq!(super::visible_row_range(&heights, 150.0, 200.0), 1..4);
    assert_eq!(super::visible_row_range(&heights, 500.0, 200.0), 5..5);
    // 负/非有限偏移按顶部处理，不 panic。
    assert_eq!(super::visible_row_range(&heights, -50.0, 100.0), 0..1);
    assert_eq!(super::visible_row_range(&heights, f32::NAN, 100.0), 5..5);
}

#[::core::prelude::v1::test]
fn clear_protection_state_zeroes_old_surface_paths_immediately() {
    let mut protected = VecDeque::from([PathBuf::from("/gallery/512-a.jpg"), PathBuf::from("/gallery/512-b.jpg")]);
    let mut frame = vec![PathBuf::from("/gallery/frame.jpg")];
    let mut dirty = true;
    assert!(super::clear_protection_state(&mut protected, &mut frame, &mut dirty));
    assert!(protected.is_empty(), "离开表面时旧保护区必须立即归零");
    assert!(frame.is_empty());
    assert!(!dirty);
    assert!(!super::clear_protection_state(&mut protected, &mut frame, &mut dirty));
}

#[::core::prelude::v1::test]
fn gallery_to_clips_and_back_restores_offset_on_first_frame_without_relayout() {
    // 10k 项 Gallery 切到 Clips 再切回：空间快照命中时首帧直接应用 saved_offset，
    // 不出现 offset=0 的顶部帧；Query Unchanged 不触发二次重建。
    let items: Vec<ItemSummary> = (0..10_000)
        .map(|i| summary(&format!("cap_{i:05}"), ItemKind::Image))
        .collect();
    let ten_k = Rc::new(items);
    let mut collection = CollectionState::empty_for_test();
    collection.items = ten_k.clone();
    collection.base_items = ten_k;
    collection.base_total = 10_000;
    collection.applied_query_key = "gallery-key".to_string();
    collection.remember_space_list(crate::AppSpace::Gallery);

    // 离开 Gallery：旧可见保护区立即清零。
    let mut protected = VecDeque::from([PathBuf::from("/gallery/512-mid.jpg")]);
    let mut frame = Vec::new();
    let mut dirty = false;
    assert!(super::clear_protection_state(&mut protected, &mut frame, &mut dirty));
    assert!(protected.is_empty(), "切到 Clips 后旧 Gallery 保护区必须清零");

    // 切回 Gallery：命中空间缓存，准备恢复 4200px 滚动偏移。
    let saved_offset = 4200.0f32;
    collection.reset_scroll_pending = true;
    collection.pending_scroll_restore = Some(saved_offset);
    collection.scroll_restore_query_gen = None;
    assert!(collection.restore_space_list(crate::AppSpace::Gallery, "gallery-key"));

    collection.apply_layout_rebuild_scroll_offset();
    assert_eq!(
        collection.list_handle.offset().y.as_f32(),
        -saved_offset,
        "切回第一帧 list_handle.offset 直接等于保存偏移，零 offset=0 帧"
    );
    assert!(collection.scroll_restore_settled());
    assert!(
        !collection.query_needs_layout_reset(9, ListChange::Unchanged),
        "Query Unchanged 回包且偏移已就位时不得二次重置 layout_sig 重建整表"
    );
    // 再次应用不会再回顶到 0。
    collection.apply_layout_rebuild_scroll_offset();
    assert_eq!(collection.list_handle.offset().y.as_f32(), -saved_offset);
}

#[::core::prelude::v1::test]
fn compact_layout_snapshot_keeps_10k_items_unique_for_read_mutation() {
    let items: Vec<ItemSummary> = (0..10_000)
        .map(|i| summary(&format!("cap_{i:05}"), ItemKind::Image))
        .collect();
    let baseline = Rc::new(items.clone());
    let mut live = Rc::new(items);
    let basis = layout_snapshot(&live);
    assert_eq!(basis.len(), 10_000);
    assert_eq!(Rc::strong_count(&live), 1, "紧凑快照不得与 items 共享 Rc");

    let ptr_before = Rc::as_ptr(&live);
    mark_items_read(&mut live, &["cap_00042".to_string()], true);
    assert_eq!(Rc::strong_count(&live), 1);
    assert_eq!(Rc::as_ptr(&live), ptr_before, "唯一持有时已读更新必须零深拷贝");
    assert!(live[42].read);

    // 内容变了但布局字段一致：ContentOnly，跳过行模型重建。
    let (next, change) =
        apply_list_update(&baseline, &basis, (*live).clone(), crate::AppSpace::Gallery);
    assert_eq!(change, ListChange::ContentOnly);
    assert!(next[42].read);
    assert!(!baseline[42].read, "旧展示列表保持不可变");
    assert_eq!(Rc::strong_count(&live), 1);

    // 完全一致的再次回包：Unchanged 且复用展示 Rc，零重建。
    let (again, change) =
        apply_list_update(&next, &basis, (*next).clone(), crate::AppSpace::Gallery);
    assert_eq!(change, ListChange::Unchanged);
    assert!(Rc::ptr_eq(&again, &next));

    // 布局字段变化（尺寸）必须 Relayout。
    let mut resized = (*live).clone();
    resized[7].width = 2400;
    let (_, change) = apply_list_update(&live, &basis, resized, crate::AppSpace::Gallery);
    assert_eq!(change, ListChange::Relayout);
}
