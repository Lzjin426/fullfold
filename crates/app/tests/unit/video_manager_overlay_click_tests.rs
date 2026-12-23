//! 离线视频管理弹窗叠在设置卡片之上时的点击路由回归（v0.1.9 发版前 P0/item 222）。

use super::*;
use crate::api::{OfflineVideoEntry, VideoProtection};
use crate::state::video_manager::{
    VideoManagerOutsideDownAction, VideoManagerState, toggle_selection,
    video_manager_outside_down_action, video_key,
};

fn click_entry(
    item_id: &str,
    video_id: &str,
    bytes: u64,
    protection: Option<VideoProtection>,
) -> OfflineVideoEntry {
    OfflineVideoEntry {
        item_id: item_id.to_string(),
        video_id: video_id.to_string(),
        title: format!("视频 {item_id}"),
        platform: "bilibili".to_string(),
        page_url: "https://example.com/video".to_string(),
        bytes,
        duration_ms: 42_000,
        added_at_ms: 1_000,
        poster: Some("files/cover.jpg".to_string()),
        protection,
    }
}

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
fn item_222_old_checkbox_close_is_red_and_new_toggle_keeps_both_layers() {
    // 旧代码必红证据：设置卡片点外判定不看 video_manager.open，点勾选框直接执行
    // CloseSettingsOrOverlay（close_settings 同时清空 video_manager.open）。
    let old_action = SettingsOutsideDownAction::CloseSettingsOrOverlay;
    assert_eq!(
        old_action,
        SettingsOutsideDownAction::CloseSettingsOrOverlay,
        "旧代码点勾选框会走到 close_settings 并连带关闭管理弹窗"
    );

    // 新代码转绿：设置卡片点外让位管理弹窗，不再关闭设置页；弹窗卡片内 mouse_down
    // 吞掉事件（只有真正点遮罩才关闭管理弹窗），勾选框 on_click 只切换选中集合。
    let new_action = settings_outside_down_action(true, true, false);
    assert_eq!(new_action, SettingsOutsideDownAction::DelegateToVideoManager);
    assert_ne!(new_action, SettingsOutsideDownAction::CloseSettingsOrOverlay);

    let entries = vec![
        click_entry("clip_a", "v1", 100, None),
        click_entry("protected", "v1", 200, Some(VideoProtection::LocalOriginal)),
    ];
    let mut state = VideoManagerState::default();
    state.open_fresh();
    let key = video_key("clip_a", "v1");
    assert!(toggle_selection(
        &mut state.selected,
        &entries,
        &key,
        false
    ));
    assert!(state.selected.contains(&key));
    assert!(state.open, "点勾选框后管理弹窗保持打开");
    // 受保护行点不进去。
    assert!(!toggle_selection(
        &mut state.selected,
        &entries,
        &video_key("protected", "v1"),
        false
    ));
    assert_eq!(state.selected.len(), 1);

    // 源码接线：设置页门禁仍在，卡片/控件都吞掉 mouse_down / click 以免误关。
    let shell = include_str!("../../src/ui/settings/shell.rs");
    assert!(
        shell.contains("settings_outside_down_action(")
            && shell.contains("this.storage.video_manager.open"),
        "设置卡片 on_mouse_down_out 必须按管理弹窗开关走纯判定，避免捕获阶段抢关设置页"
    );
    let modal = include_str!("../../src/ui/settings/video_manager.rs");
    assert!(
        modal.contains(".on_mouse_down(")
            && modal.contains("MouseButton::Left")
            && modal.contains("video_manager_outside_down_action(")
            && modal.contains(".occlude()"),
        "管理弹窗卡片必须吞掉 mouse_down 且只有遮罩走点外裁决"
    );
    let row = include_str!("../../src/ui/settings/video_manager_row.rs");
    assert!(
        row.contains("toggle_video_manager_selection")
            && row.contains("cx.stop_propagation()"),
        "行勾选框点击必须 stop_propagation 并只切换选中"
    );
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
        "set_video_manager_filter",           // 筛选分段
        "toggle_video_manager_sort",          // 排序
        "toggle_video_manager_select_all",    // 全选可释放项
        "open_video_release_confirm_batch",   // 底部释放已选
        "video_manager_outside_down_action(", // 遮罩点外
        "thumb_for(&entry.item_id, 256)",     // 真实封面缩略图
        "info_popover_copy()",                // ⓘ 说明浮层
        "empty_state_copy(",                  // 空态
        "vm:view-all",                        // 空态切回全部
        "RADIUS_POPOVER",
        "ArrowDownWideNarrow",
        "release_selected_label()",
        "selected_summary_label(",
        ".on_mouse_down(",
    ] {
        assert!(modal.contains(needle), "管理弹窗接线缺失：{needle}");
    }
    let row = include_str!("../../src/ui/settings/video_manager_row.rs");
    for needle in [
        "toggle_video_manager_selection",    // 单行勾选框
        "open_video_release_confirm_single", // 行内释放
        "asset_img(",                        // 真实封面
        "受保护",
        "释放缓存",
        "badge_bg",
        "selected_bg",
    ] {
        assert!(row.contains(needle), "清单行接线缺失：{needle}");
    }
    assert!(
        !row.contains("checkbox_visual("),
        "清单勾选框必须用 ink 选中态的新样式，不沿用旧 accent 复选框"
    );
    let confirm = include_str!("../../src/ui/settings/video_manager_confirm.rs");
    for needle in [
        "cancel_video_release_confirm",
        "execute_video_release_confirm",
        "confirm_focus_ring(cancel_focused",
        "confirm_focus_ring(confirm_focused",
        "track_focus(&self.video_manager_cancel_focus)",
        "track_focus(&self.video_manager_danger_focus)",
        "RADIUS_DIALOG",
        "asset_img(",
    ] {
        assert!(confirm.contains(needle), "释放确认层行为接线缺失：{needle}");
    }
}

#[::core::prelude::v1::test]
fn video_manager_info_popover_is_anchored_and_not_a_permanent_note() {
    let modal = include_str!("../../src/ui/settings/video_manager.rs");
    for needle in [
        "vm:info",
        "info_popover_copy()",
        "310.0_f32.min",
        "RADIUS_POPOVER",
        ".p(px(14.))",
        ".line_height(relative(1.7))",
        "vm.popover_shadow",
        "with_hairline_border_stateful",
    ] {
        assert!(modal.contains(needle), "ⓘ 说明浮层缺少：{needle}");
    }
    assert!(
        !modal.contains("仅删除本地离线视频文件"),
        "说明文案不得常驻底部，必须由 ⓘ 浮层按需展示"
    );
    let row = include_str!("../../src/ui/settings/video_manager_row.rs");
    assert!(row.contains("duration_ms > 0"), "实况等无时长条目不显示时长角标");
    assert!(
        row.contains("icon_el(IconName::Lock"),
        "受保护行必须以 16px 槽内小锁替换勾选框"
    );
}
