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

#[::core::prelude::v1::test]
fn settings_storage_offline_video_row_is_light_entry_to_manager_modal() {
    let storage = include_str!("../../src/ui/settings/storage.rs");
    for needle in [
        "set:store:manage-videos",
        "管理视频…",
        "离线视频",
        "open_video_manager",
        "offline_video_bytes()",
    ] {
        assert!(storage.contains(needle), "离线视频轻入口缺少：{needle}");
    }
    assert!(
        !storage.contains("set:store:release-videos"),
        "设置页不应恢复整行释放入口"
    );
    let shell = include_str!("../../src/ui/settings/shell.rs");
    let keyboard = include_str!("../../src/app/keyboard.rs");
    let lib = include_str!("../../src/lib.rs");
    for needle in [
        "render_video_manager_modal",
        "handle_video_manager_key",
        "video_manager_focus",
        "video_manager_primary_focus",
        "manage_videos_focus",
    ] {
        assert!(
            shell.contains(needle) || keyboard.contains(needle) || lib.contains(needle),
            "管理弹窗接线缺少：{needle}"
        );
    }
    assert!(keyboard.contains("self.storage.video_manager.open"));
    assert!(shell.contains("self.storage.video_manager.open"));
    assert!(lib.contains("Msg::VideoReleaseDone"));
}

#[::core::prelude::v1::test]
fn video_manager_modal_reuses_shell_and_defaults_confirm_to_cancel() {
    let modal = include_str!("../../src/ui/settings/video_manager.rs");
    let row = include_str!("../../src/ui/settings/video_manager_row.rs");
    let confirm = include_str!("../../src/ui/settings/video_manager_confirm.rs");
    let state = include_str!("../../src/state/video_manager.rs");
    for needle in [
        "info_popover_copy()",
        "release_pending()",
        "removal_visual",
        "modal_shell::frame()",
        "modal_shell::backdrop(",
        "modal_shell::centered()",
        "modal_shell::scrim_alpha(",
        "track_focus(&self.video_manager_focus)",
        "on_mouse_down",
    ] {
        assert!(modal.contains(needle), "管理弹窗缺少：{needle}");
    }
    for needle in [
        "受保护",
        "释放缓存",
        "asset_img(",
        "with_hairline_border",
        "vm_checkbox(",
    ] {
        assert!(row.contains(needle), "清单行缺少：{needle}");
    }
    for needle in [
        "modal_shell::frame()",
        "modal_shell::backdrop(",
        "modal_shell::centered()",
        "modal_shell::scrim_alpha(",
        "confirm_focus_ring(cancel_focused",
        "confirm_focus_ring(confirm_focused",
        "track_focus(&self.video_manager_cancel_focus)",
        "track_focus(&self.video_manager_danger_focus)",
        "vm.danger",
        "cancel_video_release_confirm",
        "execute_video_release_confirm",
    ] {
        assert!(confirm.contains(needle), "确认层缺少：{needle}");
    }
    for needle in [
        "VIDEO_REMOVE_FADE_MS",
        "VIDEO_REMOVE_SHIFT_PX",
        "VideoManagerConfirmKeyAction::Cancel",
        "VideoManagerConfirmKeyAction::Confirm",
        "VideoManagerConfirmKeyAction::ToggleFocus",
    ] {
        assert!(state.contains(needle), "管理弹窗状态机缺少：{needle}");
    }
    // 保护项不可选、不可释放：选择与目标解析都过滤 protection。
    assert!(state.contains("entry.protection.is_none()"));
    let anim = include_str!("../../src/app/animation.rs");
    assert!(anim.contains("tick_video_manager_removals"));
    let actions = include_str!("../../src/app/storage_actions.rs");
    assert!(actions.contains("deferred_report"));
}

#[::core::prelude::v1::test]
fn video_on_demand_download_setting_and_release_keep_content_identity() {
    let settings_ui = include_str!("../../src/ui/settings/video.rs");
    for needle in [
        "剪藏时自动离线下载",
        "video_auto_download_on_clip",
        "save_preferences()",
        "ink_switch",
    ] {
        assert!(settings_ui.contains(needle), "按需下载设置缺少：{needle}");
    }
    for (name, src) in [
        ("reader", include_str!("../../src/ui/reader_video.rs")),
        (
            "inline menu",
            include_str!("../../src/ui/overlay/inline_video_menu.rs"),
        ),
        (
            "menu items",
            include_str!("../../src/ui/overlay/menu_items.rs"),
        ),
        ("inspector", include_str!("../../src/ui/inspector/panel.rs")),
    ] {
        assert!(src.contains("离线下载"), "{name} 缺少按需下载入口");
    }
    let messages = include_str!("../../src/app/messages_video.rs");
    assert!(
        !messages.contains("sha256.clear"),
        "释放视频不得清空内容身份摘要"
    );
    assert!(
        messages.contains("self.settings.video_auto_download_on_clip"),
        "自动下载开关必须接入入库通知"
    );
    let video_core = include_str!("../../../core/src/video/mod.rs");
    assert!(!video_core.contains("item.sha256.clear()"));
    assert!(video_core.contains("video.content_sha256"));
    assert!(video_core.contains("video.content_bytes"));
    let api = include_str!("../../../core/src/api.rs");
    assert!(api.contains("pub content_sha256: Option<String>"));
    assert!(api.contains("pub content_bytes: Option<u64>"));
    assert!(api.contains("pub enum VideoProtection"));
    assert!(api.contains("pub struct OfflineVideoEntry"));
    assert!(api.contains("pub released_targets: Vec<VideoReleaseTarget>"));
}
