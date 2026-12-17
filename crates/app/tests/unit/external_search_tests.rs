//! 四来源合并、来源过滤与外部条目只读边界的基础回归。

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::ExternalSearchHit;

use crate::api::{ItemKind, ItemSourceKind, ItemSummary, TagCount};
use crate::state::external_search::{
    is_external_item, is_external_item_id, merge_external_query_tags, merge_items, merge_tag_counts,
    selected_external_item, selection_has_external_ids, source_badge, source_kind_for_repo,
    source_label, summary_from_hit, ExternalSearchState,
};
use std::collections::HashMap;

fn internal(id: &str) -> ItemSummary {
    ItemSummary {
        id: id.to_string(),
        title: id.to_string(),
        kind: ItemKind::Image,
        ext: "png".into(),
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
    }
}

fn hit(kind: ExternalRepoKind, rel: &str) -> ExternalSearchHit {
    ExternalSearchHit {
        source_id: "fes_a".into(),
        repo_id: "repo-1".into(),
        repo_name: "素材库".into(),
        kind,
        root: std::path::PathBuf::from("/ext"),
        rel: rel.into(),
        name: "海边.png".into(),
        title: "海边".into(),
        folder: "旅行".into(),
        ext: "png".into(),
        tags: vec!["旅行".into()],
        mtime_ms: 1,
        bytes: 10,
        width: 0,
        height: 0,
    }
}

#[test]
fn source_kind_maps_three_external_sources_and_excludes_apple() {
    assert_eq!(
        source_kind_for_repo(ExternalRepoKind::Folder),
        Some(ItemSourceKind::Folder)
    );
    assert_eq!(
        source_kind_for_repo(ExternalRepoKind::Quiet),
        Some(ItemSourceKind::Quiet)
    );
    assert_eq!(
        source_kind_for_repo(ExternalRepoKind::Obsidian),
        Some(ItemSourceKind::Obsidian)
    );
    assert_eq!(source_kind_for_repo(ExternalRepoKind::ApplePhotos), None);
    assert_eq!(source_label(ItemSourceKind::Internal), "内部图库");
    assert_eq!(source_label(ItemSourceKind::Folder), "本机文件夹");
    assert_eq!(source_label(ItemSourceKind::Quiet), "Quiet");
    assert_eq!(source_label(ItemSourceKind::Obsidian), "Obsidian");
}

#[test]
fn external_hit_becomes_readonly_summary_with_source_and_unique_id() {
    let summary = summary_from_hit(hit(ExternalRepoKind::Quiet, "旅行/海边.png")).unwrap();
    assert!(is_external_item(&summary));
    assert!(is_external_item_id(&summary.id));
    assert_eq!(summary.id, "ext:fes_a:旅行/海边.png");
    assert_eq!(summary.kind, ItemKind::Image);
    let origin = summary.origin.unwrap();
    assert_eq!(origin.source, ItemSourceKind::Quiet);
    assert_eq!(origin.repo_name, "素材库");
    assert_eq!(source_badge(&origin), "Quiet · 素材库");
    // Apple 命中不会进入列表。
    assert!(summary_from_hit(hit(ExternalRepoKind::ApplePhotos, "a.png")).is_none());
}

#[test]
fn merge_respects_default_internal_only_tag_search_and_source_filter() {
    let base = vec![internal("cap_1")];
    let ext = vec![summary_from_hit(hit(ExternalRepoKind::Quiet, "a.png")).unwrap()];

    // 默认全部图片（外部未启用）：只看内部。
    let (items, total) = merge_items(&base, 1, &ext, &[], false, true);
    assert_eq!(items.len(), 1);
    assert_eq!(total, 1);
    assert!(items[0].origin.is_none());

    // 点标签/搜索：内部 + 外部同时展示，总数等于展示条数。
    let (items, total) = merge_items(&base, 1, &ext, &[], true, true);
    assert_eq!(items.len(), 2);
    assert_eq!(total, 2);
    assert!(items.iter().any(|i| i.origin.is_some()));

    // 按来源过滤：只选 Quiet 时隐藏内部条目，仅展示 Quiet 结果。
    let (items, total) = merge_items(
        &base,
        1,
        &ext,
        &[ItemSourceKind::Quiet],
        true,
        true,
    );
    assert_eq!(items.len(), 1);
    assert_eq!(total, 1);
    assert_eq!(
        items[0].origin.as_ref().unwrap().source,
        ItemSourceKind::Quiet
    );

    // 只选内部：隐藏外部结果。
    let (items, total) = merge_items(
        &base,
        1,
        &ext,
        &[ItemSourceKind::Internal],
        true,
        true,
    );
    assert_eq!(items.len(), 1);
    assert_eq!(total, 1);
    assert!(items[0].origin.is_none());

    // 剪藏空间永远只有内部列表，且总数仍来自内部。
    let (items, total) = merge_items(&base, 1, &ext, &[], true, false);
    assert_eq!(items.len(), 1);
    assert_eq!(total, 1);
}

#[test]
fn state_rounds_ignore_stale_results_and_reset_on_library_switch() {
    let mut state = ExternalSearchState::default();
    let r1 = state.begin_round(7, true);
    state.synced_repos.insert("repo".into());
    state.sync_inflight.insert("repo-pending".into());
    let r2 = state.begin_round(8, true);
    assert!(state.sync_inflight.contains("repo-pending"));
    assert_ne!(r1, r2);
    assert_eq!(state.generation, 8);
    assert!(state.pending);
    state.reset_for_library();
    assert!(!state.active);
    assert!(!state.pending);
    assert!(state.synced_repos.is_empty());
    assert!(state.sync_inflight.is_empty());
    assert!(state.items.is_empty());
    assert_eq!(state.total, 0);
}

#[test]
fn nav_tag_merges_into_external_query_tags() {
    let tags = vec!["旅行".to_string()];
    assert_eq!(merge_external_query_tags(&[], Some("旅行")), vec!["旅行"]);
    assert_eq!(merge_external_query_tags(&tags, None), vec!["旅行"]);
    assert_eq!(merge_external_query_tags(&tags, Some("旅行")), vec!["旅行"]);
    assert_eq!(
        merge_external_query_tags(&tags, Some("夏天")),
        vec!["旅行", "夏天"]
    );
}

#[test]
fn tag_counts_add_external_verified_counts_without_affecting_internal_baseline() {
    let base = vec![
        TagCount { name: "蓝调".into(), count: 4 },
        TagCount { name: "极简".into(), count: 3 },
        TagCount { name: "配色".into(), count: 3 },
    ];
    let mut external = HashMap::new();
    external.insert("蓝调".to_string(), 3usize);
    external.insert("极简".to_string(), 1);
    external.insert("外部孤标签".to_string(), 2);
    let merged = merge_tag_counts(&base, &external);
    let count = |name: &str| merged.iter().find(|tc| tc.name == name).map(|tc| tc.count);
    assert_eq!(count("蓝调"), Some(7));
    assert_eq!(count("极简"), Some(4));
    assert_eq!(count("配色"), Some(3));
    assert_eq!(count("外部孤标签"), Some(2));
    // 合并只读输入，不篡改内部基线（未筛选“全部图片”仍沿用内部计数/列表）。
    assert_eq!(base[0].count, 4);
    // 排序与主库一致：计数降序、名称升序。
    assert_eq!(merged[0].name, "蓝调");
}

#[test]
fn external_selection_is_single_readonly_and_never_mixed_with_internal_ids() {
    let base = vec![internal("cap_1")];
    let ext = vec![
        summary_from_hit(hit(ExternalRepoKind::Quiet, "q.png")).unwrap(),
        summary_from_hit(hit(ExternalRepoKind::Folder, "f.png")).unwrap(),
    ];
    assert!(selected_external_item(&base, &["cap_1".into()]).is_none());
    assert!(selected_external_item(&ext, &[ext[0].id.clone()]).is_some());
    assert!(selected_external_item(&ext, &[ext[0].id.clone(), ext[1].id.clone()]).is_none());
    assert!(selection_has_external_ids(&[ext[0].id.clone()]));
    assert!(selection_has_external_ids(&["cap_1".into(), ext[0].id.clone()]));
    assert!(!selection_has_external_ids(&["cap_1".into()]));
}
