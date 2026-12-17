use super::*;

fn key(source: &str, rel: &str) -> ExternalTagKey {
    ExternalTagKey {
        source_id: source.to_string(),
        rel: rel.to_string(),
    }
}

fn check<'a>(
    reply_generation: u64,
    state_generation: u64,
    reply_key: &'a ExternalTagKey,
    current_key: Option<&'a ExternalTagKey>,
    selected_rel: Option<&'a str>,
) -> ExternalTagReplyCheck<'a> {
    ExternalTagReplyCheck {
        reply_generation,
        state_generation,
        reply_key,
        current_key,
        reply_repo_id: "repo-a",
        active_repo_id: Some("repo-a"),
        active_is_folder: true,
        active_source_id: Some(reply_key.source_id.as_str()),
        reply_library_root: Path::new("/lib/a"),
        current_library_root: Some(Path::new("/lib/a")),
        selected_rel,
    }
}

#[test]
fn reply_matches_only_current_generation_key_repo_library_and_selection() {
    let reply_key = key("fes_src", "shots/a.png");
    let base = check(3, 3, &reply_key, Some(&reply_key), Some("shots/a.png"));
    assert!(tag_reply_is_current(&base));
    // 代次变化（选区变化/扫描刷新/切库）后旧回包作废。
    assert!(!tag_reply_is_current(&check(2, 3, &reply_key, Some(&reply_key), Some("shots/a.png"))));
    // 当前 key 已换图。
    let other_key = key("fes_src", "shots/b.png");
    assert!(!tag_reply_is_current(&check(3, 3, &reply_key, Some(&other_key), Some("shots/a.png"))));
    // 切库。
    let mut wrong_lib = check(3, 3, &reply_key, Some(&reply_key), Some("shots/a.png"));
    wrong_lib.current_library_root = Some(Path::new("/lib/b"));
    assert!(!tag_reply_is_current(&wrong_lib));
    // 切仓库 / 来源不匹配 / 非 Folder。
    let mut wrong_repo = check(3, 3, &reply_key, Some(&reply_key), Some("shots/a.png"));
    wrong_repo.active_repo_id = Some("repo-b");
    assert!(!tag_reply_is_current(&wrong_repo));
    let mut wrong_source = check(3, 3, &reply_key, Some(&reply_key), Some("shots/a.png"));
    wrong_source.active_source_id = Some("fes_other");
    assert!(!tag_reply_is_current(&wrong_source));
    let mut not_folder = check(3, 3, &reply_key, Some(&reply_key), Some("shots/a.png"));
    not_folder.active_is_folder = false;
    assert!(!tag_reply_is_current(&not_folder));
    // 选中项迟到（未选中或换图）。
    assert!(!tag_reply_is_current(&check(3, 3, &reply_key, Some(&reply_key), None)));
    assert!(!tag_reply_is_current(&check(3, 3, &reply_key, Some(&reply_key), Some("shots/b.png"))));
}

#[test]
fn clearing_and_new_selection_always_advance_generation_and_hide_old_tags() {
    let mut state = QuietExternalTagsState::default();
    let first = state.begin_resolve(key("fes_a", "a.png"), "repo-a".into());
    state.view = ExternalTagView::Verified {
        tags: vec!["work".into()],
        sha256: "sha".into(),
    };
    state.picker_open = true;
    state.pending_edit = true;
    // 换选另一张图：旧标签不再可见，代次前进，旧回包失效。
    let second = state.begin_resolve(key("fes_a", "b.png"), "repo-a".into());
    assert!(second > first);
    assert_eq!(state.view, ExternalTagView::Loading);
    assert_eq!(state.view.visible_tags(), &[] as &[String]);
    assert!(!state.picker_open);
    assert!(!state.pending_edit);
    // 扫描变化 / 离开仓库清空后，旧代次回包不匹配。
    state.clear();
    assert_eq!(state.view, ExternalTagView::Hidden);
    assert!(state.generation > second);
    assert!(state.current_key.is_none());
    // 切库重置推进代次并回到 Hidden。
    let before = state.generation;
    state.reset_for_library();
    assert!(state.generation > before);
    assert_eq!(state.view, ExternalTagView::Hidden);
}

#[test]
fn only_verified_view_exposes_tags_and_only_editable_views_allow_picker() {
    let verified = ExternalTagView::Verified {
        tags: vec!["a".into()],
        sha256: "s".into(),
    };
    assert_eq!(verified.visible_tags(), &["a".to_string()]);
    assert!(verified.can_edit());
    assert_eq!(verified.expected_sha256(), Some("s"));
    let replaced = ExternalTagView::Replaced { sha256: "s2".into() };
    assert!(replaced.visible_tags().is_empty());
    assert!(replaced.can_edit());
    assert_eq!(replaced.expected_sha256(), Some("s2"));
    let untagged = ExternalTagView::Untagged;
    assert!(untagged.can_edit());
    assert_eq!(untagged.expected_sha256(), None);
    for hidden in [ExternalTagView::Hidden, ExternalTagView::Loading] {
        assert!(hidden.visible_tags().is_empty());
        assert!(!hidden.can_edit());
    }
}

#[test]
fn forced_reresolve_same_key_hides_stale_tags_and_invalidates_old_replies() {
    let mut state = QuietExternalTagsState::default();
    let same = key("fes_src", "shots/a.png");
    let first = state.begin_resolve(same.clone(), "repo-a".into());
    state.view = ExternalTagView::Verified {
        tags: vec!["work".into()],
        sha256: "old-sha".into(),
    };
    // 编辑失败/全局删标后对同一张图强制重查：立即隐藏旧标签并推进代次。
    let second = state.begin_resolve(same.clone(), "repo-a".into());
    assert!(second > first);
    assert_eq!(state.view, ExternalTagView::Loading);
    assert_eq!(state.view.visible_tags(), &[] as &[String]);
    assert!(!state.picker_open);
    assert!(!state.pending_edit);
    let stale = ExternalTagReplyCheck {
        reply_generation: first,
        state_generation: state.generation,
        reply_key: &same,
        current_key: state.current_key.as_ref(),
        reply_repo_id: "repo-a",
        active_repo_id: Some("repo-a"),
        active_is_folder: true,
        active_source_id: Some(same.source_id.as_str()),
        reply_library_root: Path::new("/lib/a"),
        current_library_root: Some(Path::new("/lib/a")),
        selected_rel: Some("shots/a.png"),
    };
    assert!(!tag_reply_is_current(&stale));
    // 全局删标清空当前核对态：旧 key 与在途回包一并作废。
    state.clear();
    assert_eq!(state.view, ExternalTagView::Hidden);
    assert!(state.current_key.is_none());
    assert!(state.generation > second);
}
