use super::*;
use crate::ui::quiet_gallery_view::{quiet_repo_id, QuietRepo};

fn repo(name: &str, path: &str, kind: ExternalRepoKind, available: bool) -> QuietRepo {
    QuietRepo {
        id: quiet_repo_id(path),
        name: name.to_string(),
        path: path.to_string(),
        color: None,
        kind,
        group: None,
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
