//! 空状态组件与空间文案单元测试（由 `ui/empty_state.rs` 挂载）。

// 本文件由 `ui/empty_state.rs` 的 tests 模块挂载；显式导入避免引入 gpui 的 `test` 宏。
use super::{
    classify_empty_state, EmptyContext, EmptyGlyph, EmptyScene, EmptyStateSpec,
    PAGE_EMPTY_DESC_SIZE, PAGE_EMPTY_GLYPH_BOX, PAGE_EMPTY_GLYPH_GAP, PAGE_EMPTY_LIFT,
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
