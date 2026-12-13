use super::NavSel;

#[test]
fn saved_unfiled_nav_falls_back_to_all_with_filter() {
    // 旧版配置若保存了 Unfiled：回退到「全部」，并自动勾选「未分类」。
    let (nav, uncategorized, untagged) =
        NavSel::from_saved_label("Unfiled").expect("旧导航名应可识别");
    assert!(matches!(nav, NavSel::All));
    assert!(uncategorized);
    assert!(!untagged);
    // 中文旧值与大小写变体同样安全。
    let (nav, uncategorized, _) =
        NavSel::from_saved_label(" 未分类 ").expect("中文旧值应可识别");
    assert!(matches!(nav, NavSel::All));
    assert!(uncategorized);
}

#[test]
fn saved_untagged_nav_falls_back_to_all_with_filter() {
    let (nav, uncategorized, untagged) =
        NavSel::from_saved_label("untagged").expect("旧导航名应可识别");
    assert!(matches!(nav, NavSel::All));
    assert!(!uncategorized);
    assert!(untagged);
}

#[test]
fn legacy_enum_navs_normalize_to_all() {
    let (nav, uncategorized, untagged) = NavSel::Uncategorized.normalize_legacy();
    assert!(matches!(nav, NavSel::All));
    assert!(uncategorized && !untagged);
    let (nav, uncategorized, untagged) = NavSel::Untagged.normalize_legacy();
    assert!(matches!(nav, NavSel::All));
    assert!(!uncategorized && untagged);
}

#[test]
fn current_navs_and_unknown_labels_are_safe() {
    let (nav, uncategorized, untagged) = NavSel::Inbox.normalize_legacy();
    assert!(matches!(nav, NavSel::Inbox));
    assert!(!uncategorized && !untagged);
    assert!(NavSel::from_saved_label("no-such-nav").is_none());
}
