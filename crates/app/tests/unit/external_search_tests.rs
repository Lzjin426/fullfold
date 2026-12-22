//! 四来源合并、来源过滤与外部条目只读边界的基础回归。

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::ExternalSearchHit;

use crate::api::{ItemKind, ItemSourceKind, ItemSummary, TagCount};
use crate::state::external_search::{
    is_external_item, is_external_item_id, merge_external_query_tags, merge_items, merge_tag_counts,
    pending_sync_repo_ids, resolve_external_total, selected_external_item,
    selection_has_external_ids, source_badge, source_kind_for_repo, source_label,
    summary_from_hit, tags_for_space, ExternalSearchState,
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
        rating: 0,
        is_live_photo: false,
        live_photo_video: None,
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
    assert_eq!(
        source_kind_for_repo(ExternalRepoKind::Eagle),
        Some(ItemSourceKind::Eagle)
    );
    assert_eq!(source_kind_for_repo(ExternalRepoKind::ApplePhotos), None);
    assert_eq!(source_label(ItemSourceKind::Internal), "内部图库");
    assert_eq!(source_label(ItemSourceKind::Folder), "本机文件夹");
    assert_eq!(source_label(ItemSourceKind::Quiet), "Quiet");
    assert_eq!(source_label(ItemSourceKind::Obsidian), "Obsidian");
    assert_eq!(source_label(ItemSourceKind::Eagle), "Eagle");
}

#[test]
fn eagle_source_is_readonly_summary_and_never_queued_for_disk_index_sync() {
    use crate::bg::ExternalSearchRepo;
    use crate::state::external_search::repo_kind_supports_local_tags;

    let summary = summary_from_hit(hit(ExternalRepoKind::Eagle, "images/ID1.info/海边.png")).unwrap();
    assert!(is_external_item(&summary));
    let origin = summary.origin.unwrap();
    assert_eq!(origin.source, ItemSourceKind::Eagle);
    assert_eq!(source_badge(&origin), "Eagle · 素材库");
    assert_eq!(summary.id, "ext:fes_a:images/ID1.info/海边.png");

    // 只有 Folder / Quiet / Obsidian 参与本地标签与磁盘索引；Eagle/Apple 不参与。
    assert!(repo_kind_supports_local_tags(ExternalRepoKind::Folder));
    assert!(repo_kind_supports_local_tags(ExternalRepoKind::Quiet));
    assert!(repo_kind_supports_local_tags(ExternalRepoKind::Obsidian));
    assert!(!repo_kind_supports_local_tags(ExternalRepoKind::Eagle));
    assert!(!repo_kind_supports_local_tags(ExternalRepoKind::ApplePhotos));

    let repo = |id: &str, kind: ExternalRepoKind| ExternalSearchRepo {
        repo_id: id.to_string(),
        repo_name: id.to_string(),
        kind,
        scan_root: std::path::PathBuf::from(format!("/isolated/{id}")),
        repo_root: std::path::PathBuf::from(format!("/isolated/{id}")),
    };
    let repos = vec![
        repo("folder", ExternalRepoKind::Folder),
        repo("eagle", ExternalRepoKind::Eagle),
    ];
    assert_eq!(
        pending_sync_repo_ids(
            &repos,
            &std::collections::HashSet::new(),
            &std::collections::HashSet::new()
        ),
        vec!["folder"]
    );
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
    let (items, total) = merge_items(&base, 1, &ext, 1, &[], false, true);
    assert_eq!(items.len(), 1);
    assert_eq!(total, 1);
    assert!(items[0].origin.is_none());

    // 点标签/搜索：内部 + 外部同时展示，总数等于展示条数。
    let (items, total) = merge_items(&base, 1, &ext, 1, &[], true, true);
    assert_eq!(items.len(), 2);
    assert_eq!(total, 2);
    assert!(items.iter().any(|i| i.origin.is_some()));

    // 按来源过滤：只选 Quiet 时隐藏内部条目，仅展示 Quiet 结果。
    let (items, total) = merge_items(
        &base,
        1,
        &ext,
        1,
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
        1,
        &[ItemSourceKind::Internal],
        true,
        true,
    );
    assert_eq!(items.len(), 1);
    assert_eq!(total, 1);
    assert!(items[0].origin.is_none());

    // 剪藏空间永远只有内部列表，且总数仍来自内部。
    let (items, total) = merge_items(&base, 1, &ext, 1, &[], true, false);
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
        TagCount { name: "蓝调".into(), count: 4, icon: None, color: None },
        TagCount { name: "极简".into(), count: 3, icon: None, color: None },
        TagCount { name: "配色".into(), count: 3, icon: None, color: None },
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

#[test]
fn external_total_uses_page_total_and_handles_filter_space_and_stale_rounds() {
    let base = vec![internal("cap_1"), internal("cap_2")];
    let ext = vec![summary_from_hit(hit(ExternalRepoKind::Quiet, "a.png")).unwrap()];
    // 真实总数 50,001，只加载了 1 条：不能把加载条数当总数。
    let (items, total) = merge_items(&base, 4, &ext, 50_001, &[], true, true);
    assert_eq!(items.len(), 3);
    assert_eq!(total, 4 + 50_001);
    // 来源过滤只选 Quiet：隐藏内部，总数仍为外部真实总数。
    let (items, total) = merge_items(
        &base,
        4,
        &ext,
        50_001,
        &[ItemSourceKind::Quiet],
        true,
        true,
    );
    assert_eq!(items.len(), 1);
    assert_eq!(total, 50_001);
    // 来源过滤只选内部：外部总数不得混入。
    let (items, total) = merge_items(
        &base,
        4,
        &ext,
        50_001,
        &[ItemSourceKind::Internal],
        true,
        true,
    );
    assert_eq!(items.len(), 2);
    assert_eq!(total, 4);
    // 剪藏空间永远只用内部总数。
    let (items, total) = merge_items(&base, 4, &ext, 50_001, &[], true, false);
    assert_eq!(items.len(), 2);
    assert_eq!(total, 4);

    assert_eq!(resolve_external_total(50_001, 50_000), (50_001, true));
    assert_eq!(resolve_external_total(50_000, 50_000), (50_000, false));
    // 过滤后计数反而小于实际命中：不冒充精确总数，按已加载下界标截断。
    assert_eq!(resolve_external_total(0, 50_000), (50_000, true));

    let mut state = ExternalSearchState::default();
    state.items = std::rc::Rc::new(vec![ext[0].clone()]);
    state.total = 1;
    state.truncated = true;
    assert!(state.total_is_lower_bound(), "下界必须明确显示截断");
    state.total = 50_001;
    assert!(!state.total_is_lower_bound(), "真实总数可精确显示");

    // 迟到/新一轮查询清空旧总数与截断标记。
    let mut state = ExternalSearchState::default();
    state.total = 50_001;
    state.truncated = true;
    let _ = state.begin_round(9, true);
    assert_eq!(state.total, 0);
    assert!(!state.truncated);
}

#[test]
fn tag_counts_follow_space_and_clips_never_mix_external() {
    let base = vec![
        TagCount { name: "蓝调".into(), count: 4, icon: None, color: None },
        TagCount { name: "极简".into(), count: 3, icon: None, color: None },
    ];
    let mut external = HashMap::new();
    external.insert("蓝调".to_string(), 3usize);
    external.insert("外部孤标签".to_string(), 2);
    let gallery = tags_for_space(true, &base, &external);
    let count = |list: &[TagCount], name: &str| {
        list.iter().find(|tc| tc.name == name).map(|tc| tc.count)
    };
    assert_eq!(count(&gallery, "蓝调"), Some(7));
    assert_eq!(count(&gallery, "外部孤标签"), Some(2));
    // 剪藏空间只保留内部原始计数与标签：不出现外部标签，计数不被外部抬高。
    let clips = tags_for_space(false, &base, &external);
    let pairs = |list: &[TagCount]| {
        list.iter().map(|tc| (tc.name.clone(), tc.count)).collect::<Vec<_>>()
    };
    assert_eq!(pairs(&clips), pairs(&base));
    assert_eq!(count(&clips, "蓝调"), Some(4));
    assert_eq!(count(&clips, "外部孤标签"), None);
}

#[test]
fn sync_candidates_only_queue_unsynced_and_not_inflight_repos() {
    use crate::bg::ExternalSearchRepo;
    let repo = |id: &str, kind: ExternalRepoKind| ExternalSearchRepo {
        repo_id: id.to_string(),
        repo_name: id.to_string(),
        kind,
        scan_root: std::path::PathBuf::from(format!("/isolated/{id}")),
        repo_root: std::path::PathBuf::from(format!("/isolated/{id}")),
    };
    let repos = vec![
        repo("synced", ExternalRepoKind::Folder),
        repo("inflight", ExternalRepoKind::Folder),
        repo("fresh", ExternalRepoKind::Folder),
        repo("eagle", ExternalRepoKind::Eagle),
    ];
    let mut synced = std::collections::HashSet::new();
    synced.insert("synced".to_string());
    let mut inflight = std::collections::HashSet::new();
    inflight.insert("inflight".to_string());
    // 候选列表不按界面缓存的失联状态过滤；仅按本会话同步标记去重。可用性由后台判定。
    assert_eq!(pending_sync_repo_ids(&repos, &synced, &inflight), vec!["fresh"]);
    inflight.insert("fresh".to_string());
    assert!(pending_sync_repo_ids(&repos, &synced, &inflight).is_empty());
}

#[test]
fn external_import_tags_skip_eagle_source_and_keep_local_sources() {
    use crate::state::external_search::external_import_tags;
    use crate::ui::quiet_gallery_view::{QuietRepo, quiet_repo_id};

    let eagle_root = std::path::PathBuf::from("/tmp/assets.library");
    let folder_root = std::path::PathBuf::from("/tmp/pictures");
    let repos = vec![
        QuietRepo {
            id: quiet_repo_id(&eagle_root.to_string_lossy()),
            name: "Eagle".into(),
            path: eagle_root.to_string_lossy().into_owned(),
            color: None,
            kind: ExternalRepoKind::Eagle,
            available: true,
        },
        QuietRepo {
            id: quiet_repo_id(&folder_root.to_string_lossy()),
            name: "Pictures".into(),
            path: folder_root.to_string_lossy().into_owned(),
            color: None,
            kind: ExternalRepoKind::Folder,
            available: true,
        },
    ];
    let entries = vec![
        (eagle_root.join("a.png"), eagle_root.clone(), "a.png".into()),
        (folder_root.join("b.png"), folder_root.clone(), "b.png".into()),
    ];
    let tags = external_import_tags(std::path::Path::new("/lib"), &repos, &entries).unwrap();
    assert_eq!(tags.library_root, std::path::PathBuf::from("/lib"));
    assert_eq!(tags.entries.len(), 1);
    assert_eq!(tags.entries[0].root, folder_root);
    // 只有 Eagle 选中项时不生成外部标签上下文，避免任何本地标签关联读写。
    assert!(external_import_tags(std::path::Path::new("/lib"), &repos, &entries[..1]).is_none());
}

#[test]
fn eagle_offline_open_and_same_path_kind_conflict_do_not_misroute() {
    use crate::state::external_search::{
        external_repo_blocks_open, repo_kind_label, repo_path_kind_conflict,
    };
    use crate::ui::quiet_gallery_view::{QuietRepo, quiet_repo_id};

    // 离线恢复后统一搜索已有 Eagle 命中时，不被旧 available=false 拦截；其他来源保持原拦截。
    assert!(!external_repo_blocks_open(ExternalRepoKind::Eagle, false));
    assert!(!external_repo_blocks_open(ExternalRepoKind::Eagle, true));
    assert!(external_repo_blocks_open(ExternalRepoKind::Folder, false));
    assert!(!external_repo_blocks_open(ExternalRepoKind::Folder, true));

    // 同一路径已用其他类型挂载：明确识别冲突，不静默复用其他来源。
    let path = "/tmp/assets.library";
    let repo = |kind: ExternalRepoKind| QuietRepo {
        id: quiet_repo_id(path),
        name: "Mounted".into(),
        path: path.into(),
        color: None,
        kind,
        available: true,
    };
    let repos = vec![repo(ExternalRepoKind::Folder)];
    assert_eq!(
        repo_path_kind_conflict(&repos, ExternalRepoKind::Eagle, path),
        Some(ExternalRepoKind::Folder)
    );
    assert_eq!(
        repo_path_kind_conflict(&repos, ExternalRepoKind::Folder, path),
        None
    );
    assert_eq!(repo_kind_label(ExternalRepoKind::Eagle), "Eagle 图库");
    assert_eq!(repo_kind_label(ExternalRepoKind::Folder), "本机文件夹");
}

#[test]
fn external_thumb_late_reply_after_cache_clear_is_discarded_without_residue() {
    use super::apply_external_thumb_result;
    use crate::state::thumb_cache::ThumbCache;
    use std::path::PathBuf;

    let mut thumbs = ThumbCache::default();
    let id = "ext:fes_a:旅行/海边.png".to_string();
    let old_generation = thumbs.generation();
    thumbs.pending.insert((id.clone(), 512));
    thumbs.clear();

    // 清理缓存前发出的旧任务回包：代际不匹配，不得写回路径或留下负缓存残留。
    assert!(!apply_external_thumb_result(
        &mut thumbs,
        id.clone(),
        512,
        old_generation,
        Ok(PathBuf::from("/tmp/removed-ext.jpg")),
    ));
    assert!(thumbs.peek(&id, 512).is_none());
    assert!(!thumbs.failed(&id, 512));
    assert!(!thumbs.pending.contains(&(id.clone(), 512)));

    // 清理后新发起的请求使用新代际，并且仅在该 (id, px) 仍在途时接收。
    let new_generation = thumbs.generation();
    assert!(!apply_external_thumb_result(
        &mut thumbs,
        id.clone(),
        512,
        new_generation,
        Ok(PathBuf::from("/tmp/stale-ext.jpg")),
    ));
    assert!(thumbs.peek(&id, 512).is_none(), "未登记在途的旧回包不得写入");

    thumbs.pending.insert((id.clone(), 512));
    assert!(apply_external_thumb_result(
        &mut thumbs,
        id.clone(),
        512,
        new_generation,
        Ok(PathBuf::from("/tmp/new-ext.jpg")),
    ));
    assert_eq!(thumbs.peek(&id, 512), Some(PathBuf::from("/tmp/new-ext.jpg")));
    assert!(!thumbs.pending.contains(&(id.clone(), 512)));

    // 失败回包同样走代际校验；新请求失败只留下对应负缓存。
    thumbs.clear();
    let generation = thumbs.generation();
    thumbs.pending.insert((id.clone(), 256));
    assert!(apply_external_thumb_result(
        &mut thumbs,
        id.clone(),
        256,
        generation,
        Err("decode failed".to_string()),
    ));
    assert!(thumbs.failed(&id, 256));
    assert!(!thumbs.pending.contains(&(id.clone(), 256)));
    assert!(
        !apply_external_thumb_result(
            &mut thumbs,
            id.clone(),
            256,
            generation.wrapping_sub(1),
            Ok(PathBuf::from("/tmp/old-again.jpg")),
        ),
        "旧代际必须继续被拒绝"
    );
    assert!(thumbs.peek(&id, 256).is_none());
}
