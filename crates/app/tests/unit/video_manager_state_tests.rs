//! 离线视频管理弹窗状态与纯函数回归（由 `state/video_manager.rs` 挂载）。

use super::*;
use crate::api::{OfflineVideoEntry, VideoProtection, VideoReleaseOutcome, VideoReleaseTarget};
use std::collections::BTreeSet;
use std::time::Duration;

fn entry(
    item_id: &str,
    video_id: &str,
    platform: &str,
    bytes: u64,
    added_at_ms: i64,
    protection: Option<VideoProtection>,
) -> OfflineVideoEntry {
    OfflineVideoEntry {
        item_id: item_id.to_string(),
        video_id: video_id.to_string(),
        title: format!("视频 {item_id}"),
        platform: platform.to_string(),
        page_url: "https://x.com/alice/status/1".to_string(),
        bytes,
        duration_ms: 62_000,
        added_at_ms,
        poster: Some(format!("files/videos/{video_id}.jpg")),
        protection,
    }
}

fn sample_entries() -> Vec<OfflineVideoEntry> {
    vec![
        entry("clip_a", "v1", "x", 300, 1_000, None),
        entry("clip_b", "v1", "bilibili", 100, 5_000, None),
        entry(
            "local",
            "v1",
            "",
            500,
            3_000,
            Some(VideoProtection::LocalOriginal),
        ),
        entry(
            "live",
            "v1",
            "",
            50,
            2_000,
            Some(VideoProtection::LiveCompanion),
        ),
        entry(
            "shared",
            "v1",
            "",
            400,
            4_000,
            Some(VideoProtection::SharedReference),
        ),
    ]
}

fn confirm() -> VideoReleaseConfirm {
    VideoReleaseConfirm {
        stamp: "lib|root".to_string(),
        request_id: 1,
        targets: vec![VideoReleaseTarget {
            item_id: "clip_a".to_string(),
            video_id: "v1".to_string(),
        }],
        bytes: 300,
        single_title: None,
        confirm_focused: false,
        busy: false,
        error: None,
        direct: None,
    }
}

#[::core::prelude::v1::test]
fn filters_separate_releasable_cache_from_protected_videos() {
    let entries = sample_entries();
    assert_eq!(filter_entries(&entries, VideoManagerFilter::All).len(), 5);
    let releasable: Vec<_> = filter_entries(&entries, VideoManagerFilter::Releasable)
        .into_iter()
        .map(|entry| entry.item_id.as_str())
        .collect();
    assert_eq!(releasable, vec!["clip_a", "clip_b"]);
    let protected: Vec<_> = filter_entries(&entries, VideoManagerFilter::Protected)
        .into_iter()
        .map(|entry| entry.protection.unwrap())
        .collect();
    assert_eq!(
        protected,
        vec![
            VideoProtection::LocalOriginal,
            VideoProtection::LiveCompanion,
            VideoProtection::SharedReference,
        ]
    );
    assert!(selectable_keys(&entries, VideoManagerFilter::Protected).is_empty());
    assert_eq!(
        selectable_keys(&entries, VideoManagerFilter::Releasable).len(),
        2
    );
    assert_eq!(selectable_keys(&entries, VideoManagerFilter::All).len(), 2);
}

#[::core::prelude::v1::test]
fn sorts_by_size_desc_and_time_desc_deterministically() {
    let entries = sample_entries();
    let size_order: Vec<_> = visible_entries(
        &entries,
        VideoManagerFilter::All,
        VideoManagerSort::SizeDesc,
    )
    .into_iter()
    .map(|entry| entry.item_id)
    .collect();
    assert_eq!(
        size_order,
        vec!["local", "shared", "clip_a", "clip_b", "live"]
    );
    let time_order: Vec<_> = visible_entries(
        &entries,
        VideoManagerFilter::All,
        VideoManagerSort::TimeDesc,
    )
    .into_iter()
    .map(|entry| entry.item_id)
    .collect();
    assert_eq!(
        time_order,
        vec!["clip_b", "shared", "local", "live", "clip_a"]
    );
    assert_eq!(
        VideoManagerSort::SizeDesc.toggled(),
        VideoManagerSort::TimeDesc
    );
    assert_eq!(
        VideoManagerSort::TimeDesc.toggled(),
        VideoManagerSort::SizeDesc
    );
}

#[::core::prelude::v1::test]
fn selection_stats_and_targets_never_include_protected_or_stale_keys() {
    let entries = sample_entries();
    let mut selected = BTreeSet::new();
    selected.insert(video_key("clip_a", "v1"));
    selected.insert(video_key("clip_b", "v1"));
    // 即使选择集合被污染，受保护与已消失目标也绝不进入统计或执行集合。
    selected.insert(video_key("local", "v1"));
    selected.insert(video_key("live", "v1"));
    selected.insert(video_key("shared", "v1"));
    selected.insert(video_key("missing", "v1"));
    let (count, bytes) = selected_stats(&entries, &selected);
    assert_eq!(count, 2);
    assert_eq!(bytes, 400);

    let keys: Vec<VideoKey> = selected.into_iter().collect();
    let (targets, target_bytes) = resolve_release_targets(&entries, &keys);
    assert_eq!(targets.len(), 2);
    assert_eq!(target_bytes, 400);
    assert!(
        targets
            .iter()
            .all(|target| target.item_id.starts_with("clip_"))
    );

    // 重复键只产生一次目标，保持与当前报告一致的字节数。
    let dup = vec![video_key("clip_a", "v1"), video_key("clip_a", "v1")];
    let (targets, bytes) = resolve_release_targets(&entries, &dup);
    assert_eq!(targets.len(), 1);
    assert_eq!(bytes, 300);
}

#[::core::prelude::v1::test]
fn protection_and_source_labels_cover_protected_categories() {
    assert_eq!(
        protection_label(VideoProtection::LocalOriginal),
        crate::i18n::t("本地导入唯一原片")
    );
    assert_eq!(
        protection_label(VideoProtection::LiveCompanion),
        crate::i18n::t("实况伴生视频")
    );
    assert_eq!(
        protection_label(VideoProtection::SharedReference),
        crate::i18n::t("共享引用文件")
    );
    let entries = sample_entries();
    assert_eq!(source_label(&entries[0]), "X");
    assert_eq!(
        source_label(&entries[1]),
        fullfold_core::sites::video_platform_display_name("bilibili").unwrap()
    );
    assert_eq!(
        source_label(&entries[2]),
        crate::i18n::t("本地导入唯一原片")
    );
    assert_eq!(source_label(&entries[3]), crate::i18n::t("实况伴生视频"));
    assert_eq!(source_label(&entries[4]), crate::i18n::t("共享引用文件"));
}

#[::core::prelude::v1::test]
fn date_and_batch_copy_are_pure_and_stable() {
    use chrono::{Local, TimeZone};
    let ms = Local
        .with_ymd_and_hms(2026, 12, 17, 12, 0, 0)
        .single()
        .unwrap()
        .timestamp_millis();
    assert_eq!(date_label(ms), "12 月 17 日");
    assert_eq!(date_label(0), "", "缺失时间不得显示 1970-01-01 假日期");
    assert_eq!(date_label(-1), "", "无效时间不得显示假日期");
    let jan = Local
        .with_ymd_and_hms(2026, 1, 5, 12, 0, 0)
        .single()
        .unwrap()
        .timestamp_millis();
    assert_eq!(date_label(jan), "1 月 5 日", "月/日不保留前导 0");
    let summary = selected_summary_label(2, 1_572_864);
    assert!(summary.contains('2'), "{summary}");
    assert!(summary.contains("1.5 MB"), "{summary}");
    assert_eq!(release_selected_label(), crate::i18n::t("释放已选"));
    let single = release_confirm_title(1, Some("示例视频"));
    assert!(single.contains("示例视频"), "{single}");
    let single_untitled = release_confirm_title(1, None);
    assert!(single_untitled.contains('1'), "{single_untitled}");
    let batch_title = release_confirm_title(2, None);
    assert!(batch_title.contains('2'), "{batch_title}");
    let body = release_confirm_body(300);
    assert!(body.contains("300 B"), "{body}");
    assert!(body.contains("封面"), "{body}");
    assert!(release_confirm_ok_label(2).contains('2'));
}

#[::core::prelude::v1::test]
fn selection_toggle_covers_single_select_all_partial_and_protected() {
    let entries = sample_entries();
    let mut selected = BTreeSet::new();
    let summary = selection_summary(&entries, VideoManagerFilter::All, &selected);
    assert_eq!(
        summary,
        SelectionSummary {
            selectable: 2,
            selected: 0,
            all_selected: false,
            partial: false,
        }
    );

    // 单条勾选 -> 半选；受保护行与不存在键绝不可选。
    let clip_a = video_key("clip_a", "v1");
    assert!(toggle_selection(&mut selected, &entries, &clip_a, false));
    assert!(selected.contains(&clip_a));
    assert!(!toggle_selection(
        &mut selected,
        &entries,
        &video_key("local", "v1"),
        false
    ));
    assert!(!toggle_selection(
        &mut selected,
        &entries,
        &video_key("missing", "v1"),
        false
    ));
    assert_eq!(selected.len(), 1, "受保护行与不存在键不得进入选择集");
    let summary = selection_summary(&entries, VideoManagerFilter::All, &selected);
    assert_eq!(summary.selected, 1);
    assert!(summary.partial && !summary.all_selected);

    // 全选当前筛选：补全另一条可释放项 -> 全选而非部分。
    assert!(toggle_select_all(
        &mut selected,
        &entries,
        VideoManagerFilter::All,
        false
    ));
    let summary = selection_summary(&entries, VideoManagerFilter::All, &selected);
    assert_eq!(summary.selected, 2);
    assert!(summary.all_selected && !summary.partial);

    // 再次全选 = 取消全部可释放项。
    assert!(toggle_select_all(
        &mut selected,
        &entries,
        VideoManagerFilter::Releasable,
        false
    ));
    assert!(selected.is_empty());

    // 受保护筛选下无全选目标；在途释放期间全部忽略。
    assert!(!toggle_select_all(
        &mut selected,
        &entries,
        VideoManagerFilter::Protected,
        false
    ));
    assert!(!toggle_select_all(
        &mut selected,
        &entries,
        VideoManagerFilter::All,
        true
    ));
    assert!(selected.is_empty());

    // 已选后再次点击单条 = 取消选中；在途释放期间单条也不可切换。
    assert!(toggle_selection(&mut selected, &entries, &clip_a, false));
    assert!(!toggle_selection(&mut selected, &entries, &clip_a, true));
    assert!(selected.contains(&clip_a));
    assert!(toggle_selection(&mut selected, &entries, &clip_a, false));
    assert!(!selected.contains(&clip_a));
}

#[::core::prelude::v1::test]
fn empty_states_and_info_popover_copy_are_complete() {
    let all = empty_state_copy(VideoManagerFilter::All);
    assert_eq!(all.message, crate::i18n::t("暂无本地离线视频"));
    assert!(!all.show_view_all);

    let releasable = empty_state_copy(VideoManagerFilter::Releasable);
    assert_eq!(releasable.message, crate::i18n::t("可释放缓存已清空"));
    assert!(releasable.show_view_all, "可释放清空后应提供「查看全部」");

    let protected = empty_state_copy(VideoManagerFilter::Protected);
    assert_eq!(protected.message, crate::i18n::t("暂无受保护视频"));
    assert!(!protected.show_view_all);

    let info = info_popover_copy();
    assert!(info.contains("仅删除本地离线视频文件"), "{info}");
    assert!(info.contains("保留网页剪藏正文与原链接"), "{info}");
    assert!(!info.contains("封面"), "底部说明浮层不重复确认层长说明");
    // 新增 key 中英同步。
    let en = crate::i18n::translate_for(crate::i18n::Lang::En, info);
    assert_ne!(en, info, "说明浮层文案必须有英文译文");
    let single = crate::i18n::translate_for(
        crate::i18n::Lang::En,
        "释放「{title}」的本地缓存？",
    );
    assert!(single.contains("{title}"), "{single}");
    let selected_label = crate::i18n::translate_for(
        crate::i18n::Lang::En,
        "释放已选",
    );
    assert_eq!(selected_label, "Release selected");
}

#[::core::prelude::v1::test]
fn release_notices_report_real_outcomes_and_failures() {
    let ok = VideoReleaseOutcome {
        released_bytes: 1_572_864,
        released_count: 2,
        released_targets: Vec::new(),
        ..Default::default()
    };
    let text = release_success_notice(&ok);
    assert!(text.contains('2'), "{text}");
    assert!(text.contains("1.5 MB"), "{text}");
    assert!(!text.contains("失败"), "{text}");

    let partial = VideoReleaseOutcome {
        released_bytes: 1_048_576,
        released_count: 1,
        failed: 1,
        error: Some("locked".to_string()),
        ..Default::default()
    };
    let text = release_success_notice(&partial);
    assert!(text.contains("locked"), "{text}");
    assert!(text.contains('1'), "{text}");

    let failed = VideoReleaseOutcome {
        failed: 1,
        error: Some("占用中".to_string()),
        ..Default::default()
    };
    let text = release_success_notice(&failed);
    assert!(text.contains("占用中"), "{text}");
    assert!(release_failure_notice("boom").contains("boom"));
}

#[::core::prelude::v1::test]
fn release_confirm_defaults_to_cancel_and_enter_never_deletes() {
    let locked = confirm();
    assert!(!locked.confirm_focused, "危险确认默认聚焦取消");
    assert!(locked.can_confirm());
    assert_eq!(
        video_manager_confirm_key_action("enter", false, false, &locked),
        VideoManagerConfirmKeyAction::Cancel
    );
    assert_eq!(
        video_manager_confirm_key_action("space", false, false, &locked),
        VideoManagerConfirmKeyAction::Cancel
    );
    assert_eq!(
        video_manager_confirm_key_action("escape", false, false, &locked),
        VideoManagerConfirmKeyAction::Cancel
    );
    assert_eq!(
        video_manager_confirm_key_action("tab", false, false, &locked),
        VideoManagerConfirmKeyAction::ToggleFocus
    );
    assert_eq!(
        video_manager_confirm_key_action("shift-tab", false, false, &locked),
        VideoManagerConfirmKeyAction::ToggleFocus
    );
    let mut focused = confirm();
    focused.confirm_focused = true;
    assert_eq!(
        video_manager_confirm_key_action("enter", false, false, &focused),
        VideoManagerConfirmKeyAction::Confirm
    );
    assert_eq!(
        video_manager_confirm_key_action("enter", true, false, &focused),
        VideoManagerConfirmKeyAction::Ignore
    );
    assert_eq!(
        video_manager_confirm_key_action("enter", false, true, &focused),
        VideoManagerConfirmKeyAction::Ignore
    );
    let mut busy = focused.clone();
    busy.busy = true;
    assert!(!busy.can_confirm());
    assert_eq!(
        video_manager_confirm_key_action("enter", false, false, &busy),
        VideoManagerConfirmKeyAction::Ignore
    );
    assert_eq!(
        video_manager_confirm_key_action("escape", false, false, &busy),
        VideoManagerConfirmKeyAction::Ignore
    );
}

#[::core::prelude::v1::test]
fn manager_keys_close_on_escape_cycle_tab_and_never_release_on_enter() {
    assert_eq!(
        video_manager_key_action("escape", false, false),
        VideoManagerKeyAction::CloseManager
    );
    assert_eq!(
        video_manager_key_action("tab", false, false),
        VideoManagerKeyAction::CycleFocus
    );
    assert_eq!(
        video_manager_key_action("shift-tab", false, false),
        VideoManagerKeyAction::CycleFocus
    );
    assert_eq!(
        video_manager_key_action("enter", false, false),
        VideoManagerKeyAction::Ignore
    );
    assert_eq!(
        video_manager_key_action("escape", false, true),
        VideoManagerKeyAction::Ignore
    );
    assert_eq!(
        video_manager_key_action("escape", true, false),
        VideoManagerKeyAction::Ignore
    );
}

#[::core::prelude::v1::test]
fn removal_animation_fades_and_shifts_then_finishes() {
    let entries = sample_entries();
    let target = VideoReleaseTarget {
        item_id: "clip_a".to_string(),
        video_id: "v1".to_string(),
    };
    let mut state = VideoManagerState::default();
    let start = Instant::now();
    state.begin_removing(&entries, std::slice::from_ref(&target), start);
    assert!(state.has_removing());
    let (opacity, shift) = state.removal_visual("clip_a", "v1", start).unwrap();
    assert!((opacity - 1.0).abs() < 1e-4);
    assert!(shift.abs() < 1e-4);
    let mid = start + Duration::from_millis(90);
    let (opacity, shift) = state.removal_visual("clip_a", "v1", mid).unwrap();
    assert!(opacity < 1.0 && opacity > 0.0);
    assert!(shift > 0.0 && shift <= VIDEO_REMOVE_SHIFT_PX);
    let done = state.step_removals(start + Duration::from_millis(VIDEO_REMOVE_FADE_MS), false);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].bytes, 300);
    assert!(!state.has_removing());
    assert!(
        state
            .removal_visual("clip_a", "v1", done[0].started)
            .is_none()
    );

    state.begin_removing(&entries, std::slice::from_ref(&target), start);
    let immediate = state.step_removals(start, true);
    assert_eq!(immediate.len(), 1);
    assert!(!state.has_removing());
}

#[::core::prelude::v1::test]
fn state_close_clears_confirm_and_selection_but_keeps_pending_request() {
    let mut state = VideoManagerState::default();
    state.open_fresh();
    state.selected.insert(video_key("clip_a", "v1"));
    state.confirm = Some(confirm());
    state.pending_request_id = Some(7);
    state.close();
    assert!(!state.open);
    assert!(state.confirm.is_none());
    assert!(state.selected.is_empty());
    assert_eq!(state.pending_request_id, Some(7));
}

#[::core::prelude::v1::test]
fn direct_video_delete_confirm_opens_without_deleting_until_confirmed() {
    use std::cell::Cell;

    // 右键菜单与内联菜单共用的直删确认态：默认聚焦取消，明确展示体积与标题。
    let confirm = direct_video_delete_confirm(
        "lib|root".to_string(),
        "clip_a".to_string(),
        Some("v1".to_string()),
        240_857_907,
        Some("示例视频".to_string()),
    );
    assert!(!confirm.confirm_focused, "默认聚焦取消");
    assert!(confirm.can_confirm());
    assert_eq!(confirm.bytes, 240_857_907);
    assert_eq!(confirm.targets.len(), 1);
    assert_eq!(
        confirm.direct,
        Some(DirectVideoReleaseConfirm {
            item_id: "clip_a".to_string(),
            video_id: Some("v1".to_string()),
        })
    );

    // 取消 / Esc / 默认回车：都不触发删除（只关闭确认层）。
    assert_eq!(
        video_manager_confirm_key_action("escape", false, false, &confirm),
        VideoManagerConfirmKeyAction::Cancel
    );
    assert_eq!(
        video_manager_confirm_key_action("enter", false, false, &confirm),
        VideoManagerConfirmKeyAction::Cancel
    );
    assert_eq!(
        video_manager_confirm_key_action("space", false, false, &confirm),
        VideoManagerConfirmKeyAction::Cancel
    );
    let calls = Cell::new(0usize);
    assert!(execute_direct_video_delete(&confirm, |_, _| {
        calls.set(calls.get() + 1);
    }));
    assert_eq!(calls.get(), 1, "确认后的直接执行走同一删除回调");

    // 管理弹窗来源的确认（无 direct）绝不误走直删回调。
    let manager = confirm_without_direct();
    let mut manager_calls = 0usize;
    assert!(!execute_direct_video_delete(&manager, |_, _| {
        manager_calls += 1;
    }));
    assert_eq!(manager_calls, 0);

    // 只有焦点切到危险按钮后的确认才真正执行删除，并原样传回同一回调参数。
    let mut focused = confirm.clone();
    focused.confirm_focused = true;
    assert_eq!(
        video_manager_confirm_key_action("enter", false, false, &focused),
        VideoManagerConfirmKeyAction::Confirm
    );
    let mut captured: Option<(String, Option<String>)> = None;
    assert!(execute_direct_video_delete(&focused, |item_id, video_id| {
        captured = Some((item_id, video_id));
    }));
    assert_eq!(
        captured,
        Some(("clip_a".to_string(), Some("v1".to_string())))
    );
}

fn confirm_without_direct() -> VideoReleaseConfirm {
    let mut c = confirm();
    c.direct = None;
    c
}

#[::core::prelude::v1::test]
fn context_and_inline_menus_route_trim_to_confirm_not_direct_delete() {
    fn read(rel: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
    let menu_items = read("ui/overlay/menu_items.rs");
    let inline_menu = read("ui/overlay/inline_video_menu.rs");
    for (name, src) in [("menu_items", &menu_items), ("inline_video_menu", &inline_menu)] {
        assert!(
            src.contains("open_direct_video_delete_confirm("),
            "{name} 必须走共享确认态"
        );
        assert!(
            !src.contains("delete_local_video_keep_poster("),
            "{name} 不得一点即删，必须经确认层"
        );
    }
    let video_manager = read("app/video_manager.rs");
    assert!(video_manager.contains("execute_direct_video_delete("));
    assert!(video_manager.contains("self.delete_local_video_keep_poster(item_id, video_id, cx);"));
    // 右键与内联菜单原始入口都仍保留「删除本地视频（仅保留封面）」语义。
    assert!(menu_items.contains("删除本地视频（仅保留封面）"));
}
