//! ^K 搜索面板外部图片合并、状态与入口回归。
use crate::api::{ExternalItemOrigin, ItemKind, ItemSourceKind, ItemSummary};
use crate::ui::search_panel::{
    count_panel_sources, filter_panel_title_hits, merge_panel_title_hits,
    panel_view_state_with_external, PanelSourceFilter, PanelViewState,
};

    fn panel_item(id: &str, kind: ItemKind, external: bool) -> ItemSummary {
        ItemSummary {
            id: id.to_string(),
            title: id.to_string(),
            kind,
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
            rating: 0,
            origin: external.then(|| ExternalItemOrigin {
                source: ItemSourceKind::Quiet,
                repo_id: "repo".into(),
                repo_name: "Quiet 笔记库".into(),
                source_id: "fes_a".into(),
                root: "/ext".into(),
                rel: "a.png".into(),
                folder: ".assets".into(),
            }),
        }
    }

    #[test]
    fn merged_title_hits_put_external_images_before_internal_clips() {
        let internal = vec![
            panel_item("clip-1", ItemKind::Article, false),
            panel_item("img-int-1", ItemKind::Image, false),
            panel_item("img-int-2", ItemKind::Image, false),
        ];
        let external = vec![panel_item("ext-q-1", ItemKind::Image, true)];
        let merged = merge_panel_title_hits(&internal, &external);
        let ids: Vec<&str> = merged.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["img-int-1", "img-int-2", "ext-q-1", "clip-1"]
        );
        assert!(merged[2].origin.is_some());
        // 仅图像范围：里外图片都在，剪藏不混入。
        assert_eq!(merged.iter().filter(|i| i.kind == ItemKind::Image).count(), 3);
    }

    #[test]
    fn external_pending_keeps_searching_only_when_no_hits_and_results_win_when_hits_exist() {
        // 内部 0 命中、外部待回：显示搜索中而不是“未找到”。
        assert_eq!(
            panel_view_state_with_external(true, false, true, false, 0),
            PanelViewState::Searching
        );
        // 内部已有命中、外部待回：先展示内部结果。
        assert_eq!(
            panel_view_state_with_external(true, false, true, false, 2),
            PanelViewState::Results
        );
        // 外部独有命中到达：进入结果态（底栏“筛选全部”可见）。
        assert_eq!(
            panel_view_state_with_external(true, false, false, false, 1),
            PanelViewState::Results
        );
        // 内部与外部都无命中：未找到。
        assert_eq!(
            panel_view_state_with_external(true, false, false, false, 0),
            PanelViewState::NoResults
        );
        assert_eq!(
            panel_view_state_with_external(false, false, false, false, 0),
            PanelViewState::Empty
        );
    }

    #[test]
    fn source_filter_counts_and_filters_all_sources_including_eagle() {
        let mut ext_obs = panel_item("ext-o", ItemKind::Image, true);
        ext_obs.origin.as_mut().unwrap().source = ItemSourceKind::Obsidian;
        let mut ext_fld = panel_item("ext-f", ItemKind::Image, true);
        ext_fld.origin.as_mut().unwrap().source = ItemSourceKind::Folder;
        let mut ext_eagle = panel_item("ext-e", ItemKind::Image, true);
        ext_eagle.origin.as_mut().unwrap().source = ItemSourceKind::Eagle;
        let internal = vec![panel_item("local-1", ItemKind::Image, false)];
        let external = vec![
            panel_item("ext-q", ItemKind::Image, true),
            ext_obs,
            ext_fld,
            ext_eagle,
        ];
        let counts = count_panel_sources(&internal, &external, 2);
        assert_eq!(counts[0], (PanelSourceFilter::All, 7));
        assert_eq!(counts[1], (PanelSourceFilter::Local, 3));
        assert_eq!(counts[2], (PanelSourceFilter::Quiet, 1));
        assert_eq!(counts[3], (PanelSourceFilter::Obsidian, 1));
        assert_eq!(counts[4], (PanelSourceFilter::Folder, 1));
        assert_eq!(counts[5], (PanelSourceFilter::Eagle, 1));

        let merged = merge_panel_title_hits(&internal, &external);
        assert_eq!(filter_panel_title_hits(&merged, PanelSourceFilter::Quiet).len(), 1);
        assert_eq!(filter_panel_title_hits(&merged, PanelSourceFilter::Local).len(), 1);
        assert_eq!(filter_panel_title_hits(&merged, PanelSourceFilter::Eagle).len(), 1);
        assert!(!PanelSourceFilter::Quiet.includes_internal_body());
        assert!(PanelSourceFilter::Local.includes_internal_body());
        assert_eq!(PanelSourceFilter::ALL_OPTIONS.len(), 6);
    }

    #[test]
    fn search_panel_v3_expand_filters_and_external_readonly_guard() {
        use std::time::Duration;
        use web_time::Instant;
        use crate::ui::search_panel::{
            panel_browse_active, partition_checked_internal, search_panel_should_expand,
            sync_search_panel_expand, ImageOrientation, ImageSizeBucket, PanelFilters,
            PanelScope, PanelSourceFilter, PanelType, SearchPanelV3State,
        };
        // 打开为空：只显示横条；最近搜索仅手动打开。
        assert!(!search_panel_should_expand("", PanelScope::All, false, false, false, false));
        assert!(!search_panel_should_expand("   ", PanelScope::All, false, false, false, false));
        assert!(!search_panel_should_expand("图:", PanelScope::All, false, false, false, false));
        assert!(search_panel_should_expand("", PanelScope::All, false, true, false, false));
        assert!(search_panel_should_expand("", PanelScope::All, false, false, true, false));
        // IME 组字期间有词展开、无词保持原态不闪烁。
        assert!(search_panel_should_expand("g", PanelScope::All, true, false, false, false));
        assert!(!search_panel_should_expand("", PanelScope::All, true, false, false, false));
        assert!(search_panel_should_expand("", PanelScope::All, true, false, false, true));
        // 空词浏览条件（类型/来源/筛选/多选）纳入展开判断，并与纯最近搜索态区分。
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
        assert!(search_panel_should_expand("", PanelScope::All, false, false, true, false));

        // 285ms 展开 / 180ms 收起；连续键入不重播；减弱动画直接落位。
        let t0 = Instant::now();
        let mut v3 = SearchPanelV3State::new(1280.0);
        // 第 4 版精修稿：默认不自动开双栏，需主动切换。
        assert!(!v3.preview_open);
        assert!(!v3.history_open);
        assert!(sync_search_panel_expand(&mut v3, true, false, t0));
        let mid = v3.expand_anim.value(t0 + Duration::from_millis(140));
        assert!(mid > 0.1 && mid < 0.99);
        assert!(!sync_search_panel_expand(&mut v3, true, false, t0 + Duration::from_millis(140)));
        v3.preview_open = true;
        assert!(sync_search_panel_expand(&mut v3, false, false, t0 + Duration::from_millis(300)));
        // 收起时自动退出双栏预览，避免下次展开残留宽壳。
        assert!(!v3.preview_open);
        assert!(v3.expand_anim.done(t0 + Duration::from_millis(500)));
        assert_eq!(v3.expand_anim.value(t0 + Duration::from_millis(500)), 0.0);
        assert!(sync_search_panel_expand(&mut v3, true, true, t0 + Duration::from_millis(600)));
        assert_eq!(v3.expand_anim.value(t0 + Duration::from_millis(600)), 1.0);

        // 组合筛选与外部只读隔离。
        let mut wide = panel_item("w1", ItemKind::Image, false);
        wide.width = 3000;
        wide.height = 2000;
        wide.ext = "jpeg".to_string();
        let mut ext = panel_item("e1", ItemKind::Image, true);
        ext.width = 1000;
        ext.height = 1000;
        ext.ext = "png".to_string();
        let f = PanelFilters {
            orientation: Some(ImageOrientation::Landscape),
            ext: Some("JPG"),
            size: Some(ImageSizeBucket::Large),
            ..Default::default()
        };
        assert!(f.matches(&wide));
        assert!(!f.matches(&ext));
        let (internal, external) = partition_checked_internal(
            &["w1".to_string(), "e1".to_string()],
            &[wide, ext],
        );
        assert_eq!(internal, vec!["w1".to_string()]);
        assert_eq!(external, 1);
    }

    #[test]
    fn eagle_single_char_single_result_zero_and_source_switch_fallback() {
        use crate::ui::search_panel::{search_source_row_placement, PanelScope};
        let mut eagle = panel_item("ext-eagle", ItemKind::Image, true);
        let origin = eagle.origin.as_mut().unwrap();
        origin.source = ItemSourceKind::Eagle;
        origin.repo_name = "Eagle 图库".into();
        origin.rel = "eagle.png".into();
        let internal: Vec<ItemSummary> = Vec::new();
        let external = vec![eagle];
        let merged = merge_panel_title_hits(&internal, &external);
        assert_eq!(merged.len(), 1);
        let counts = count_panel_sources(&internal, &external, 0);
        assert_eq!(counts[5], (PanelSourceFilter::Eagle, 1));
        // 单字单条：不留独立来源行；筛选面板打开时在筛选区内切换来源。
        let closed = search_source_row_placement(
            PanelScope::All, true, 1, 1, false, false, PanelSourceFilter::All,
        );
        assert_eq!(
            (closed.standalone, closed.controls_in_filters, closed.active_chip),
            (false, false, false)
        );
        let open = search_source_row_placement(
            PanelScope::All, true, 1, 1, false, true, PanelSourceFilter::All,
        );
        assert_eq!((open.standalone, open.controls_in_filters), (false, true));
        // 选 Eagle 保留唯一命中；切 Local 为零结果，进入可一键回退的筛选空态。
        let eagle_hits = filter_panel_title_hits(&merged, PanelSourceFilter::Eagle);
        assert_eq!(eagle_hits.len(), 1);
        let local_hits = filter_panel_title_hits(&merged, PanelSourceFilter::Local);
        assert!(local_hits.is_empty());
        let filtered_empty = PanelSourceFilter::Local != PanelSourceFilter::All
            && counts[0].1 > 0
            && local_hits.is_empty();
        assert!(filtered_empty);
        // 已选来源且独立来源行隐藏时保留紧凑可清除 chip；零结果同样可清除。
        let active = search_source_row_placement(
            PanelScope::All, true, 0, 0, false, false, PanelSourceFilter::Local,
        );
        assert!(active.active_chip && !active.standalone);
        // 清除来源退回 All 恢复唯一命中。
        assert_eq!(
            filter_panel_title_hits(&merged, PanelSourceFilter::All).len(),
            1
        );
        // 查询本身零结果：筛选区内仍可切换来源，不留独立来源行。
        let zero_open = search_source_row_placement(
            PanelScope::All, true, 0, 0, false, true, PanelSourceFilter::Eagle,
        );
        assert!(zero_open.controls_in_filters && !zero_open.standalone);
        // 完整结果仍显示独立来源行；筛选展开时改为筛选区内切换。
        let many = search_source_row_placement(
            PanelScope::All, true, 4, 2, false, false, PanelSourceFilter::All,
        );
        assert_eq!((many.standalone, many.controls_in_filters), (true, false));
        let many_open = search_source_row_placement(
            PanelScope::All, true, 4, 2, false, true, PanelSourceFilter::All,
        );
        assert_eq!((many_open.standalone, many_open.controls_in_filters), (false, true));
    }


#[test]
fn multi_toggle_export_layer_and_batch_export_ids_contracts() {
    use crate::ui::search_panel::{
        partition_checked_internal, search_batch_export_ids, search_export_overlay_above_search,
        toggle_checked_id,
    };
    let mut checked = Vec::new();
    assert!(toggle_checked_id(&mut checked, "img_a"));
    assert_eq!(checked, vec!["img_a".to_string()]);
    assert!(!toggle_checked_id(&mut checked, "img_a"));
    assert!(checked.is_empty());
    // 导出浮层仅在搜索面板开启时叠在搜索层之上；其余情况保持原底层弹层通道。
    assert!(search_export_overlay_above_search(true, true));
    assert!(!search_export_overlay_above_search(true, false));
    assert!(!search_export_overlay_above_search(false, true));
    // 批量导出按勾选顺序保留命中项；外部只读 ID 原样交给统一导出浮层跳过并提示。
    let hits = vec![
        panel_item("img_a", ItemKind::Image, false),
        panel_item("ext:q:a.png", ItemKind::Image, true),
        panel_item("ext:q:b.png", ItemKind::Image, true),
    ];
    let ids = search_batch_export_ids(
        &["ext:q:a.png".into(), "img_a".into(), "stale".into()],
        &hits,
    );
    assert_eq!(ids, vec!["ext:q:a.png".to_string(), "img_a".to_string()]);
    assert_eq!(
        partition_checked_internal(&ids, &hits),
        (vec!["img_a".to_string()], 1)
    );
}

#[test]
fn preview_detail_request_identity_rejects_stale_and_reset_allows_resend() {
    use std::time::Duration;
    use web_time::Instant;
    use crate::ui::search_panel::{sync_search_panel_expand, SearchPanelV3State};

    let mut v3 = SearchPanelV3State::new(1280.0);
    let t0 = Instant::now();
    assert!(sync_search_panel_expand(&mut v3, true, false, t0));
    v3.source_menu_open = true;
    assert!(sync_search_panel_expand(&mut v3, false, false, t0 + Duration::from_millis(300)));
    assert!(!v3.source_menu_open, "收起搜索面板必须关闭来源下拉");

    let same = "same-item-id";
    assert!(v3.begin_preview_detail_request(1, 10, same));
    assert!(!v3.begin_preview_detail_request(1, 11, same), "同库同条目在途不得每帧重发");
    assert_eq!(v3.preview_requested_id.as_deref(), Some(same));
    // 旧库代次、错请求号、错条目 ID 的回包都不能结清当前请求。
    assert!(!v3.settle_preview_detail_response(2, 10, same, true));
    assert!(!v3.settle_preview_detail_response(1, 11, same, true));
    assert!(!v3.settle_preview_detail_response(1, 10, "other-item", true));
    assert_eq!(v3.preview_requested_id.as_deref(), Some(same));
    assert!(v3.settle_preview_detail_response(1, 10, same, true));
    assert!(v3.preview_requested_id.is_none());
    assert!(!v3.settle_preview_detail_response(1, 10, same, true), "重复回包不得再次生效");

    // 失败后同一 ID 不自动逐帧重试；换条目允许，清空面板/切库后可重发。
    assert!(v3.begin_preview_detail_request(1, 12, same));
    assert!(v3.settle_preview_detail_response(1, 12, same, false));
    assert!(!v3.begin_preview_detail_request(1, 13, same));
    assert!(v3.begin_preview_detail_request(1, 14, "other-item"));
    v3.source_menu_open = true;
    v3.reset_on_clear();
    assert!(v3.preview_requested_id.is_none());
    assert!(v3.preview_request.is_none());
    assert!(!v3.source_menu_open);
    assert!(
        v3.begin_preview_detail_request(2, 1, same),
        "切库清空后同一 ID 必须能重新请求且带新库代次"
    );
}
