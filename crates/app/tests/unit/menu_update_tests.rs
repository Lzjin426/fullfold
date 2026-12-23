//! macOS 原生菜单命令映射与更新检查闸门的跨平台回归（不启动窗口/GUI）。

use super::{
    MainMenuCommand, MainMenuDispatchPlan, MainMenuEffect, main_menu_effect,
    plan_main_menu_dispatch,
};
use crate::app::update::{
    UpdateCheckGate, manual_update_check_notice, update_check_gate,
};
use crate::ui::settings_modal::SettingsTab;

#[::core::prelude::v1::test]
fn check_updates_menu_command_maps_to_about_tab_and_manual_check() {
    // 原生菜单「检查更新…」必须落到 AppView：打开「设置 › 关于与更新」并立即发起手动检查。
    assert_eq!(
        main_menu_effect(MainMenuCommand::CheckUpdates),
        MainMenuEffect {
            open_settings: Some(SettingsTab::About),
            manual_update_check: true,
        }
    );
    // 「设置…」菜单只打开通用页，不触发更新检查。
    assert_eq!(
        main_menu_effect(MainMenuCommand::OpenSettings(SettingsTab::General)),
        MainMenuEffect {
            open_settings: Some(SettingsTab::General),
            manual_update_check: false,
        }
    );
}

#[::core::prelude::v1::test]
fn active_window_menu_command_defers_until_window_is_restored() {
    // 旧行为：窗口活跃时在全局 action 监听里同步 handle.update，窗口正被 GPUI 取出 →
    // "window not found" 被静默吞掉；修复后必须先 defer 到 effect flush 之后。
    assert_eq!(
        plan_main_menu_dispatch(true),
        MainMenuDispatchPlan::DeferThenApplyToWindow
    );
    // 无主窗（关窗到 Dock）走重建后执行。
    assert_eq!(
        plan_main_menu_dispatch(false),
        MainMenuDispatchPlan::ReopenThenApply
    );
}

#[::core::prelude::v1::test]
fn manual_update_check_every_blocked_gate_gives_visible_feedback() {
    // 开发版：明确可见提示（设置页关于与更新状态 + 顶部通知）。
    let dev = update_check_gate(true, false, false, false);
    assert_eq!(dev, UpdateCheckGate::DevDisabled);
    assert_eq!(
        manual_update_check_notice(dev),
        Some(crate::edition::DEV_UPDATE_DISABLED)
    );

    // 正在检查/下载/安装中：不再静默 return，给出等待提示；设置页同时展示当前状态。
    let busy = update_check_gate(false, true, false, false);
    assert_eq!(busy, UpdateCheckGate::AlreadyBusy);
    assert!(manual_update_check_notice(busy).is_some_and(|t| !t.is_empty()));

    // 退出等待会话期间、更新安装/重启期间：不静默吞掉手动点击。
    let exiting = update_check_gate(false, false, true, false);
    assert_eq!(exiting, UpdateCheckGate::ExitPending);
    assert!(manual_update_check_notice(exiting).is_some_and(|t| !t.is_empty()));
    let restarting = update_check_gate(false, false, false, true);
    assert_eq!(restarting, UpdateCheckGate::RestartActive);
    assert!(manual_update_check_notice(restarting).is_some_and(|t| !t.is_empty()));

    // 正常正式版：放行真实检查且不弹拦截提示。
    let proceed = update_check_gate(false, false, false, false);
    assert_eq!(proceed, UpdateCheckGate::Proceed);
    assert_eq!(manual_update_check_notice(proceed), None);

    // 优先级：开发版永远优先于忙碌/退出/重启状态。
    assert_eq!(
        update_check_gate(true, true, true, true),
        UpdateCheckGate::DevDisabled
    );
}

#[::core::prelude::v1::test]
fn native_menu_dispatch_defers_out_of_window_update_and_reports_dropped_commands() {
    let src = include_str!("../../src/app/run.rs");
    assert!(
        src.contains("MainMenuDispatchPlan::DeferThenApplyToWindow =>"),
        "有主窗时必须走延后派发分支"
    );
    assert!(src.contains("cx.defer(move |cx|"));
    assert!(
        src.contains("main menu command dropped"),
        "不再用 let _ 静默丢弃菜单命令失败"
    );
    // 退出菜单同样先 defer，避免在窗口 action 派发栈内套娃 update。
    let quit = src
        .split_once("pub(crate) fn request_app_quit_from_menu")
        .map(|(_, tail)| tail.split_once("pub(crate) enum MainMenuCommand").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    assert!(quit.contains("cx.defer("));
}
