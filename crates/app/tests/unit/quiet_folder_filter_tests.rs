use super::*;
use crate::ui::quiet_gallery_view::{quiet_repo_id, QuietRepo};

fn repo(name: &str, path: &str, kind: ExternalRepoKind, available: bool) -> QuietRepo {
    QuietRepo {
        id: quiet_repo_id(path),
        name: name.to_string(),
        path: path.to_string(),
        color: None,
        kind,
        available,
    }
}

#[test]
fn sources_only_include_mounted_available_folder_repos() {
    let repos = vec![
        repo("folder-a", "/isolated/folder-a", ExternalRepoKind::Folder, true),
        repo("folder-b", "/isolated/folder-b", ExternalRepoKind::Folder, true),
        repo("offline", "/isolated/offline", ExternalRepoKind::Folder, false),
        repo("quiet", "/isolated/quiet", ExternalRepoKind::Quiet, true),
        repo("obsidian", "/isolated/obsidian", ExternalRepoKind::Obsidian, true),
        repo("apple", "apple-photos://library", ExternalRepoKind::ApplePhotos, true),
        repo("dup", "/isolated/folder-a", ExternalRepoKind::Folder, true),
        repo("blank", "   ", ExternalRepoKind::Folder, true),
    ];
    let sources = mounted_folder_filter_sources(&repos);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].root, PathBuf::from("/isolated/folder-a"));
    assert_eq!(sources[1].root, PathBuf::from("/isolated/folder-b"));
    assert!(sources.iter().all(|s| s.repo_id != repos[3].id));
    if cfg!(not(target_family = "wasm")) {
        assert_eq!(sources[0].source_id, folder_source_id(Path::new("/isolated/folder-a")));
    }
}

#[test]
fn same_rel_in_different_roots_gets_distinct_keys_and_roots() {
    let a = QuietFilterItem::new(
        "repo-a".into(),
        "fes_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        PathBuf::from("/root/a"),
        "shots/x.png".into(),
    );
    let b = QuietFilterItem::new(
        "repo-b".into(),
        "fes_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
        PathBuf::from("/root/b"),
        "shots/x.png".into(),
    );
    assert_eq!(a.rel, b.rel);
    assert_ne!(a.key, b.key, "同名不同根不能共用选择/显示身份");
    assert_eq!(a.root, PathBuf::from("/root/a"));
    assert_eq!(b.root, PathBuf::from("/root/b"));
    assert_eq!(a.repo_id, "repo-a");
    assert_eq!(b.repo_id, "repo-b");
}

#[test]
fn tags_are_normalized_for_and_filtering() {
    assert_eq!(
        normalize_selected_tags(&[" Work ".into(), "travel".into(), "WORK".into(), "  ".into()]),
        vec!["travel".to_string(), "work".to_string()]
    );
}

#[test]
fn rounds_reject_stale_and_out_of_scope_replies() {
    let tags = vec!["work".to_string()];
    let other = vec!["travel".to_string()];
    assert!(filter_reply_is_current(true, true, true, 4, 4, &tags, &tags));
    assert!(!filter_reply_is_current(false, true, true, 4, 4, &tags, &tags));
    assert!(!filter_reply_is_current(true, false, true, 4, 4, &tags, &tags));
    assert!(!filter_reply_is_current(true, true, false, 4, 4, &tags, &tags));
    assert!(!filter_reply_is_current(true, true, true, 3, 4, &tags, &tags));
    assert!(!filter_reply_is_current(true, true, true, 4, 4, &other, &tags));
}

#[test]
fn reset_and_begin_round_always_advance_generation() {
    let mut state = QuietFolderFilterState::default();
    let first = state.begin_round(&["Work".into()], None);
    assert_eq!(state.selected_tags, vec!["work".to_string()]);
    assert!(state.pending);
    state.saved = Some(QuietFilterSaved {
        flat: Rc::new(Vec::new()),
        owners: Rc::new(HashMap::new()),
        selection: vec!["shots/x.png".into()],
        anchor_rel: Some("shots/x.png".into()),
        scroll_y: 320.0,
    });
    state.results_applied = true;
    state.items.push(QuietFilterItem::new(
        "repo-a".into(),
        "fes_a".into(),
        PathBuf::from("/root/a"),
        "shots/x.png".into(),
    ));
    let second = state.begin_round(&["travel".into()], Some(120.0));
    assert!(second > first);
    assert_eq!(state.selected_tags, vec!["travel".to_string()]);
    assert_eq!(state.pending_scroll, Some(120.0));
    state.reset();
    assert!(state.round > second);
    assert!(!state.active());
    assert!(!state.active_with_results());
    assert!(!state.pending);
    assert!(state.selected_tags.is_empty());
    assert!(state.items.is_empty());
}

fn quiet_state_for_filter_test() -> crate::state::quiet::QuietState {
    use crate::state::quiet::QuietState;
    use crate::ui::quiet_gallery_view::{QuietGalleryPhase, QuietThumbCache};
    QuietState {
        phase: QuietGalleryPhase::Hidden,
        root: None,
        pending: false,
        repos: Vec::new(),
        repo_counts: HashMap::new(),
        count_scans_inflight: std::collections::HashMap::new(),
        loaded_repo: None,
        scan_generation: 0,
        flat: Rc::new(Vec::new()),
        flat_revision: 0,
        repo_picker: None,
        obsidian_picker: None,
        external_mount: None,
        offline_notice: None,
        scan_ms: 0,
        cache_used: false,
        scan_cancel: None,
        cancel_auto: false,
        scan_progress: None,
        owners: Rc::new(HashMap::new()),
        memory: HashMap::new(),
        pending_scroll_y: None,
        epoch: 0,
        layout_key: (0, 0, 0, 0),
        masonry: Rc::new(Vec::new()),
        bands: Rc::new(Vec::new()),
        rows: Rc::new(Vec::new()),
        sizes: Rc::new(Vec::new()),
        scroll: crate::VirtualListScrollHandle::new(),
        thumbs: QuietThumbCache::new(),
        selection: Vec::new(),
        anchor_rel: None,
        hovered: None,
        marquee: None,
        marquee_anchor: None,
        apple: crate::state::quiet::ApplePhotosState::default(),
        external_tags: Default::default(),
        folder_filter: Default::default(),
        pending_reveal: None,
        eagle_folders: None,
    }
}

fn folder_repo(name: &str, path: &str) -> QuietRepo {
    QuietRepo {
        id: quiet_repo_id(path),
        name: name.to_string(),
        path: path.to_string(),
        color: None,
        kind: ExternalRepoKind::Folder,
        available: true,
    }
}

fn filter_image(rel: &str, width: u32) -> fullfold_core::quiet_gallery::QuietImage {
    fullfold_core::quiet_gallery::QuietImage {
        rel: rel.to_string(),
        name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
        mtime: width as i64,
        size: width as u64,
        width,
        height: width,
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
    }
}

fn gallery_b() -> fullfold_core::quiet_gallery::QuietGallery {
    let images = vec![filter_image("shots/x.png", 22), filter_image("only-b.png", 23)];
    fullfold_core::quiet_gallery::QuietGallery {
        total_images: images.len(),
        groups: vec![fullfold_core::quiet_gallery::QuietDocGroup {
            doc_rel: "doc-b.xml".into(),
            title: "doc-b".into(),
            folder: String::new(),
            images,
        }],
        uncategorized: Vec::new(),
        docs_total: 1,
    }
}

fn loading_filter_state(
    root_a: &str,
    root_b: &str,
    tags: &[&str],
) -> crate::state::quiet::QuietState {
    let mut state = quiet_state_for_filter_test();
    state.repos = vec![folder_repo("A", root_a), folder_repo("B", root_b)];
    state.loaded_repo = Some(quiet_repo_id(root_b));
    state.phase = crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading;
    state.root = None;
    state.flat = Rc::new(Vec::new());
    state.owners = Rc::new(HashMap::new());
    state.folder_filter.saved = Some(QuietFilterSaved {
        flat: Rc::new(Vec::new()),
        owners: Rc::new(HashMap::new()),
        selection: Vec::new(),
        anchor_rel: None,
        scroll_y: 0.0,
    });
    let tags: Vec<String> = tags.iter().map(|tag| tag.to_string()).collect();
    state.folder_filter.begin_round(&tags, None);
    state
}

#[test]
fn filter_result_before_first_scan_keeps_mapping_and_saved_base_in_sync() {
    let root_a = "/isolated/folder-a";
    let root_b = "/isolated/folder-b";
    let mut state = loading_filter_state(root_a, root_b, &["work"]);
    let source_a = folder_source_id(Path::new(root_a));
    let source_b = folder_source_id(Path::new(root_b));
    let key_a = format!("{source_a}|shots/x.png");
    let round = state.folder_filter.round;
    let hit = crate::bg::ExternalFolderFilterHit {
        repo_id: quiet_repo_id(root_a),
        source_id: source_a.clone(),
        root: PathBuf::from(root_a),
        image: filter_image("shots/x.png", 11),
    };

    // 带旧标签核对在途：扫描落地后必须推进代次作废旧回包。
    state
        .external_tags
        .begin_resolve(crate::state::quiet_external_tags::ExternalTagKey {
            source_id: source_a.clone(),
            rel: "shots/x.png".into(),
        }, quiet_repo_id(root_a));
    let old_generation = state.external_tags.generation;

    // 到达顺序 1：筛选结果先到，再落地首扫。
    assert!(state.apply_folder_filter_hits(vec![hit]));
    assert_eq!(state.folder_filter.round, round);
    assert_eq!(state.flat.len(), 1);
    assert_eq!(state.flat[0].width, 11);
    assert_eq!(state.item_key(0).as_deref(), Some(key_a.as_str()));
    assert_eq!(state.item_root(0).as_deref(), Some(Path::new(root_a)));
    assert_eq!(state.item_owner(0).unwrap().repo_id, quiet_repo_id(root_a));

    assert!(state.commit_scan(
        &quiet_repo_id(root_b),
        PathBuf::from(root_b),
        gallery_b()
    ));
    // 筛选仍保留且列表/来源/图片键仍是 A 的结果；B 同名相对路径绝不串进来。
    assert!(state.folder_filter.active_with_results());
    assert_eq!(state.flat.len(), 1);
    assert_eq!(state.folder_filter.items.len(), 1);
    assert_eq!(state.flat[0].width, 11);
    assert_eq!(state.item_key(0).as_deref(), Some(key_a.as_str()));
    assert_eq!(state.item_root(0).as_deref(), Some(Path::new(root_a)));
    assert_eq!(state.item_owner(0).unwrap().root, PathBuf::from(root_a));
    assert_ne!(key_a, format!("{source_b}|shots/x.png"));
    // 扫描变化清掉旧外部标签视图并推进代次。
    assert!(state.external_tags.generation > old_generation);
    assert_eq!(state.external_tags.current_key, None);
    assert_eq!(state.external_tags.view, crate::state::quiet_external_tags::ExternalTagView::Hidden);
    // 保存的原目录快照已更新为 B 的最新完整清单，清除筛选能回到正确来源。
    let saved = state.folder_filter.saved.as_ref().unwrap();
    assert_eq!(saved.flat.len(), 2);
    assert!(saved.flat.iter().any(|img| img.rel == "only-b.png"));
    assert!(saved.owners.contains_key("only-b.png"));
}

#[test]
fn first_scan_before_filter_result_keeps_round_and_applies_aligned_mapping() {
    let root_a = "/isolated/folder-a";
    let root_b = "/isolated/folder-b";
    let mut state = loading_filter_state(root_a, root_b, &["work"]);
    let source_a = folder_source_id(Path::new(root_a));
    let key_a = format!("{source_a}|shots/x.png");
    let round = state.folder_filter.round;

    // 到达顺序 2：首扫先落地，筛选仍在等待同一轮。
    assert!(state.commit_scan(
        &quiet_repo_id(root_b),
        PathBuf::from(root_b),
        gallery_b()
    ));
    assert!(state.folder_filter.active());
    assert!(!state.folder_filter.results_applied);
    assert!(state.folder_filter.pending);
    assert_eq!(state.folder_filter.round, round);
    assert_eq!(state.flat.len(), 2);
    let b_ix = state
        .index_by_key("shots/x.png")
        .expect("B 的原目录清单里应有同名相对路径");
    assert_eq!(state.flat[b_ix].width, 22);
    assert_eq!(state.item_key(b_ix).as_deref(), Some("shots/x.png"));
    assert_eq!(state.item_root(b_ix).as_deref(), Some(Path::new(root_b)));
    assert_eq!(state.item_owner(b_ix).unwrap().repo_id, quiet_repo_id(root_b));

    // 随后筛选回包落地：列表与来源映射同步替换为 A 的命中项。
    let hits = vec![crate::bg::ExternalFolderFilterHit {
        repo_id: quiet_repo_id(root_a),
        source_id: source_a.clone(),
        root: PathBuf::from(root_a),
        image: filter_image("shots/x.png", 11),
    }];
    assert!(state.apply_folder_filter_hits(hits));
    assert_eq!(state.flat.len(), 1);
    assert_eq!(state.folder_filter.items.len(), 1);
    assert_eq!(state.flat[0].width, 11);
    assert_eq!(state.item_key(0).as_deref(), Some(key_a.as_str()));
    assert_eq!(state.item_root(0).as_deref(), Some(Path::new(root_a)));
    assert_eq!(state.item_owner(0).unwrap().repo_id, quiet_repo_id(root_a));
    // 旧轮次/过期回包不能回显：清除后轮次推进且不再接受同轮结果。
    let old_round = state.folder_filter.round;
    let old_tags = state.folder_filter.selected_tags.clone();
    state.folder_filter.reset();
    assert!(state.folder_filter.round > old_round);
    assert!(!filter_reply_is_current(
        true,
        true,
        state.folder_filter.active(),
        old_round,
        state.folder_filter.round,
        &old_tags,
        &state.folder_filter.selected_tags,
    ));
}

#[test]
fn eagle_folder_scope_reuses_filter_state_without_breaking_flat_identity() {
    use crate::bg::EagleFolderScope;
    use crate::ui::quiet_gallery_view::QuietRepo;

    let root = PathBuf::from("/isolated/eagle-nav");
    let mut state = quiet_state_for_filter_test();
    let id = quiet_repo_id(&root.to_string_lossy());
    state.repos = vec![QuietRepo {
        id: id.clone(),
        name: "Eagle".into(),
        path: root.to_string_lossy().into_owned(),
        color: None,
        kind: ExternalRepoKind::Eagle,
        available: true,
    }];
    state.loaded_repo = Some(id);
    state.root = Some(root.clone());
    state.flat = Rc::new(vec![filter_image("images/A.info/a.png", 1)]);
    state.folder_filter.saved = Some(QuietFilterSaved {
        flat: Rc::new(Vec::new()),
        owners: Rc::new(HashMap::new()),
        selection: Vec::new(),
        anchor_rel: None,
        scroll_y: 0.0,
    });
    state.folder_filter.results_applied = true;
    state.folder_filter.eagle_folder = Some(EagleFolderScope {
        id: "F1".into(),
        name: "Travel".into(),
        path: "Travel".into(),
    });
    // Eagle 文件夹范围复用 saved 展示范围条，但不把 flat 当作 Folder 标签筛选的多来源映射。
    assert!(state.folder_filter.active());
    assert!(!state.folder_filter.tag_results_applied());
    assert_eq!(state.item_key(0).as_deref(), Some("images/A.info/a.png"));
    assert_eq!(state.item_root(0), Some(root.clone()));
    assert_eq!(state.item_owner(0).unwrap().kind, ExternalRepoKind::Eagle);
    assert_eq!(state.index_by_key("images/A.info/a.png"), Some(0));
    assert_eq!(state.index_by_abs(&root.join("images/A.info/a.png")), Some(0));
    state.folder_filter.reset();
    assert!(state.folder_filter.eagle_folder.is_none());
    assert!(!state.folder_filter.active());
}
