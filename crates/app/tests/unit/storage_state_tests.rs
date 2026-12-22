//! 「设置 → 磁盘空间」状态机与安全边界回归（由 `state/storage.rs` 挂载）。

use super::*;
use crate::api::{SafeCleanOutcome, TrashSnapshot};
use std::sync::Arc;

fn empty_trash_confirm(snapshot: Option<TrashSnapshot>) -> StorageConfirm {
    let mut confirm = StorageConfirm::empty_trash("lib_stamp".to_string(), 9);
    let StorageConfirmKind::EmptyTrash { snapshot: slot, .. } = &mut confirm.kind;
    *slot = snapshot.map(Arc::new);
    confirm
}

fn trash_snapshot(count: usize) -> TrashSnapshot {
    (0..count)
        .map(|index| {
            (
                format!("cap_01JTEST{index:018}"),
                (crate::api::ItemKind::Image, 1_700_000_000_000 + index as i64),
            )
        })
        .collect()
}

#[::core::prelude::v1::test]
fn dangerous_confirm_defaults_to_cancel_and_enter_never_deletes() {
    let locked = empty_trash_confirm(Some(trash_snapshot(2)));
    assert!(!locked.confirm_focused, "危险确认默认聚焦取消");
    assert!(locked.can_confirm(), "已锁定目标集合时确认按钮可用");
    assert_eq!(
        storage_confirm_key_action("enter", false, false, &locked),
        StorageConfirmKeyAction::Cancel
    );
    assert_eq!(
        storage_confirm_key_action("space", false, false, &locked),
        StorageConfirmKeyAction::Cancel
    );
    assert_eq!(
        storage_confirm_key_action("escape", false, false, &locked),
        StorageConfirmKeyAction::Cancel
    );
    assert_eq!(
        storage_confirm_key_action("tab", false, false, &locked),
        StorageConfirmKeyAction::ToggleFocus
    );
    assert_eq!(
        storage_confirm_key_action("left", false, false, &locked),
        StorageConfirmKeyAction::ToggleFocus
    );

    // 只有用户明确切到确认按钮后，Enter 才会执行。
    let mut focused = empty_trash_confirm(Some(trash_snapshot(2)));
    focused.confirm_focused = true;
    assert_eq!(
        storage_confirm_key_action("enter", false, false, &focused),
        StorageConfirmKeyAction::Confirm
    );

    // 弹层/切屏按住或带修饰键时不触发任何动作。
    assert_eq!(
        storage_confirm_key_action("enter", true, false, &focused),
        StorageConfirmKeyAction::Ignore
    );
    assert_eq!(
        storage_confirm_key_action("enter", false, true, &focused),
        StorageConfirmKeyAction::Ignore
    );
}

#[::core::prelude::v1::test]
fn empty_trash_confirm_requires_locked_snapshot_before_confirming() {
    // 快照尚未返回：不能确认；即便焦点在确认位，Enter 也只能取消。
    let pending = empty_trash_confirm(None);
    assert!(!pending.can_confirm());
    assert!(!pending.busy);
    let mut focused = empty_trash_confirm(None);
    focused.confirm_focused = true;
    assert_eq!(
        storage_confirm_key_action("enter", false, false, &focused),
        StorageConfirmKeyAction::Cancel
    );

    // 空回收站：没有可执行集合，确认不可用。
    let empty = empty_trash_confirm(Some(TrashSnapshot::new()));
    assert!(!empty.can_confirm());

    // 已锁定非空快照：切到确认位后 Enter 才执行。
    let locked = empty_trash_confirm(Some(trash_snapshot(3)));
    assert!(locked.can_confirm());
    assert_eq!(locked.request_id(), 9);
    assert_eq!(
        storage_confirm_key_action("enter", false, false, &locked),
        StorageConfirmKeyAction::Cancel
    );
    let mut locked_focused = empty_trash_confirm(Some(trash_snapshot(3)));
    locked_focused.confirm_focused = true;
    assert_eq!(
        storage_confirm_key_action("enter", false, false, &locked_focused),
        StorageConfirmKeyAction::Confirm
    );
}

#[::core::prelude::v1::test]
fn busy_confirm_swallows_escape_and_enter() {
    let mut confirm = empty_trash_confirm(Some(trash_snapshot(2)));
    confirm.busy = true;
    confirm.confirm_focused = true;
    assert!(!confirm.can_confirm(), "在途时禁止重复执行");
    assert_eq!(
        storage_confirm_key_action("escape", false, false, &confirm),
        StorageConfirmKeyAction::Ignore,
        "执行中不允许关闭确认层导致状态丢失"
    );
    assert_eq!(
        storage_confirm_key_action("enter", false, false, &confirm),
        StorageConfirmKeyAction::Ignore
    );
    assert_eq!(
        storage_confirm_key_action("tab", false, false, &confirm),
        StorageConfirmKeyAction::Ignore,
        "执行中 Tab 不切换焦点；按键处理器始终吞掉、不穿透背景"
    );
}

#[::core::prelude::v1::test]
fn trash_summary_and_clean_notice_report_real_results() {
    assert_eq!(trash_usage_summary(0, 0), "空");
    let summary = trash_usage_summary(3, 225_443_840);
    assert!(summary.starts_with("3 项 · "), "summary={summary}");
    assert!(summary.contains("MB") || summary.contains("215"), "summary={summary}");

    let none = safe_clean_notice(&SafeCleanOutcome::default());
    assert_eq!(none, crate::i18n::t("没有可安全清理的临时缓存"));

    let ok = safe_clean_notice(&SafeCleanOutcome {
        freed_bytes: 2048,
        removed_files: 4,
        skipped_active: 1,
        failed: 0,
        error: None,
    });
    assert!(ok.contains(crate::i18n::t("已安全清理")), "ok={ok}");
    assert!(ok.contains(&crate::video_intake::bytes_label(2048)), "ok={ok}");

    let partial = safe_clean_notice(&SafeCleanOutcome {
        freed_bytes: 2048,
        removed_files: 4,
        skipped_active: 0,
        failed: 2,
        error: Some("locked".to_string()),
    });
    assert!(partial.contains("2"), "partial={partial}");
    assert!(partial.contains("已安全清理"), "partial={partial}");

    let all_failed = safe_clean_notice(&SafeCleanOutcome {
        freed_bytes: 0,
        removed_files: 0,
        skipped_active: 0,
        failed: 1,
        error: Some("locked".to_string()),
    });
    assert_eq!(
        all_failed,
        crate::i18n::t("安全清理未完成：有文件正被占用或无法删除")
    );
}

#[::core::prelude::v1::test]
fn storage_ui_never_wires_main_thumbnail_wipe_or_unsafe_delete() {
    let settings_src = include_str!("../../src/ui/settings/storage.rs");
    let actions_src = include_str!("../../src/app/storage_actions.rs");
    let core_src = include_str!("../../../core/src/disk_space.rs");
    let forbidden_call = concat!(".", "clear", "_cache");
    let forbidden_path = concat!("::", "clear", "_cache");
    for (name, src) in [
        ("设置页", settings_src),
        ("磁盘空间动作", actions_src),
        ("核心安全清理", core_src),
    ] {
        assert!(!src.contains(forbidden_call), "{name}不得调用整删主缩略图");
        assert!(!src.contains(forbidden_path), "{name}不得转接整删主缩略图");
    }

    // 方案 A 必备入口与只读/不计入提示必须在设置页落地。
    for needle in [
        "展开空间构成",
        "剪藏离线视频",
        "网页快照与配图",
        "本地图片",
        "外部图库/iCloud 临时缓存",
        "冗余与残留缓存",
        "主图库缩略图",
        "自动管理",
        "资料库记录",
        "安全清理",
        "清空回收站",
        "独立统计，不计入上方总量",
        "部分目录未完全统计（已达扫描上限），以上数值为已扫描部分",
        "打开日志文件夹",
    ] {
        assert!(settings_src.contains(needle), "设置页缺少：{needle}");
    }
    // 明确不做方案 B「管理大文件」抽屉，也不再提供「释放本地视频」入口。
    assert!(!settings_src.contains("管理大文件"));
    assert!(!settings_src.contains("释放本地视频"));
    assert!(!actions_src.contains("open_storage_release_confirm"));
    assert!(!actions_src.contains("StorageReleaseVideos"));
    let state_src = include_str!("../../src/state/storage.rs");
    assert!(!state_src.contains("ReleaseVideos"));
}
