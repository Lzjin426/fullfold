//! ^K 搜索面板外部图片合并、状态与入口回归。
use crate::api::{ExternalItemOrigin, ItemKind, ItemSourceKind, ItemSummary};
use crate::ui::search_panel::{merge_panel_title_hits, panel_view_state_with_external, PanelViewState};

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
