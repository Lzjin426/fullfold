//! 磁盘空间设置页 UI 约束回归（由 `lib.rs` 挂载）：方案 A 明细/提示/按钮接线与红线。

#[::core::prelude::v1::test]
fn settings_storage_page_renders_plan_a_breakdown_and_safe_clean_actions() {
    let src = include_str!("../../src/ui/settings/storage.rs");
    for needle in [
        "render_storage_confirm_modal",
        "set:store:breakdown",
        "set:store:clean",
        "set:store:empty-trash",
        "set:store:logs",
        "render_settings_storage",
        "打开日志文件夹",
        "自动管理",
    ] {
        assert!(src.contains(needle), "设置磁盘空间页缺少：{needle}");
    }
    // 诊断日志仍只打开日志文件夹，不计入图库占用。
    assert!(!src.contains("logs_bytes"));
    // v0.1.8 起移除「释放本地视频」整行入口，仅保留明细与安全清理。
    assert!(!src.contains("set:store:release-videos"));
    assert!(!src.contains("释放本地视频"));
    assert!(!src.contains("open_storage_release_confirm"));
}

#[::core::prelude::v1::test]
fn settings_storage_modal_defaults_to_cancel_and_blocks_background() {
    let src = include_str!("../../src/ui/settings/storage.rs");
    let shell = include_str!("../../src/ui/settings/shell.rs");
    let keyboard = include_str!("../../src/app/keyboard.rs");
    assert!(src.contains("render_storage_confirm_modal"));
    assert!(src.contains("confirm_focus_ring(cancel_focused"));
    assert!(shell.contains("handle_storage_confirm_key"));
    assert!(shell.contains("render_storage_confirm_modal"));
    assert!(keyboard.contains("handle_storage_confirm_key"));
    // 复用共享遮罩工具，避免自造全屏遮罩。
    assert!(src.contains("modal_shell::frame()"));
    assert!(src.contains("modal_shell::backdrop("));
    assert!(src.contains("modal_shell::scrim_alpha("));
}

#[::core::prelude::v1::test]
fn settings_storage_trash_reuses_locked_purge_snapshot_review() {
    let src = include_str!("../../src/app/storage_actions.rs");
    for needle in [
        "Job::EmptyTrash",
        "expected: None",
        "expected: Some(snapshot)",
        "handle_storage_trash_review",
        "handle_empty_trash_done_outcome",
        "StorageConfirmKind::EmptyTrash",
        "call clear_cache",
    ] {
        if needle == "call clear_cache" {
            assert!(!src.contains(&needle.replace("call ", ".")));
            continue;
        }
        assert!(src.contains(needle), "回收站确认复用契约缺少：{needle}");
    }
    let actions = include_str!("../../src/app/storage_actions.rs");
    assert!(actions.contains("force_request_storage_usage"), "清理后必须刷新统计");
}
