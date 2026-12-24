//! M3c 纯逻辑回归：冲突卡差异映射、版本历史选择/预览/恢复、撤销倒计时与按键裁决。

use crate::state::cloud_sync::{
    cloud_history_key_action, conflict_changes, conflict_for_item, conflict_heading,
    conflict_receipt_message, conflict_subtitle, format_cloud_day_time, format_clock_hhmm,
    history_default_selection, history_restore_enabled, history_step_selection,
    open_conflict_count_for_item, undo_remaining_secs, CloudHistoryFocus, CloudHistoryKeyAction,
    CloudSyncState, VersionPreviewState, UNDO_EXPIRED_MESSAGE,
};
use chrono::{Local, TimeZone};
use fullfold_core::sync::{
    BlockConflict, ConflictChoice, ConflictDetail, ConflictRecordDraft, ConflictResolution,
    VersionEntry, VersionPreview, WordDiffKind,
};

fn entry(commit: &str, time_ms: i64, current: bool) -> VersionEntry {
    VersionEntry {
        commit: commit.to_string(),
        tree: format!("tree-{commit}"),
        time_ms,
        device: "dev".to_string(),
        device_name: "Alice 的电脑".to_string(),
        message: format!("msg {commit}"),
        summary: format!("摘要 {commit}"),
        current,
    }
}

fn record(item_id: &str, blocks: Vec<BlockConflict>, ours: &str, theirs: &str) -> ConflictRecordDraft {
    ConflictRecordDraft {
        id: "cf_test".to_string(),
        item_id: item_id.to_string(),
        path: format!("2026/2026-12/{item_id}/files/content.md"),
        created_ms: 1_000,
        base_text: "base".to_string(),
        ours_text: ours.to_string(),
        theirs_text: theirs.to_string(),
        blocks,
        ours_updated_at_ms: 2_000,
        theirs_updated_at_ms: 3_000,
    }
}

fn local_ms(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
    Local
        .with_ymd_and_hms(y, m, d, h, min, 0)
        .single()
        .expect("本地时间唯一")
        .timestamp_millis()
}

#[test]
fn m3c_item_conflict_matching_and_counts() {
    let conflicts = vec![
        record("item-a", Vec::new(), "a", "b"),
        record("item-b", Vec::new(), "x", "y"),
        record("item-b", Vec::new(), "x", "z"),
    ];
    assert_eq!(conflict_for_item(&conflicts, "item-a").unwrap().item_id, "item-a");
    assert_eq!(conflict_for_item(&conflicts, "item-b").unwrap().ours_text, "x");
    assert!(conflict_for_item(&conflicts, "missing").is_none());
    assert_eq!(open_conflict_count_for_item(&conflicts, "item-a"), 1);
    assert_eq!(open_conflict_count_for_item(&conflicts, "item-b"), 2);
    assert_eq!(open_conflict_count_for_item(&conflicts, "missing"), 0);
}

#[test]
fn m3c_conflict_blocks_map_to_left_ours_and_right_theirs_marks() {
    let rec = record(
        "item-a",
        vec![BlockConflict {
            base: "旧的一行".to_string(),
            ours: "本机改后的句子".to_string(),
            theirs: "对方改过的内容".to_string(),
        }],
        "全文标题\n本机改后的句子",
        "全文标题\n对方改过的内容",
    );
    let changes = conflict_changes(&rec);
    assert_eq!(changes.len(), 1);
    let change = &changes[0];
    assert_eq!(change.title.as_deref(), Some("第 1 处"));
    // 左列只包含 Same + OursOnly，标记仅落在 OursOnly。
    assert!(change.ours.text.contains("本机改后的句子"));
    assert!(!change.ours.text.contains("对方改过"));
    assert!(!change.ours.marks.is_empty());
    let mut ours_marked = String::new();
    for &(start, end) in &change.ours.marks {
        assert!(end > start && end <= change.ours.text.len());
        ours_marked.push_str(&change.ours.text[start..end]);
    }
    assert!(!ours_marked.is_empty());
    assert!(!ours_marked.contains("对方"));
    // 右列只包含 Same + TheirsOnly，标记仅落在 TheirsOnly。
    assert!(change.theirs.text.contains("对方改过的内容"));
    assert!(!change.theirs.text.contains("本机改后"));
    assert!(!change.theirs.marks.is_empty());
    let mut theirs_marked = String::new();
    for &(start, end) in &change.theirs.marks {
        assert!(end > start && end <= change.theirs.text.len());
        theirs_marked.push_str(&change.theirs.text[start..end]);
    }
    assert!(!theirs_marked.is_empty());
    assert!(!theirs_marked.contains("本机"));
    // 与 core word_diff 的 OursOnly / TheirsOnly 语义一致。
    let segs = fullfold_core::sync::word_diff(&rec.blocks[0].ours, &rec.blocks[0].theirs);
    assert!(segs.iter().any(|s| s.kind == WordDiffKind::OursOnly));
    assert!(segs.iter().any(|s| s.kind == WordDiffKind::TheirsOnly));
    assert_eq!(conflict_heading(&rec), "有 1 处来自另一台设备的离线修改");
}

#[test]
fn m3c_conflict_without_blocks_falls_back_to_full_text_diff() {
    let rec = record("item-a", Vec::new(), "旧版开头 本机新增", "旧版开头 对方新增");
    let changes = conflict_changes(&rec);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].title, None);
    assert!(changes[0].ours.marks.len() >= 1);
    assert!(changes[0].theirs.marks.len() >= 1);
    assert_eq!(conflict_heading(&rec), "有 1 处来自另一台设备的离线修改");

    let same = record("item-a", Vec::new(), "完全一致", "完全一致");
    assert!(conflict_changes(&same).is_empty());
    assert_eq!(conflict_heading(&same), "有 0 处来自另一台设备的离线修改");
}

#[test]
fn m3c_conflict_subtitle_and_history_time_format_today_yesterday_cross_day() {
    let now = local_ms(2026, 12, 24, 12, 0);
    let today = local_ms(2026, 12, 24, 9, 5);
    let yesterday = local_ms(2026, 12, 23, 23, 59);
    let cross_day = local_ms(2026, 11, 2, 8, 7);
    let cross_year = local_ms(2025, 12, 31, 23, 0);
    assert_eq!(format_cloud_day_time(today, now), "今天 09:05");
    assert_eq!(format_cloud_day_time(yesterday, now), "昨天 23:59");
    assert_eq!(format_cloud_day_time(cross_day, now), "11-02 08:07");
    assert_eq!(format_cloud_day_time(cross_year, now), "2025-12-31 23:00");
    assert_eq!(format_clock_hhmm(today), "09:05");

    let rec = record("item-a", Vec::new(), "a", "b");
    let mut rec = rec;
    rec.theirs_updated_at_ms = today;
    assert_eq!(
        conflict_subtitle(&rec, now),
        "今天 09:05 · 当前先展示本机内容，旧版本会自动保留 30 天"
    );
    rec.theirs_updated_at_ms = yesterday;
    assert_eq!(
        conflict_subtitle(&rec, now),
        "昨天 23:59 · 当前先展示本机内容，旧版本会自动保留 30 天"
    );
}

#[test]
fn m3c_undo_countdown_rounds_up_and_hides_on_expiry() {
    assert_eq!(undo_remaining_secs(10_000, 0), Some(10));
    assert_eq!(undo_remaining_secs(10_000, 1), Some(10));
    assert_eq!(undo_remaining_secs(10_000, 9_001), Some(1));
    assert_eq!(undo_remaining_secs(10_000, 10_000), None);
    assert_eq!(undo_remaining_secs(10_000, 10_001), None);
}

#[test]
fn m3c_receipt_messages_match_three_choices() {
    assert_eq!(
        conflict_receipt_message(ConflictChoice::KeepLocal),
        "已保留本机内容，对方的修改已存入历史"
    );
    assert_eq!(
        conflict_receipt_message(ConflictChoice::UseTheirs),
        "已采用对方的修改，本机版本已存入历史"
    );
    assert_eq!(
        conflict_receipt_message(ConflictChoice::KeepBoth),
        "已保留本机内容，对方的版本已另存副本"
    );
}

#[test]
fn m3c_history_default_selection_prefers_latest_old_then_current() {
    let history = vec![
        entry("c3", 3_000, true),
        entry("c2", 2_000, false),
        entry("c1", 1_000, false),
    ];
    assert_eq!(history_default_selection(&history, None, false).as_deref(), Some("c2"));
    assert_eq!(history_default_selection(&history, None, true).as_deref(), Some("c3"));
    // 刷新后原选中仍在则保持。
    assert_eq!(history_default_selection(&history, Some("c1"), false).as_deref(), Some("c1"));
    assert_eq!(history_default_selection(&history, Some("gone"), false).as_deref(), Some("c2"));
    assert_eq!(history_default_selection(&[], None, false), None);
    // 只有一个当前版本时仍选中它，但不可恢复。
    let only_current = vec![entry("c1", 1_000, true)];
    assert_eq!(
        history_default_selection(&only_current, None, false).as_deref(),
        Some("c1")
    );
}

#[test]
fn m3c_history_restore_enabled_rules_and_step_selection() {
    let history = vec![
        entry("c3", 3_000, true),
        entry("c2", 2_000, false),
        entry("c1", 1_000, false),
    ];
    assert!(!history_restore_enabled(&history, Some("c3"), false, false));
    assert!(history_restore_enabled(&history, Some("c2"), false, false));
    assert!(!history_restore_enabled(&history, Some("c2"), true, false));
    assert!(!history_restore_enabled(&history, Some("c2"), false, true));
    assert!(!history_restore_enabled(&history, Some("gone"), false, false));
    assert!(!history_restore_enabled(&history, None, false, false));
    assert!(!history_restore_enabled(&history[..1], Some("c3"), false, false));

    assert_eq!(history_step_selection(&history, Some("c2"), true).as_deref(), Some("c3"));
    assert_eq!(history_step_selection(&history, Some("c2"), false).as_deref(), Some("c1"));
    // 已到两端保持不越界。
    assert_eq!(history_step_selection(&history, Some("c3"), true), None);
    assert_eq!(history_step_selection(&history, Some("c1"), false), None);
    assert_eq!(history_step_selection(&history, None, true).as_deref(), Some("c3"));
    assert_eq!(history_step_selection(&[], None, true), None);
}

#[test]
fn m3c_history_state_applies_preview_cache_and_clears_stale_selection() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib".to_string()));
    let lib_gen = state.library_gen;

    assert!(state.mark_history_started(lib_gen));
    assert!(state.apply_history(
        lib_gen,
        Ok(vec![entry("c3", 3_000, true), entry("c2", 2_000, false)])
    ));
    state.settle_history_selection(0);
    assert_eq!(state.history_selected.as_deref(), Some("c2"));
    assert!(state.history_restore_enabled());

    let preview = VersionPreview {
        content_md: "# 历史正文".to_string(),
        title: Some("标题".to_string()),
    };
    assert!(state.apply_version_preview(lib_gen, "c2".to_string(), Ok(Some(preview.clone()))));
    assert_eq!(
        state.history_previews.get("c2"),
        Some(&VersionPreviewState::Ready(preview))
    );
    // 旧库代次回包被丢弃。
    assert!(!state.apply_version_preview(
        lib_gen + 1,
        "c2".to_string(),
        Ok(Some(VersionPreview {
            content_md: "stale".to_string(),
            title: None,
        }))
    ));
    assert!(matches!(
        state.history_previews.get("c2"),
        Some(VersionPreviewState::Ready(p)) if p.content_md == "# 历史正文"
    ));
    // 应用失败/无正文都不伪造可预览。
    assert!(state.apply_version_preview(lib_gen, "c1".to_string(), Err("网络错误".to_string())));
    assert_eq!(
        state.history_previews.get("c1"),
        Some(&VersionPreviewState::Failed("网络错误".to_string()))
    );
    assert!(state.apply_version_preview(lib_gen, "c0".to_string(), Ok(None)));
    assert!(matches!(
        state.history_previews.get("c0"),
        Some(VersionPreviewState::Failed(_))
    ));

    // 列表刷新后清掉已不存在的预览与选中项。
    state.select_history_version("c2".to_string());
    assert!(state.apply_history(
        lib_gen,
        Ok(vec![entry("c4", 4_000, true), entry("c3", 3_000, false)])
    ));
    assert!(state.history_selected.is_none());
    assert!(!state.history_previews.contains_key("c2"));
    assert!(!state.history_previews.contains_key("c1"));
}

#[test]
fn m3c_history_restore_result_selects_new_current_and_errors_stay_inline() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib".to_string()));
    let lib_gen = state.library_gen;
    assert!(state.apply_history(
        lib_gen,
        Ok(vec![entry("c3", 3_000, true), entry("c2", 2_000, false)])
    ));
    state.settle_history_selection(0);
    state.history_restoring = true;

    assert!(state.apply_restore_result(lib_gen, "c2".to_string(), Err("恢复失败：网络中断".to_string())));
    assert!(!state.history_restoring);
    assert_eq!(
        state.history_action_error.as_deref(),
        Some("恢复失败：网络中断")
    );
    assert!(state.history_action_message.is_none());

    state.history_restoring = true;
    assert!(state.apply_restore_result(lib_gen, "c2".to_string(), Ok("已恢复".to_string())));
    assert_eq!(state.history_action_message.as_deref(), Some("已恢复"));
    assert!(state.history_action_error.is_none());

    // 恢复成功后刷新列表并选中新的当前提交。
    assert!(state.apply_history(
        lib_gen,
        Ok(vec![
            entry("c4", 4_000, true),
            entry("c3", 3_000, false),
            entry("c2", 2_000, false),
        ])
    ));
    state.settle_history_selection(0);
    assert_eq!(state.history_selected.as_deref(), Some("c4"));
    assert!(!state.history_restore_enabled());
}

#[test]
fn m3c_conflict_detail_filter_and_resolve_exit_state() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib".to_string()));
    let lib_gen = state.library_gen;
    let rec = record("item-a", Vec::new(), "ours", "theirs");
    let detail = ConflictDetail {
        record: rec.clone(),
        word_diff: Vec::new(),
        open: true,
    };
    state.mark_conflict_detail_started("cf_a".to_string());
    assert!(state.conflict_detail_loading);
    // 迟到/旧 ID 回包被丢弃。
    assert!(!state.apply_conflict_detail_for(lib_gen, "cf_other", Ok(Some(detail.clone()))));
    assert!(state.conflict_detail.is_none());
    assert!(state.apply_conflict_detail_for(lib_gen, "cf_a", Ok(Some(detail.clone()))));
    assert_eq!(state.conflict_detail.as_ref().map(|d| d.record.id.as_str()), Some("cf_test"));
    // 已解决详情不保留。
    state.mark_conflict_detail_started("cf_a".to_string());
    let resolved = ConflictDetail {
        open: false,
        ..detail.clone()
    };
    assert!(state.apply_conflict_detail_for(lib_gen, "cf_a", Ok(Some(resolved))));
    assert!(state.conflict_detail.is_none());

    state.mark_conflict_resolving("cf_a".to_string(), Some("item-a".to_string()));
    assert!(state.apply_resolve_result(
        lib_gen,
        Err("解决失败".to_string())
    ));
    assert!(state.conflict_resolving.is_none());
    assert_eq!(state.last_conflict_error.as_deref(), Some("解决失败"));

    state.mark_conflict_resolving("cf_a".to_string(), Some("item-a".to_string()));
    let resolution = ConflictResolution {
        conflict_id: "cf_a".to_string(),
        choice: ConflictChoice::KeepLocal,
        undo_token: "undo_x".to_string(),
        undo_expires_ms: 10_000,
        duplicate_path: None,
    };
    assert!(state.apply_resolve_result(lib_gen, Ok(resolution.clone())));
    assert_eq!(state.last_conflict_resolution, Some(resolution));
    state.conflict_undo_item = Some("item-a".to_string());

    // 非 reduce-motion 进入退场动画并在结束后清掉展开态。
    let now = web_time::Instant::now();
    state.toggle_conflict_diff(now, false);
    assert!(state.conflict_diff_expanded);
    state.begin_conflict_card_exit(detail.clone(), now, false);
    assert!(state.conflict_exit_detail.is_some());
    assert!(state.conflict_detail.is_none());
    // 模拟动画播完（jump 后 started 清空，下一帧收尾）。
    state.conflict_exit_anim.jump(0.0);
    let _ = state.tick_cloud_conflict(now);
    assert!(state.conflict_exit_detail.is_none());
    assert!(!state.conflict_diff_expanded);
}

#[test]
fn m3c_conflict_reduce_motion_skips_exit_animation_and_undo_expiry_clears_local_state() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib".to_string()));
    let lib_gen = state.library_gen;
    let rec = record("item-a", Vec::new(), "ours", "theirs");
    let detail = ConflictDetail {
        record: rec,
        word_diff: Vec::new(),
        open: true,
    };
    let now = web_time::Instant::now();
    state.begin_conflict_card_exit(detail, now, true);
    assert!(state.conflict_exit_detail.is_none());
    state.toggle_conflict_diff(now, true);
    assert!(state.conflict_diff_expanded);
    assert!(state.conflict_diff_anim.value(now) >= 0.999);
    state.toggle_conflict_diff(now, true);
    assert!(!state.conflict_diff_expanded);

    state.last_conflict_resolution = Some(ConflictResolution {
        conflict_id: "cf_a".to_string(),
        choice: ConflictChoice::UseTheirs,
        undo_token: "undo_x".to_string(),
        undo_expires_ms: 10_000,
        duplicate_path: None,
    });
    state.conflict_undo_item = Some("item-a".to_string());
    assert!(state.apply_undo_result(lib_gen, Ok(false)));
    assert!(state.last_conflict_resolution.is_none());
    assert!(state.conflict_undo_item.is_none());
    assert_eq!(
        state.last_conflict_error.as_deref(),
        Some(UNDO_EXPIRED_MESSAGE)
    );

    state.last_conflict_resolution = Some(ConflictResolution {
        conflict_id: "cf_a".to_string(),
        choice: ConflictChoice::KeepBoth,
        undo_token: "undo_y".to_string(),
        undo_expires_ms: 10_000,
        duplicate_path: Some("dup.md".to_string()),
    });
    state.conflict_undo_item = Some("item-a".to_string());
    assert!(state.apply_undo_result(lib_gen, Err("撤销失败".to_string())));
    assert!(state.last_conflict_resolution.is_none());
    assert_eq!(state.last_conflict_error.as_deref(), Some("撤销失败"));
}

#[test]
fn m3c_history_modal_keys_trap_focus_and_only_escape_closes() {
    // 背景快捷键（j/k/delete/space 等）在模态层内一律被消费，不触发后台操作。
    for key in ["j", "k", "delete", "select", "x"] {
        assert_eq!(
            cloud_history_key_action(key, false, false, false, CloudHistoryFocus::Close, false),
            CloudHistoryKeyAction::Consume,
            "key={key}"
        );
    }
    assert_eq!(
        cloud_history_key_action("tab", false, false, false, CloudHistoryFocus::Close, false),
        CloudHistoryKeyAction::CycleFocus { backwards: false }
    );
    assert_eq!(
        cloud_history_key_action("down", false, false, false, CloudHistoryFocus::Close, false),
        CloudHistoryKeyAction::SelectNext
    );
    assert_eq!(
        cloud_history_key_action("up", false, false, false, CloudHistoryFocus::Close, false),
        CloudHistoryKeyAction::SelectPrev
    );
    assert_eq!(
        cloud_history_key_action("enter", false, false, false, CloudHistoryFocus::Close, false),
        CloudHistoryKeyAction::Close
    );
    assert_eq!(
        cloud_history_key_action("escape", false, false, false, CloudHistoryFocus::List, false),
        CloudHistoryKeyAction::Close
    );
    assert_eq!(
        cloud_history_key_action("tab", true, false, false, CloudHistoryFocus::Close, false),
        CloudHistoryKeyAction::CycleFocus { backwards: true }
    );
    // 带修饰键或长按一律吞掉，不动作。
    assert_eq!(
        cloud_history_key_action("escape", false, true, false, CloudHistoryFocus::Close, true),
        CloudHistoryKeyAction::Consume
    );
    assert_eq!(
        cloud_history_key_action("enter", false, false, true, CloudHistoryFocus::Restore, true),
        CloudHistoryKeyAction::Consume
    );
    // Enter 在恢复按钮上仅在可恢复时触发恢复。
    assert_eq!(
        cloud_history_key_action("enter", false, false, false, CloudHistoryFocus::Restore, true),
        CloudHistoryKeyAction::Restore
    );
    assert_eq!(
        cloud_history_key_action("enter", false, false, false, CloudHistoryFocus::Restore, false),
        CloudHistoryKeyAction::Consume
    );
    assert_eq!(
        cloud_history_key_action("space", false, false, false, CloudHistoryFocus::List, true),
        CloudHistoryKeyAction::Consume
    );

    // Tab 在层内循环；空历史跳过列表项。
    assert_eq!(CloudHistoryFocus::Close.cycle(true, false), CloudHistoryFocus::Restore);
    assert_eq!(CloudHistoryFocus::Restore.cycle(true, false), CloudHistoryFocus::List);
    assert_eq!(CloudHistoryFocus::List.cycle(true, false), CloudHistoryFocus::Close);
    assert_eq!(CloudHistoryFocus::Close.cycle(true, true), CloudHistoryFocus::List);
    assert_eq!(CloudHistoryFocus::Close.cycle(false, false), CloudHistoryFocus::Restore);
    assert_eq!(CloudHistoryFocus::Restore.cycle(false, false), CloudHistoryFocus::Close);
}

#[test]
fn m3c_history_key_consumption_leaves_history_selection_and_tasks_unchanged() {
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib".to_string()));
    let lib_gen = state.library_gen;
    assert!(state.apply_history(
        lib_gen,
        Ok(vec![entry("c3", 3_000, true), entry("c2", 2_000, false)])
    ));
    state.settle_history_selection(0);
    state.select_history_version("c2".to_string());
    let before_selected = state.history_selected.clone();
    let before_history = state.history.clone();
    let before_restoring = state.history_restoring;
    // 背景快捷键（带修饰/长按）在历史层内不产生恢复或选中变化。
    for key in ["j", "k", "delete", "space", "enter", "escape"] {
        let action = cloud_history_key_action(
            key,
            false,
            true,
            false,
            state.history_focus,
            state.history_restore_enabled(),
        );
        assert_eq!(action, CloudHistoryKeyAction::Consume, "key={key}");
    }
    assert_eq!(state.history_selected, before_selected);
    assert_eq!(state.history, before_history);
    assert_eq!(state.history_restoring, before_restoring);
}
