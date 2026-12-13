// 不能 `use super::*`：会把 `gpui_kit::*` 里的测试宏带进来遮住 `#[test]`。
use super::{
    inspector_shows_after_action, original_needs_request, preview_index_after_refresh,
    preview_release_allowed, preview_target_after_removal, preview_underlay,
    selection_already_loaded, selection_all_archived, selection_keeps_stale_content, ItemId,
    ItemStatus, PreviewMode,
};

fn ids(list: &[&str]) -> Vec<ItemId> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn detail_close_keeps_texture_for_inspector_reuse() {
    // 关闭详情后 overlay 为 None，信息栏会重新展示该项：判定必须为真（不释放）。
    assert!(inspector_shows_after_action(None, "a", Some("a")));
    // 详情仍开着：信息栏不可见，按原行为允许释放。
    assert!(!inspector_shows_after_action(
        Some(PreviewMode::Detail),
        "a",
        Some("a")
    ));
    // 快看仍开着：信息栏可见，命中同一项时同样不能释放。
    assert!(inspector_shows_after_action(
        Some(PreviewMode::QuickLook),
        "a",
        Some("a")
    ));
    // 检查器命中的不是该项（或尚未加载）：与信息栏无关，允许释放。
    assert!(!inspector_shows_after_action(None, "a", Some("b")));
    assert!(!inspector_shows_after_action(None, "a", None));
}

#[test]
fn quicklook_switch_keeps_stale_inspector_content() {
    // 仅快看内切图保留旧内容到回包；详情/无浮层路径照旧先清空显示「加载中…」。
    assert!(selection_keeps_stale_content(Some(PreviewMode::QuickLook)));
    assert!(!selection_keeps_stale_content(Some(PreviewMode::Detail)));
    assert!(!selection_keeps_stale_content(None));
}

#[test]
fn reselect_same_item_skips_inspector_reload() {
    let single = ids(&["a"]);
    // 快看开/切会重选当前项：同一项且检查器已加载时跳过，避免预览熄灭重建。
    assert!(selection_already_loaded(&single, Some("a"), "a"));
    // 检查器还没加载该项（刚打开图库/上次失败）时必须重新发请求。
    assert!(!selection_already_loaded(&single, None, "a"));
    assert!(!selection_already_loaded(&single, Some("b"), "a"));
    // 多选、空选区一律走重载。
    assert!(!selection_already_loaded(&ids(&["a", "b"]), Some("a"), "a"));
    assert!(!selection_already_loaded(&[], Some("a"), "a"));
}

#[test]
fn preview_release_skips_paths_still_shown_by_inspector() {
    let shared = std::path::PathBuf::from("/lib/cache/thumb-1024.jpg");
    // 信息栏还在展示同一路径时释放 = 下一帧整图重新解码（闪烁），必须拒绝。
    assert!(!preview_release_allowed(Some(shared.as_path()), &shared));
    // 原图/512 与信息栏的 1024 预览不同路径，正常释放。
    assert!(preview_release_allowed(
        Some(shared.as_path()),
        std::path::Path::new("/lib/files/original.jpg")
    ));
    // 信息栏没有展示（未选中/详情模式）：正常释放。
    assert!(preview_release_allowed(None, &shared));
}

#[test]
fn preview_underlay_uses_thumbnail_only_when_it_differs() {
    let original = std::path::PathBuf::from("/lib/files/original.jpg");
    // 缩略图与主图不同：垫底，先出低清首帧。
    assert_eq!(
        preview_underlay(
            &original,
            Some(std::path::PathBuf::from("/lib/cache/thumb-512.jpg"))
        ),
        Some(std::path::PathBuf::from("/lib/cache/thumb-512.jpg"))
    );
    // 没有缩略图：不垫底（维持原加载提示/兜底逻辑）。
    assert_eq!(preview_underlay(&original, None), None);
    // 主图本身就是缩略图（动图首帧等）：不重复垫同一张。
    assert_eq!(preview_underlay(&original, Some(original.clone())), None);
}

#[test]
fn preview_advances_by_one_after_removal() {
    // [V0, V1, V2, V3] 删 V1：后面的项整体前移，预览停在原位置（新的 V2）。
    let all_previewable = [true, true, true, true];
    assert_eq!(preview_target_after_removal(1, &all_previewable), Some(1));
    assert_eq!(preview_target_after_removal(0, &all_previewable), Some(0));
    // 删最后一条：回退到上一条，不能越界。
    assert_eq!(preview_target_after_removal(3, &all_previewable), Some(2));
    // 中间夹着文章：顺延到下一条可预览项（下标已按删除后折算）。
    let mixed = [true, false, true, false];
    // 删第 0 条后，第 2 条前移到 1。
    assert_eq!(preview_target_after_removal(0, &mixed), Some(1));
    // 当前之后没有可预览项：回退。
    assert_eq!(preview_target_after_removal(2, &mixed), Some(0));
    // 只有自己可预览：删完就关预览。
    assert_eq!(preview_target_after_removal(0, &[true, false]), None);
    // 越界不 panic。
    assert_eq!(preview_target_after_removal(9, &all_previewable), None);
    assert_eq!(preview_target_after_removal(0, &[]), None);
}


#[test]
fn preview_refresh_finds_by_id_then_advances() {
    // 原项仍在：按稳定 ID 找回新下标，即使列表顺序变了。
    assert_eq!(
        preview_index_after_refresh(
            1,
            Some("b"),
            &[true, true],
            &ids(&["b", "c"]),
            &[true, true],
        ),
        Some(0)
    );
    // 原项被移除：落到删除顺延后的相邻项，而不是越界/悬空。
    assert_eq!(
        preview_index_after_refresh(
            0,
            Some("a"),
            &[true, true],
            &ids(&["b", "c"]),
            &[true, true],
        ),
        Some(0)
    );
    assert_eq!(
        preview_index_after_refresh(
            1,
            Some("b"),
            &[true, true],
            &ids(&["a"]),
            &[true],
        ),
        Some(0)
    );
    // 没有可预览项：返回 None，调用方必须立即关闭预览。
    assert_eq!(
        preview_index_after_refresh(
            0,
            Some("a"),
            &[true],
            &ids(&["article"]),
            &[false],
        ),
        None
    );
    // 旧状态没有 item_id 时仍按下标兜底。
    assert_eq!(
        preview_index_after_refresh(0, None, &[true], &ids(&["a"]), &[true]),
        Some(0)
    );
}

#[test]
fn original_request_is_not_retried_after_failure() {
    assert!(original_needs_request(false, false, false));
    assert!(!original_needs_request(true, false, false));
    assert!(!original_needs_request(false, true, false));
    assert!(!original_needs_request(false, false, true));
}

#[test]
fn single_archived_item_selected_via_sel_item_can_unarchive() {
    // 单选走 Job::Item：只填 sel_item，sel_items 为空；在「标签 / 文件夹 / 搜索」
    // 等非归档视图里按 E，必须识别为「已归档」并发起取消归档。
    let selected = ids(&["cap_a"]);
    let known = vec![("cap_a".to_string(), ItemStatus::Archived)];
    assert!(selection_all_archived(&selected, &known, false));
}

#[test]
fn single_filed_item_is_archived() {
    let selected = ids(&["cap_a"]);
    let known = vec![("cap_a".to_string(), ItemStatus::Filed)];
    assert!(!selection_all_archived(&selected, &known, false));
}

#[test]
fn mixed_selection_archives_unless_all_archived() {
    let selected = ids(&["cap_a", "cap_b"]);
    let known = vec![
        ("cap_a".to_string(), ItemStatus::Archived),
        ("cap_b".to_string(), ItemStatus::Filed),
    ];
    assert!(!selection_all_archived(&selected, &known, false));
}

#[test]
fn unknown_status_falls_back_to_current_view() {
    let selected = ids(&["cap_a"]);
    assert!(selection_all_archived(&selected, &[], true));
    assert!(!selection_all_archived(&selected, &[], false));
}
