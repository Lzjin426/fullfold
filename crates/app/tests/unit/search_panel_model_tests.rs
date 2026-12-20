use super::{
        PanelScope, PanelViewState, effective_panel_query, ordered_title_indices, panel_view_state,
        parse_panel_query, scope_switch_query, title_highlight_spans,
    };
    use crate::api::{ItemKind, ItemSummary, ScopeFilter};

    #[test]
    fn prefix_parses_scope_and_strips() {
        assert_eq!(parse_panel_query("图:猫"), (PanelScope::Images, "猫"));
        assert_eq!(parse_panel_query("集： 设计"), (PanelScope::Clips, "设计"));
        assert_eq!(parse_panel_query("  猫 "), (PanelScope::All, "猫"));
        assert_eq!(parse_panel_query("猫 图:"), (PanelScope::All, "猫 图:"));
        assert_eq!(parse_panel_query(""), (PanelScope::All, ""));
    }

    #[test]
    fn prefix_scope_maps_to_core_scope() {
        assert_eq!(PanelScope::All.scope_filter(), None);
        assert_eq!(
            PanelScope::Images.scope_filter(),
            Some(ScopeFilter::Gallery)
        );
        assert_eq!(PanelScope::Clips.scope_filter(), Some(ScopeFilter::Clips));
    }

    #[test]
    fn prefix_overrides_switch_and_switch_takes_over_when_prefix_cleared() {
        // 输入前缀优先，右侧开关保持同一语义。
        assert_eq!(
            effective_panel_query("图:猫", PanelScope::Clips),
            (PanelScope::Images, "猫")
        );
        assert_eq!(
            effective_panel_query("集：设计", PanelScope::All),
            (PanelScope::Clips, "设计")
        );
        // 没有前缀时，右侧开关决定范围。
        assert_eq!(
            effective_panel_query("猫", PanelScope::Images),
            (PanelScope::Images, "猫")
        );
        assert_eq!(
            effective_panel_query("猫", PanelScope::All),
            (PanelScope::All, "猫")
        );
    }

    #[test]
    fn switching_scope_cleans_conflicting_prefix_but_keeps_words() {
        assert_eq!(scope_switch_query("图:猫"), "猫");
        assert_eq!(scope_switch_query("集： 设计 "), "设计");
        assert_eq!(scope_switch_query("猫"), "猫");
        assert_eq!(scope_switch_query("图:"), "");
    }

    #[test]
    fn tab_cycle_visits_all_three_scopes_both_directions() {
        assert_eq!(PanelScope::All.cycle(1), PanelScope::Images);
        assert_eq!(PanelScope::Images.cycle(1), PanelScope::Clips);
        assert_eq!(PanelScope::Clips.cycle(1), PanelScope::All);
        assert_eq!(PanelScope::All.cycle(-1), PanelScope::Clips);
        assert_eq!(PanelScope::Clips.cycle(-1), PanelScope::Images);
    }

    #[test]
    fn repeated_tab_and_shift_tab_cycle_all_three_scopes_and_keep_input_focus() {
        use super::panel_tab_direction;
        // 连续 Tab：全部 → 图像 → 剪藏 → 全部 → 图像。
        let mut scope = PanelScope::All;
        let mut seen = vec![scope];
        for _ in 0..4 {
            let dir = panel_tab_direction("tab", false, false, false, false, false, false)
                .expect("Tab 必须切换范围");
            assert_eq!(dir, 1);
            scope = scope.cycle(dir);
            seen.push(scope);
        }
        assert_eq!(
            seen,
            vec![
                PanelScope::All,
                PanelScope::Images,
                PanelScope::Clips,
                PanelScope::All,
                PanelScope::Images,
            ]
        );
        // 连续 Shift+Tab：反向循环。
        let mut back = PanelScope::All;
        for want in [PanelScope::Clips, PanelScope::Images, PanelScope::All] {
            let dir = panel_tab_direction("tab", true, false, false, false, false, false)
                .expect("Shift+Tab 必须反向切换范围");
            assert_eq!(dir, -1);
            back = back.cycle(dir);
            assert_eq!(back, want);
        }
        // 输入法组字 / 收场 / 长按 / 带修饰键时绝不抢键。
        for (shift, composing, closing, held, cmd, alt) in [
            (false, true, false, false, false, false),
            (false, false, true, false, false, false),
            (false, false, false, true, false, false),
            (false, false, false, false, true, false),
            (false, false, false, false, false, true),
        ] {
            assert_eq!(
                panel_tab_direction("tab", shift, composing, closing, held, cmd, alt),
                None
            );
        }
        assert_eq!(
            panel_tab_direction("escape", false, false, false, false, false, false),
            None
        );
    }

    #[test]
    fn search_panel_anchor_is_fixed_regardless_of_result_content() {
        use super::{SEARCH_PANEL_TOP_ANCHOR, search_panel_geometry};
        let geo = search_panel_geometry(1360.0, 860.0);
        // 顶部固定锚点（88~110 区间），空态 / 有结果态共用同一几何。
        assert!((88.0..=110.0).contains(&SEARCH_PANEL_TOP_ANCHOR));
        assert_eq!(geo.top, SEARCH_PANEL_TOP_ANCHOR);
        assert_eq!(search_panel_geometry(1360.0, 860.0), geo);
        // 窗口宽度只影响水平居中；高度只影响下方最大可用高度，不动顶部。
        let narrow = search_panel_geometry(800.0, 600.0);
        assert_eq!(narrow.top, geo.top);
        assert_eq!(narrow.width, 540.0_f32.min(776.0));
        assert!(narrow.body_max_h <= geo.body_max_h);
    }

    #[test]
    fn view_state_collapses_empty_and_only_expands_with_content() {
        // 空态永远收成单行，不受残留命中影响。
        assert_eq!(
            panel_view_state(false, false, false, 3),
            PanelViewState::Empty
        );
        assert_eq!(
            panel_view_state(true, true, false, 0),
            PanelViewState::Searching
        );
        assert_eq!(
            panel_view_state(true, false, false, 2),
            PanelViewState::Results
        );
        assert_eq!(
            panel_view_state(true, false, false, 0),
            PanelViewState::NoResults
        );
        assert_eq!(
            panel_view_state(true, false, true, 0),
            PanelViewState::Error
        );
    }

    #[test]
    fn result_order_puts_images_before_clips_and_tracks_shown_cap() {
        let kinds = [
            ItemKind::Article,
            ItemKind::Image,
            ItemKind::Video,
            ItemKind::Image,
        ];
        assert_eq!(ordered_title_indices(&kinds, 4), vec![1, 3, 0, 2]);
        // 只展示前 2 条时，顺序仍稳定。
        assert_eq!(ordered_title_indices(&kinds, 2), vec![1, 0]);
        assert!(ordered_title_indices(&kinds, 0).is_empty());
    }

    #[test]
    fn highlight_spans_find_tokens_case_insensitive_and_merge() {
        let spans = title_highlight_spans("Sunset 海边 Sunset", "sunset 海");
        assert_eq!(spans, vec![(0, 6), (7, 10), (14, 20)]);
        // 重叠 tokens 合并。
        let spans = title_highlight_spans("abcde", "ab bc");
        assert_eq!(spans, vec![(0, 3)]);
        assert!(title_highlight_spans("标题", "").is_empty());
    }

#[test]
fn panel_types_count_and_group_in_design_order_with_caps() {
    fn item(id: &str, kind: crate::api::ItemKind) -> crate::api::ItemSummary {
        crate::api::ItemSummary {
            id: id.into(), title: id.into(), kind, ext: "png".into(), width: 10, height: 10,
            bytes: 1, added_at: 0, favorite: false, tags: Vec::new(), palette: Vec::new(),
            source_url: None, author: None, excerpt: None, reading_min: 0, duration_ms: 0,
            expected_bytes: None, read: true, highlight_count: 0, has_cover: false,
            platform: None, video_ready: false, site_icon: None, origin: None, rating: 0,
            is_live_photo: false,
            live_photo_video: None,
        }
    }
    use super::{PanelRowRef, PanelType, count_panel_types, panel_type_count, plan_panel_groups};
    use crate::api::ItemKind;
    let mut titles = vec![item("a1", ItemKind::Article), item("a2", ItemKind::Article)];
    for i in 0..8 { titles.push(item(&format!("i{i}"), ItemKind::Image)); }
    titles.push(item("v1", ItemKind::Video));
    use crate::api::{AnnotationHit, FolderHit};
    let annotations = vec![
        AnnotationHit {
            item_id: "a1".into(),
            item_title: "a1".into(),
            item_kind: ItemKind::Article,
            highlight_id: "hl1".into(),
            quote: "真实引文".into(),
            note: "真实批注".into(),
            color: "yellow".into(),
            created_at: 10,
            added_at: 10,
        },
        AnnotationHit {
            item_id: "a2".into(),
            item_title: "a2".into(),
            item_kind: ItemKind::Article,
            highlight_id: "hl2".into(),
            quote: "另一条引文".into(),
            note: String::new(),
            color: "blue".into(),
            created_at: 20,
            added_at: 20,
        },
    ];
    let folders = vec![FolderHit {
        id: "f1".into(),
        name: "旅行相册".into(),
        path: "根目录".into(),
        item_count: 4,
        scope: crate::api::ScopeFilter::Gallery,
    }];
    let counts = count_panel_types(&titles, 1, annotations.len(), folders.len());
    assert_eq!(counts, [15, 8, 3, 1, 2, 1]);
    assert_eq!(panel_type_count(&counts, PanelType::All), 15);
    assert_eq!(panel_type_count(&counts, PanelType::Article), 3);
    assert_eq!(panel_type_count(&counts, PanelType::Annotation), 2);
    assert_eq!(panel_type_count(&counts, PanelType::Folder), 1);

    let groups = plan_panel_groups(
        PanelType::All,
        &titles,
        1,
        &annotations,
        annotations.len(),
        &folders,
        folders.len(),
    );
    let kinds: Vec<PanelType> = groups.iter().map(|g| g.kind).collect();
    assert_eq!(
        kinds,
        vec![
            PanelType::Article,
            PanelType::Image,
            PanelType::Video,
            PanelType::Annotation,
            PanelType::Folder,
        ]
    );
    assert_eq!(groups[0].count, 3);
    assert_eq!(groups[0].rows.len(), 2);
    assert!(groups[0].truncated);
    assert_eq!(groups[0].rows[0], PanelRowRef::Title(0));
    assert_eq!(groups[1].count, 8);
    assert_eq!(groups[1].rows.len(), 6);
    assert!(groups[1].truncated);
    assert_eq!(groups[2].count, 1);
    assert!(!groups[2].truncated);
    assert_eq!(groups[3].count, 2);
    assert_eq!(groups[3].rows, vec![PanelRowRef::Annotation(0), PanelRowRef::Annotation(1)]);
    assert!(!groups[3].truncated);
    assert_eq!(groups[4].rows, vec![PanelRowRef::Folder(0)]);

    let articles = plan_panel_groups(
        PanelType::Article,
        &titles,
        1,
        &annotations,
        annotations.len(),
        &folders,
        folders.len(),
    );
    assert_eq!(articles.len(), 1);
    assert_eq!(articles[0].rows.len(), 3);
    assert!(!articles[0].truncated);
    assert_eq!(articles[0].rows[2], PanelRowRef::Body(0));
    let images = plan_panel_groups(
        PanelType::Image,
        &titles,
        1,
        &annotations,
        annotations.len(),
        &folders,
        folders.len(),
    );
    assert_eq!(images[0].rows.len(), 8);
    let annotation_tab = plan_panel_groups(
        PanelType::Annotation,
        &titles,
        1,
        &annotations,
        annotations.len(),
        &folders,
        folders.len(),
    );
    assert_eq!(annotation_tab[0].rows.len(), 2);
    let folder_tab = plan_panel_groups(
        PanelType::Folder,
        &titles,
        1,
        &annotations,
        annotations.len(),
        &folders,
        folders.len(),
    );
    assert_eq!(folder_tab[0].rows, vec![PanelRowRef::Folder(0)]);
    // 单类型标签全显：3 条批注不截断；全部标签下非图片组上限 2。
    let three_annotations = annotations.iter().cloned().chain(annotations.first().cloned()).collect::<Vec<_>>();
    let capped = plan_panel_groups(
        PanelType::All,
        &titles,
        0,
        &three_annotations,
        three_annotations.len(),
        &folders,
        folders.len(),
    );
    let ann_group = capped.iter().find(|g| g.kind == PanelType::Annotation).unwrap();
    assert_eq!(ann_group.count, 3);
    assert_eq!(ann_group.rows.len(), 2);
    assert!(ann_group.truncated);
    let ann_full = plan_panel_groups(
        PanelType::Annotation,
        &titles,
        0,
        &three_annotations,
        three_annotations.len(),
        &folders,
        folders.len(),
    );
    assert_eq!(ann_full[0].rows.len(), 3);
    assert!(!ann_full[0].truncated);
}

#[test]
fn annotation_and_folder_totals_drive_counts_and_truncation_but_rows_stay_real() {
    use super::{count_panel_types, plan_panel_groups, search_multi_button_visible, PanelType};
    use crate::api::{AnnotationHit, FolderHit, ItemKind, ScopeFilter};
    let ann = AnnotationHit {
        item_id: "a1".into(),
        item_title: "a1".into(),
        item_kind: ItemKind::Article,
        highlight_id: "hl1".into(),
        quote: "真实引文".into(),
        note: "真实批注".into(),
        color: "yellow".into(),
        created_at: 1,
        added_at: 1,
    };
    let folder = FolderHit {
        id: "f1".into(),
        name: "真实文件夹".into(),
        path: String::new(),
        item_count: 3,
        scope: ScopeFilter::Gallery,
    };
    // 页面只取回 1 条，但真实总数为 40 / 12；类型计数与组头计数必须用总数。
    let counts = count_panel_types(&[], 0, 40, 12);
    assert_eq!(counts, [52, 0, 0, 0, 40, 12]);
    let all = plan_panel_groups(PanelType::All, &[], 0, &[ann.clone()], 40, &[folder.clone()], 12);
    let ann_g = all.iter().find(|g| g.kind == PanelType::Annotation).unwrap();
    assert_eq!((ann_g.count, ann_g.rows.len(), ann_g.truncated), (40, 1, true));
    let folder_g = all.iter().find(|g| g.kind == PanelType::Folder).unwrap();
    assert_eq!((folder_g.count, folder_g.rows.len(), folder_g.truncated), (12, 1, true));
    let only_ann = plan_panel_groups(PanelType::Annotation, &[], 0, &[ann], 40, &[], 0);
    assert_eq!((only_ann[0].count, only_ann[0].rows.len(), only_ann[0].truncated), (40, 1, true));

    // 多选按钮：多选态/空词始终可用；非空词仅在有图片命中时显示。
    assert!(search_multi_button_visible(true, false, 0));
    assert!(search_multi_button_visible(false, true, 0));
    assert!(search_multi_button_visible(false, false, 1));
    assert!(!search_multi_button_visible(false, false, 0));
}

#[test]
fn empty_query_with_type_source_filters_or_multi_is_browse_and_renders_results() {
    use super::{
        panel_browse_active, panel_view_state_with_external, PanelScope, PanelSourceFilter,
        PanelType, PanelViewState,
    };
    assert!(!panel_browse_active(
        PanelScope::All,
        PanelType::All,
        PanelSourceFilter::All,
        false,
        false,
    ));
    assert!(panel_browse_active(
        PanelScope::All,
        PanelType::Image,
        PanelSourceFilter::All,
        false,
        false,
    ));
    assert!(panel_browse_active(
        PanelScope::All,
        PanelType::All,
        PanelSourceFilter::Quiet,
        false,
        false,
    ));
    assert!(panel_browse_active(
        PanelScope::All,
        PanelType::All,
        PanelSourceFilter::All,
        true,
        false,
    ));
    assert!(panel_browse_active(
        PanelScope::All,
        PanelType::All,
        PanelSourceFilter::All,
        false,
        true,
    ));
    // 空词 + 组合筛选/类型/多选：走真实全库命中后按 Results 渲染，不再误判 Empty/NoResults。
    assert_eq!(
        panel_view_state_with_external(true, false, false, false, 3),
        PanelViewState::Results
    );
    assert_eq!(
        panel_view_state_with_external(true, false, false, false, 0),
        PanelViewState::NoResults
    );
}
