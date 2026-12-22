//! 空状态组件与空间文案单元测试（由 `ui/empty_state.rs` 挂载）。

// 本文件由 `ui/empty_state.rs` 的 tests 模块挂载；显式导入避免引入 gpui 的 `test` 宏。
use super::{
    classify_empty_state, empty_region_glyph_center_y, glyph_icon, page_empty_content_rect,
    page_empty_glyph_center_y, page_empty_glyph_height, EmptyContext, EmptyGlyph, EmptyScene,
    EmptyStateSpec,
    COMPACT_EMPTY_DESC_SIZE, COMPACT_EMPTY_GAP, COMPACT_EMPTY_LINE_HEIGHT,
    COMPACT_EMPTY_TITLE_SIZE, PAGE_EMPTY_BTN_GAP, PAGE_EMPTY_COPY_GAP, PAGE_EMPTY_DESC_SIZE,
    PAGE_EMPTY_GLYPH_BOX, PAGE_EMPTY_GLYPH_GAP, PAGE_EMPTY_HEADER_H, PAGE_EMPTY_LIFT,
    PAGE_EMPTY_TITLE_SIZE,
};
use crate::{AppSpace, NavSel};

fn ctx<'a>(
    nav: &'a NavSel,
    total: usize,
    search: &'a str,
    filters: usize,
    error: Option<&'a str>,
) -> EmptyContext<'a> {
    EmptyContext {
        space: AppSpace::Gallery,
        nav,
        total_in_space: total,
        search_text: search,
        filter_count: filters,
        load_error: error,
    }
}

#[test]
fn load_error_wins_over_everything() {
    let c = ctx(&NavSel::Inbox, 12, "cat", 2, Some("io error"));
    assert_eq!(classify_empty_state(&c), EmptyScene::LoadError);
}

#[test]
fn filters_and_search_are_no_results() {
    let c = ctx(&NavSel::Inbox, 12, "", 1, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::NoResults);
    let c = ctx(&NavSel::All, 12, "  云海  ", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::NoResults);
}

#[test]
fn first_run_needs_empty_library_and_no_filters() {
    let c = ctx(&NavSel::All, 0, "", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::FirstRun);
    let c = ctx(&NavSel::Inbox, 0, "", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::FirstRun);
}

#[test]
fn inbox_clear_only_when_library_has_content() {
    let c = ctx(&NavSel::Inbox, 9, "", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::InboxClear);
}

#[test]
fn inbox_clear_copy_matches_space() {
    // 剪藏页不再写「新截图和拖进来的内容」；剪藏与图像各说各的收件内容。
    let clips = EmptyContext {
        space: AppSpace::Clips,
        nav: &NavSel::Inbox,
        total_in_space: 9,
        search_text: "",
        filter_count: 0,
        load_error: None,
    };
    let spec = EmptyStateSpec::page(classify_empty_state(&clips), &clips);
    assert!(spec.description.contains("剪藏的文章"), "{}", spec.description);
    assert!(!spec.description.contains("截图"), "{}", spec.description);
    let gallery = ctx(&NavSel::Inbox, 9, "", 0, None);
    let spec = EmptyStateSpec::page(classify_empty_state(&gallery), &gallery);
    assert!(spec.description.contains("导入的图片"), "{}", spec.description);
    assert!(!spec.description.contains("截图"), "{}", spec.description);
}

#[test]
fn trash_empty_is_scoped_to_trash() {
    let c = ctx(&NavSel::Trash, 9, "", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::TrashEmpty);
    let c = ctx(&NavSel::Trash, 0, "", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::TrashEmpty);
}

#[test]
fn folder_tag_archive_get_their_own_scenes() {
    let folder = NavSel::Folder("f1".into());
    let tag = NavSel::Tag("灵感".into());
    assert_eq!(
        classify_empty_state(&ctx(&folder, 10, "", 0, None)),
        EmptyScene::EmptyFolder
    );
    assert_eq!(
        classify_empty_state(&ctx(&tag, 10, "", 0, None)),
        EmptyScene::EmptyTag
    );
    assert_eq!(
        classify_empty_state(&ctx(&NavSel::Archived, 10, "", 0, None)),
        EmptyScene::EmptyArchive
    );
}

#[test]
fn generic_nav_falls_back() {
    let c = ctx(&NavSel::Unread, 10, "", 0, None);
    assert_eq!(classify_empty_state(&c), EmptyScene::Generic);
}

#[test]
fn first_run_has_primary_and_secondary() {
    let c = ctx(&NavSel::All, 0, "", 0, None);
    let scene = classify_empty_state(&c);
    let spec = EmptyStateSpec::page(scene, &c);
    assert_eq!(spec.primary, Some("导入本地图片"));
    assert_eq!(spec.secondary, Some("连接浏览器插件"));
    assert!(spec.primary_imports);
    assert!(!spec.primary_connect);
}

#[test]
fn clips_first_run_uses_connect_as_primary() {
    let c = EmptyContext {
        space: AppSpace::Clips,
        nav: &NavSel::All,
        total_in_space: 0,
        search_text: "",
        filter_count: 0,
        load_error: None,
    };
    let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
    assert_eq!(spec.primary, Some("连接浏览器插件"));
    assert!(spec.primary_connect);
    assert!(!spec.primary_imports);
    assert!(spec.secondary.is_none());
    assert!(!spec.description.contains("导入本地图片"));
    // 场景 58：book-open 线稿 + 「还没有剪藏」+ 「连接浏览器插件，保存第一篇网页。」
    assert_eq!(spec.glyph, EmptyGlyph::BookOpen);
    assert_eq!(spec.title, "还没有剪藏");
    assert_eq!(spec.description, "连接浏览器插件，保存第一篇网页。");
}

#[test]
fn inbox_and_trash_have_no_buttons() {
    let c = ctx(&NavSel::Inbox, 5, "", 0, None);
    let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
    assert!(spec.primary.is_none() && spec.secondary.is_none());
    let c = ctx(&NavSel::Trash, 5, "", 0, None);
    let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
    assert!(spec.primary.is_none() && spec.secondary.is_none());
}

#[test]
fn no_results_mentions_search_term_and_offers_clear() {
    let c = ctx(&NavSel::All, 8, "海边 日落", 1, None);
    let spec = EmptyStateSpec::page(classify_empty_state(&c), &c);
    assert!(spec.title.contains("海边 日落"));
    assert_eq!(spec.secondary, Some("清空搜索和筛选"));
    assert!(spec.primary.is_none());
}

#[test]
fn no_placeholder_language_like_temporarily_no_data() {
    for scene in [
        EmptyScene::FirstRun,
        EmptyScene::InboxClear,
        EmptyScene::TrashEmpty,
        EmptyScene::NoResults,
        EmptyScene::EmptyFolder,
        EmptyScene::EmptyTag,
        EmptyScene::EmptyArchive,
        EmptyScene::LoadError,
        EmptyScene::Generic,
    ] {
        let c = ctx(&NavSel::All, 0, "", 0, None);
        let spec = EmptyStateSpec::page(scene, &c);
        assert!(!spec.title.contains("暂无数据"));
        assert!(!spec.description.contains("暂无数据"));
    }
}

#[test]
fn trash_empty_copy_matches_space() {
    let clips = EmptyContext {
        space: AppSpace::Clips,
        nav: &NavSel::Trash,
        total_in_space: 5,
        search_text: "",
        filter_count: 0,
        load_error: None,
    };
    let spec = EmptyStateSpec::page(classify_empty_state(&clips), &clips);
    assert_eq!(spec.title, "回收站是空的");
    assert_eq!(spec.description, "移入回收站的剪藏会显示在这里。");
    let gallery = ctx(&NavSel::Trash, 5, "", 0, None);
    let spec = EmptyStateSpec::page(classify_empty_state(&gallery), &gallery);
    assert_eq!(spec.description, "移入回收站的图片会显示在这里。");
}

#[test]
fn page_empty_geometry_is_shared_by_list_and_reader() {
    // 中栏列表空态与阅读区占位共用同一图示底框、图文间距、字号与上移量，
    // 两侧空态因此落在同一垂直基线上。
    assert_eq!(PAGE_EMPTY_GLYPH_BOX, 44.0);
    assert_eq!(PAGE_EMPTY_GLYPH_GAP, 14.0);
    assert_eq!(PAGE_EMPTY_TITLE_SIZE, 15.0);
    assert_eq!(PAGE_EMPTY_DESC_SIZE, 12.5);
    assert_eq!(PAGE_EMPTY_LIFT, 44.0);
}


#[test]
fn page_empty_geometry_constants_are_single_source() {
    assert_eq!(PAGE_EMPTY_HEADER_H, 52.0);
    assert_eq!(PAGE_EMPTY_HEADER_H, crate::ui::metrics::TOP_HEADER_H);
    assert_eq!(
        PAGE_EMPTY_HEADER_H,
        crate::ui::reader_pane::header_layout::READER_HEADER_H
    );
    assert_eq!(PAGE_EMPTY_GLYPH_BOX, 44.0);
    assert_eq!(PAGE_EMPTY_GLYPH_GAP, 14.0);
    assert_eq!(PAGE_EMPTY_TITLE_SIZE, 15.0);
    assert_eq!(PAGE_EMPTY_DESC_SIZE, 12.5);
    assert_eq!(PAGE_EMPTY_COPY_GAP, 5.0);
    assert_eq!(PAGE_EMPTY_LIFT, 44.0);
    assert_eq!(PAGE_EMPTY_BTN_GAP, 14.0);
    assert_eq!(COMPACT_EMPTY_TITLE_SIZE, 13.0);
    assert_eq!(COMPACT_EMPTY_DESC_SIZE, 12.0);
    assert_eq!(COMPACT_EMPTY_GAP, 4.0);
    assert_eq!(COMPACT_EMPTY_LINE_HEIGHT, 1.45);
}

#[test]
fn gallery_first_run_uses_shared_icon_glyph_container() {
    // 图像主画廊首屏空态走共享圆角底框线性图标，不再使用自绘叠卡片插画。
    let c = ctx(&NavSel::All, 0, "", 0, None);
    let scene = classify_empty_state(&c);
    assert_eq!(scene, EmptyScene::FirstRun);
    let spec = EmptyStateSpec::page(scene, &c);
    assert_eq!(spec.glyph, EmptyGlyph::Images);
    assert!(matches!(
        glyph_icon(EmptyGlyph::Images).0,
        gpui_kit::assets::IconName::Images
    ));
    assert!(!glyph_icon(EmptyGlyph::Images).1);
    // 所有场景 / 空间 / 档位的页面级空态图示高度唯一为共享 44px 容器，无 64px 特例。
    for space in [AppSpace::Gallery, AppSpace::Clips] {
        for scene in [
            EmptyScene::FirstRun,
            EmptyScene::InboxClear,
            EmptyScene::TrashEmpty,
            EmptyScene::NoResults,
            EmptyScene::EmptyFolder,
            EmptyScene::EmptyTag,
            EmptyScene::EmptyArchive,
            EmptyScene::LoadError,
            EmptyScene::Generic,
        ] {
            let nav = NavSel::All;
            let c = EmptyContext {
                space,
                nav: &nav,
                total_in_space: 0,
                search_text: "",
                filter_count: 0,
                load_error: None,
            };
            let spec = EmptyStateSpec::page(scene, &c);
            assert_eq!(page_empty_glyph_height(&spec), 44.0);
            assert_eq!(page_empty_glyph_height(&spec), PAGE_EMPTY_GLYPH_BOX);
        }
    }
    // 图像空态（中栏主画廊）与右信息栏空态图示中心 Y 数学差 ≤ 1px。
    for pane_h in [520.0_f32, 720.0, 900.0, 1200.0] {
        let gallery_center = page_empty_glyph_center_y(pane_h, PAGE_EMPTY_HEADER_H);
        let (top, region_h) = page_empty_content_rect(pane_h, PAGE_EMPTY_HEADER_H);
        let inspector_center = top + empty_region_glyph_center_y(region_h);
        assert!((gallery_center - inspector_center).abs() <= 1.0, "h={pane_h}");
    }
    // 生产路径静态绑定：不再存在自绘叠卡片或 64px 特例，图示类型全部映射到共享线性图标。
    let src = include_str!("../../src/ui/empty_state.rs");
    assert!(!src.contains("mini_cards_glyph"));
    assert!(!src.contains("EmptyGlyph::MiniCards"));
    assert!(!src.contains("64.0"));
    assert!(src.contains("EmptyGlyph::Images => (IconName::Images, false)"));
}

#[test]
fn three_columns_and_gallery_share_empty_glyph_baseline() {
    for pane_h in [520.0_f32, 720.0, 900.0, 1200.0] {
        // 左列表 / 中阅读器 / 图像主画廊：整栏空态覆盖全高并扣除共享 52px 顶栏带。
        let clips_list = page_empty_glyph_center_y(pane_h, PAGE_EMPTY_HEADER_H);
        let reader = page_empty_glyph_center_y(pane_h, PAGE_EMPTY_HEADER_H);
        let gallery = page_empty_glyph_center_y(pane_h, PAGE_EMPTY_HEADER_H);
        // 右信息栏：header 走 flow 布局，空态占满其下剩余内容区。
        let (top, region_h) = page_empty_content_rect(pane_h, PAGE_EMPTY_HEADER_H);
        let inspector = top + empty_region_glyph_center_y(region_h);
        assert!((clips_list - reader).abs() <= 1.0, "h={pane_h}");
        assert!((clips_list - inspector).abs() <= 1.0, "h={pane_h}");
        assert!((gallery - inspector).abs() <= 1.0, "h={pane_h}");
        let expected = pane_h * 0.5 - PAGE_EMPTY_LIFT + PAGE_EMPTY_HEADER_H * 0.5;
        assert!((clips_list - expected).abs() <= 0.01, "h={pane_h}");
        // 旧实现（信息栏 pt(40) 顶部挂起裸图标）与共享基线明显错位。
        let old_inspector = PAGE_EMPTY_HEADER_H + 40.0 + 12.0;
        assert!(
            (inspector - old_inspector).abs() > 20.0,
            "inspector={inspector} old={old_inspector}"
        );
    }
}

#[test]
fn inspector_empty_states_use_shared_page_primitives() {
    let panel = include_str!("../../src/ui/inspector/panel.rs");
    let quiet = include_str!("../../src/ui/inspector/quiet.rs");
    assert!(!panel.contains(".pt(px(40.))"), "信息栏空态不得再挂在内容顶部");
    assert!(panel.contains("empty_page_fill("), "普通信息栏空态必须走共享页面级空态");
    assert!(panel.contains("empty_icon_glyph(IconName::FolderOpen"));
    assert!(panel.contains("选择素材以查看详细信息"));
    assert!(panel.contains("在左侧选择一项，这里会显示预览、标签与来源。"));
    assert!(panel.contains("metrics::TOP_HEADER_H"), "信息栏头高度必须走共享顶栏高度");
    assert!(!quiet.contains(".pt(px(40.))"), "Quiet 信息栏空态不得再挂在内容顶部");
    assert!(quiet.contains("empty_page_fill("), "Quiet 信息栏空态必须走共享页面级空态");
    assert!(quiet.contains("empty_icon_glyph(IconName::Images"));
    assert!(quiet.contains("选择图片以查看详细信息"));
    assert!(quiet.contains("在左侧选择一张图片，这里会显示预览、尺寸与来源。"));
    assert!(quiet.contains("metrics::TOP_HEADER_H"), "Quiet 信息栏头高度必须走共享顶栏高度");
}

#[test]
fn external_repo_and_clip_image_empties_use_shared_page_primitives() {
    let gallery = include_str!("../../src/ui/quiet_gallery/gallery.rs");
    let apple = include_str!("../../src/ui/quiet_gallery/apple.rs");
    let date_range = include_str!("../../src/ui/quiet_gallery/apple_date_range.rs");
    let clip_images = include_str!("../../src/ui/content/clip_images.rs");
    assert!(
        !gallery.contains("icon_el(IconName::Images, 28."),
        "外部仓库空态不得再用裸 28px 图标"
    );
    assert!(gallery.contains("quiet_center_state("));
    assert!(date_range.contains("quiet_center_state("));
    assert!(apple.contains("quiet_center_state("));
    assert!(!clip_images.contains(".pt(px(48.))"), "剪藏配图空态不得再挂顶偏移");
    assert!(clip_images.contains("empty_page_fill("));
    assert!(clip_images.contains("empty_page_glyph("));
}

#[test]
fn inspector_and_compact_empty_copy_have_en_translations() {
    for zh in [
        "选择素材以查看详细信息",
        "选择图片以查看详细信息",
        "在左侧选择一项，这里会显示预览、标签与来源。",
        "在左侧选择一张图片，这里会显示预览、尺寸与来源。",
        "在左侧选中文字，即可高亮并添加批注",
        "当前文章还没有高亮标注",
        "还没有挂载外部仓库",
        "没有符合条件的结果",
        "选择结果预览",
        "暂无最近搜索",
        "暂无最近打开",
        "没有匹配的目的地",
    ] {
        assert!(crate::i18n::has_key(zh), "缺少英文词典：{zh}");
        assert_ne!(
            crate::i18n::translate_for(crate::i18n::Lang::En, zh),
            zh,
            "英文译文不能回退中文：{zh}"
        );
    }
}

#[test]
fn every_empty_scene_copy_has_dictionary_entry() {
    let nav = NavSel::All;
    let c = ctx(&nav, 0, "", 0, None);
    for scene in [
        EmptyScene::FirstRun,
        EmptyScene::InboxClear,
        EmptyScene::TrashEmpty,
        EmptyScene::NoResults,
        EmptyScene::EmptyFolder,
        EmptyScene::EmptyTag,
        EmptyScene::EmptyArchive,
        EmptyScene::LoadError,
        EmptyScene::Generic,
    ] {
        let spec = EmptyStateSpec::page(scene, &c);
        if scene == EmptyScene::FirstRun {
            assert!(crate::i18n::has_key("还没有{kind_label}"));
            assert!(crate::i18n::has_key("剪藏") && crate::i18n::has_key("图片"));
        } else {
            assert!(crate::i18n::has_key(&spec.title), "缺少标题词典：{}", spec.title);
        }
        assert!(
            crate::i18n::has_key(&spec.description),
            "缺少说明词典：{}",
            spec.description
        );
        for label in [spec.primary, spec.secondary].into_iter().flatten() {
            assert!(crate::i18n::has_key(label), "缺少按钮词典：{label}");
        }
    }
}
