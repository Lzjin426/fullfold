use super::*;


#[::core::prelude::v1::test]
fn sort_axis_and_direction_mapping_round_trips() {
    for (axis, desc) in [
        (SortAxis::Time, true),
        (SortAxis::Time, false),
        (SortAxis::Title, true),
        (SortAxis::Title, false),
        (SortAxis::Size, true),
        (SortAxis::Size, false),
    ] {
        let sort = sort_with(axis, desc);
        assert_eq!(sort_axis(sort), axis);
        assert_eq!(sort_is_desc(sort), desc);
    }
}

#[::core::prelude::v1::test]
fn direction_labels_use_natural_language_per_axis() {
    assert_eq!(sort_dir_label(SortAxis::Time, true), "新→旧");
    assert_eq!(sort_dir_label(SortAxis::Time, false), "旧→新");
    assert_eq!(sort_dir_label(SortAxis::Title, true), "Z→A");
    assert_eq!(sort_dir_label(SortAxis::Title, false), "A→Z");
    assert_eq!(sort_dir_label(SortAxis::Size, true), "大→小");
    assert_eq!(sort_dir_label(SortAxis::Size, false), "小→大");
}

#[::core::prelude::v1::test]
fn clips_display_falls_back_to_time_when_size_was_saved() {
    assert_eq!(display_sort_axis(Sort::SizeDesc, false), SortAxis::Time);
    assert_eq!(display_sort_axis(Sort::SizeDesc, true), SortAxis::Size);
    assert_eq!(display_sort_axis(Sort::TitleAsc, false), SortAxis::Title);
}

#[::core::prelude::v1::test]
fn clips_popup_display_never_rewrites_saved_size_sort() {
    // 打开浮层只影响展示维度；图库保存的 Size* 偏好必须原样保留，
    // 只有用户真正点选排序时才会 save_preferences。
    let saved = Sort::SizeDesc;
    let (axis, desc) = popup_sort_view(saved, false);
    assert_eq!(axis, SortAxis::Time, "剪藏展示回落时间维度");
    assert!(desc);
    assert_eq!(sort_axis(saved), SortAxis::Size, "持久化排序偏好未被改写");
}

#[::core::prelude::v1::test]
fn layout_heights_match_the_compact_spec() {
    assert_eq!(SEC_HEAD_TOTAL, 24.0);
    assert_eq!(SORT_ROW_H, 28.0);
    assert_eq!(STATE_ROW_H, 28.0);
    assert_eq!(EXT_CELL_H * 2.0 + EXT_GAP, 53.0);
    assert_eq!(TAG_MAX_H, 82.0);
    assert_eq!(FILTER_PANEL_W, 268.0);
}


#[::core::prelude::v1::test]
fn compact_and_more_filter_ui_is_local_gallery_only() {
    assert!(filter_panel_is_local(true, false));
    assert!(!filter_panel_is_local(true, true), "外部 Quiet/Obsidian 共用 Gallery 顶栏也必须走旧筛选面板");
    assert!(!filter_panel_is_local(false, false));
}
