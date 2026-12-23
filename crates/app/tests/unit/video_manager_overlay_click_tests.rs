//! 离线视频管理弹窗叠在设置卡片之上时的点击路由回归（v0.1.9 发版前 P0）。

use super::*;
use crate::state::video_manager::{VideoManagerOutsideDownAction, video_manager_outside_down_action};

#[::core::prelude::v1::test]
fn settings_outside_down_yields_to_open_video_manager() {
    use SettingsOutsideDownAction::*;
    // 旧实现无视 video_manager_open：管理弹窗打开时点设置卡片外的任意位置都会走
    // close_settings（连带 video_manager.close），点勾选框/筛选/批量条直接退出设置页。
    // 勾选框、全选、筛选/排序、行内释放、遮罩与确认层都落在同一条设置卡片点外通道上，
    // 管理弹窗打开时必须统一交给管理弹窗自身处理。
    for language_open in [false, true] {
        assert_eq!(
            settings_outside_down_action(true, true, language_open),
            DelegateToVideoManager,
            "管理弹窗打开时设置卡片点外按下必须让位，不得关闭设置页"
        );
    }
    // 管理弹窗关闭后保留原行为：先收语言下拉，否则收起翻译浮层/关闭设置。
    assert_eq!(
        settings_outside_down_action(true, false, true),
        CloseLanguageDropdown
    );
    assert_eq!(
        settings_outside_down_action(true, false, false),
        CloseSettingsOrOverlay
    );
    // 非左键不触发任何关闭。
    assert_eq!(settings_outside_down_action(false, true, true), Ignore);
    assert_eq!(settings_outside_down_action(false, false, false), Ignore);
}

#[::core::prelude::v1::test]
fn video_manager_backdrop_closes_only_manager_and_respects_confirm() {
    use VideoManagerOutsideDownAction::*;
    // 点弹窗外遮罩：关闭管理弹窗（设置页由上面的设置层让位保持打开）。
    assert_eq!(video_manager_outside_down_action(false, false), CloseManager);
    // 确认层打开时点外只取消确认，管理弹窗保留。
    assert_eq!(video_manager_outside_down_action(false, true), CancelConfirm);
    // 在途释放期间不响应点外关闭/取消。
    assert_eq!(video_manager_outside_down_action(true, false), Ignore);
    assert_eq!(video_manager_outside_down_action(true, true), Ignore);
}

#[::core::prelude::v1::test]
fn video_manager_overlay_wires_controls_and_settings_gate() {
    let shell = include_str!("../../src/ui/settings/shell.rs");
    assert!(
        shell.contains("settings_outside_down_action(")
            && shell.contains("this.storage.video_manager.open"),
        "设置卡片 on_mouse_down_out 必须按管理弹窗开关走纯判定，避免捕获阶段抢关设置页"
    );
    let modal = include_str!("../../src/ui/settings/video_manager.rs");
    for needle in [
        "toggle_video_manager_selection",     // 单行勾选框
        "toggle_video_manager_select_all",    // 全选可释放项
        "set_video_manager_filter",           // 筛选
        "toggle_video_manager_sort",          // 排序
        "open_video_release_confirm_single",  // 行内释放
        "open_video_release_confirm_batch",   // 底部释放已选
        "video_manager_outside_down_action(", // 遮罩/确认层点外
        ".on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())",
    ] {
        assert!(modal.contains(needle), "管理弹窗控件接线缺失：{needle}");
    }
    let confirm = include_str!("../../src/ui/settings/video_manager_confirm.rs");
    for needle in [
        "cancel_video_release_confirm",
        "execute_video_release_confirm",
        "confirm_focus_ring(cancel_focused",
        "confirm_focus_ring(confirm_focused",
    ] {
        assert!(confirm.contains(needle), "释放确认层行为接线缺失：{needle}");
    }
}
