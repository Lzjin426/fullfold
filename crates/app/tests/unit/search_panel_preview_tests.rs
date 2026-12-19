    use super::*;
    use crate::ui::search_panel::v3::{sync_search_panel_width, SEARCH_WIDTH_MS};

    #[::core::prelude::v1::test]
    fn preview_toggle_hides_without_hits_and_selected_row_scroll_is_minimal() {
        assert!(!search_preview_toggle_visible(false, 0, 0));
        assert!(search_preview_toggle_visible(false, 0, 1));
        assert!(search_preview_toggle_visible(true, 1, 0));
        assert!(!search_preview_toggle_visible(true, 0, 0));
        // 滚动目标：已在视口内不动；在下方/上方才做最小滚动并留 8px 边距。
        assert_eq!(search_scroll_target_for_row(100.0, 62.0, 300.0, 0.0), None);
        assert_eq!(
            search_scroll_target_for_row(500.0, 62.0, 300.0, 0.0),
            Some(270.0)
        );
        assert_eq!(
            search_scroll_target_for_row(40.0, 62.0, 300.0, 200.0),
            Some(32.0)
        );
        // 真实布局行位置：首组标题 29 + 两条文章 62*2；图片组标题 35 后网格首行从 pad 起算。
        use crate::ui::search_panel::{
            plan_panel_groups, search_selected_row_y_range, PanelType,
        };
        use crate::api::ItemKind;
        let item = |id: &str, kind| crate::api::ItemSummary {
            id: id.into(), title: id.into(), kind, ext: "png".into(), width: 100, height: 100,
            bytes: 1, added_at: 0, favorite: false, tags: Vec::new(), palette: Vec::new(),
            source_url: None, author: None, excerpt: None, reading_min: 0, duration_ms: 0,
            expected_bytes: None, read: true, highlight_count: 0, has_cover: false,
            platform: None, video_ready: false, site_icon: None, origin: None, rating: 0,
        };
        let titles = vec![
            item("a1", ItemKind::Article),
            item("a2", ItemKind::Article),
            item("i1", ItemKind::Image),
            item("i2", ItemKind::Image),
            item("i3", ItemKind::Image),
            item("i4", ItemKind::Image),
        ];
        let slices = plan_panel_groups(PanelType::All, &titles, 0, &[], 0, &[], 0);
        let (top, height) = search_selected_row_y_range(&slices, true, 600.0, 0).unwrap();
        assert_eq!((top, height), (8.0 + 29.0, 62.0));
        let (top, height) = search_selected_row_y_range(&slices, true, 600.0, 1).unwrap();
        assert_eq!((top, height), (8.0 + 29.0 + 62.0, 62.0));
        // 图片组为 3 列网格：首块从图片组标题 35 之后开始，高度按真实瓦片尺寸。
        let (top, height) = search_selected_row_y_range(&slices, true, 600.0, 2).unwrap();
        assert!(height > 62.0);
        assert!(top >= 8.0 + 29.0 + 2.0 * 62.0 + 35.0);
        assert!(search_selected_row_y_range(&slices, true, 600.0, 99).is_none());
    }

    #[::core::prelude::v1::test]
    fn split_visible_guards_empty_collapsed_and_narrow() {
        assert!(!search_split_visible(false, true, 5, 1280.0));
        assert!(!search_split_visible(true, false, 5, 1280.0));
        assert!(!search_split_visible(true, true, 0, 1280.0));
        assert!(!search_split_visible(true, true, 5, 800.0));
        assert!(search_split_visible(true, true, 1, 860.0));
    }

    #[::core::prelude::v1::test]
    fn filtered_empty_state_and_result_rows_use_actual_content_height() {
        let empty_h = super::frame::search_body_content_h(
            false, PanelViewState::NoResults, true, 0.0,
        );
        assert_eq!(empty_h, super::frame::SEARCH_FILTERED_EMPTY_BODY_H);
        assert!(empty_h >= 110.0, "filtered empty state must not be clipped to 60px: {empty_h}");
        assert_eq!(
            super::frame::search_body_content_h(false, PanelViewState::Results, false, 321.0),
            321.0
        );
        // 两行文本结果行真实高度 62px（42px 内容 + 上下各 10px）；分组标题首组 29 / 其余 35。
        assert_eq!(super::frame::SEARCH_RESULT_ROW_H, 62.0);
        assert_eq!(super::frame::SEARCH_RESULT_GROUP_HEADER_H, 35.0);
        let list_pad = super::frame::SEARCH_RESULT_LIST_PAD_TOP + super::frame::SEARCH_RESULT_LIST_PAD_BOTTOM;
        let clips = estimate_search_list_height(0, 2, 0, false, 948.0);
        let bodies = estimate_search_list_height(0, 0, 2, false, 948.0);
        assert_eq!(clips, bodies);
        assert_eq!(clips, list_pad + 2.0 * 62.0);
        let headers = estimate_search_list_height(0, 2, 0, true, 948.0);
        assert_eq!(headers, list_pad + 35.0 + 2.0 * 62.0);
    }

    #[::core::prelude::v1::test]
    fn few_results_hide_source_bar_unless_filtered_or_pending() {
        assert!(search_panel_is_few(false, PanelType::All, 2, false, 2));
        assert!(search_panel_is_few(false, PanelType::All, 8, false, 1));
        assert!(!search_panel_is_few(false, PanelType::All, 5, false, 2));
        assert!(!search_panel_is_few(true, PanelType::All, 1, false, 1));
        assert!(!search_show_source_bar(true, PanelSourceFilter::All, false));
        assert!(search_show_source_bar(true, PanelSourceFilter::Local, false));
        assert!(search_show_source_bar(true, PanelSourceFilter::All, true));
        assert!(search_show_source_bar(false, PanelSourceFilter::All, false));
    }

    #[::core::prelude::v1::test]
    fn height_width_and_preview_fade_timings_interrupt_and_reduce_motion() {
        assert_eq!(SEARCH_EXPAND_MS, 285.0);
        assert_eq!(SEARCH_COLLAPSE_MS, 180.0);
        assert_eq!(SEARCH_WIDTH_MS, 270.0);
        let t0 = Instant::now();
        let mut v3 = SearchPanelV3State::new(1280.0);
        sync_search_panel_height(&mut v3, 300.0, true, false, t0);
        let t_mid = t0 + Duration::from_millis(120);
        let mid_h = v3.height_anim.value(t_mid);
        assert!(mid_h > 0.0 && mid_h < 300.0);
        // 中途打断收起：新起点连续不跳。
        sync_search_panel_height(&mut v3, 0.0, false, false, t_mid);
        assert!((v3.height_anim.value(t_mid) - mid_h).abs() < 1e-3);
        assert_eq!(v3.height_anim.value(t_mid + Duration::from_millis(200)), 0.0);
        // 宽 270ms 打断连续；双栏定稿宽度 948。
        sync_search_panel_width(&mut v3, 948.0, false, t0);
        let mid_w = v3.width_anim.value(t_mid);
        assert!(mid_w > 626.0 && mid_w < 948.0);
        sync_search_panel_width(&mut v3, 626.0, false, t_mid);
        assert!((v3.width_anim.value(t_mid) - mid_w).abs() < 1e-3);
        assert_eq!(v3.width_anim.value(t_mid + Duration::from_millis(280)), 626.0);
        // 减弱动效瞬时落位。
        sync_search_panel_height(&mut v3, 400.0, true, true, t_mid);
        assert_eq!(v3.height_anim.value(t_mid), 400.0);
        // 预览切换淡入：第四版 peekIn 230ms ease，起点 -6px，落位 0。
        let a0 = sync_search_preview_fade(&mut v3, "t:1", false, t0);
        assert!(a0 < 0.05);
        assert_eq!(search_preview_fade_frame(a0), (a0, -6.0));
        let mid_a = sync_search_preview_fade(&mut v3, "t:1", false, t0 + Duration::from_millis(160));
        assert!(mid_a > 0.5 && mid_a < 0.99, "160ms 应仍在 230ms 过渡中: {mid_a}");
        let end_a = sync_search_preview_fade(&mut v3, "t:1", false, t0 + Duration::from_millis(230));
        assert!(end_a >= 0.999, "230ms 应落位: {end_a}");
        assert_eq!(search_preview_fade_frame(end_a), (1.0, 0.0));
        assert_eq!(sync_search_preview_fade(&mut v3, "t:2", true, t0), 1.0);
        // 关闭预览分栏后清 key，再次打开同一结果会重新播放淡入。
        reset_search_preview_fade_if_hidden(&mut v3, false);
        assert!(v3.preview_fade_key.is_none());
        reset_search_preview_fade_if_hidden(&mut v3, true);
        let replay = sync_search_preview_fade(&mut v3, "t:1", false, t0);
        assert!(replay < 0.05);
        assert_eq!(format_video_duration(125_000), "2:05");
        assert_eq!(format_video_duration(3_723_000), "1:02:03");
    }

    #[::core::prelude::v1::test]
    fn article_results_use_thumbnail_slot_when_real_image_is_ready() {
        use crate::api::ItemKind;
        use crate::ui::search_panel::results_ui::item_row_uses_thumb_kind;
        assert!(item_row_uses_thumb_kind(ItemKind::Image, false));
        assert!(item_row_uses_thumb_kind(ItemKind::Article, true));
        assert!(!item_row_uses_thumb_kind(ItemKind::Article, false));
        assert!(!item_row_uses_thumb_kind(ItemKind::Video, true));

        let mut v3 = SearchPanelV3State::new(1280.0);
        assert!(!v3.take_popup_trigger_pressed());
        v3.mark_popup_trigger_pressed();
        assert!(v3.take_popup_trigger_pressed());
        assert!(!v3.take_popup_trigger_pressed());
        v3.mark_popup_trigger_pressed();
        v3.reset_on_clear();
        assert!(!v3.popup_trigger_pressed);
    }

    #[::core::prelude::v1::test]
    fn clearing_auto_switched_image_tab_restores_recents_when_empty() {
        use crate::ui::search_panel::{FilterRating, PanelType, SearchPanelV3State};
        let mut v3 = SearchPanelV3State::new(1280.0);
        // 空词从「全部」自动切到「图片」：清掉条件后恢复原标签。
        v3.note_image_filter_tab(PanelType::All);
        v3.filters.rating = Some(FilterRating::FourPlus);
        assert_eq!(v3.take_image_filter_tab_restore(true, true), None);
        v3.filters.rating = None;
        assert_eq!(v3.take_image_filter_tab_restore(true, true), Some(PanelType::All));
        assert_eq!(v3.take_image_filter_tab_restore(true, true), None);
        // 用户本来就在「图片」标签时手动切到「图片」不记录原标签。
        v3.note_image_filter_tab(PanelType::Image);
        assert_eq!(v3.image_filter_prev_tab, None);
        // 仍有多选/来源条件或非空词时不回退标签。
        v3.note_image_filter_tab(PanelType::All);
        assert_eq!(v3.take_image_filter_tab_restore(true, false), None);
        v3.multi_mode = true;
        assert_eq!(v3.take_image_filter_tab_restore(true, true), None);
        v3.multi_mode = false;
        assert_eq!(v3.take_image_filter_tab_restore(false, true), None);
        v3.clear_image_filter_tab();
        assert_eq!(v3.take_image_filter_tab_restore(true, true), None);
    }
