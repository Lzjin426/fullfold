//! macOS ⌘Q 快捷键路由：主窗与对照窗都汇入统一退出协调器。

use crate::*;

/// 应用级按键兜底：焦点在独立对照窗等非主窗时，⌘Q 也统一路由到主窗退出协调器。
/// 主窗自身仍由根捕获/冒泡入口处理（那里可保留快捷键录制与下载弹窗的既有优先级）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn intercept_app_quit_keystroke(
    event: &KeystrokeEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if !is_app_quit_shortcut(
        event.keystroke.key.as_str(),
        event.keystroke.modifiers,
        crate::platform::caps().is_macos,
        false,
    ) {
        return;
    }
    let Some(main) = crate::app::run::main_window(cx) else {
        return;
    };
    if main.handle.window_id() == window.window_handle().window_id() {
        return;
    }
    let blocked_by_other_ui = main
        .view
        .read_with(cx, |view, _| {
            view.video.close_guard_open
                || view.exit.draft_guard_open()
                || view.window_controls.shortcut_recording.is_some()
        })
        .unwrap_or(true);
    if blocked_by_other_ui {
        return;
    }
    let handled = main
        .handle
        .update(cx, |_, main_window, cx| {
            let ok = main
                .view
                .update(cx, |view, cx| {
                    view.request_app_quit(main_window, cx);
                })
                .is_ok();
            if ok {
                // 若进入等待/草稿阻止，主窗置前让保护弹窗、等待卡或重试卡可见。
                crate::platform::shortcut_window::set_main_window_visible(
                    main_window,
                    cx,
                    true,
                    None,
                );
            }
            ok
        })
        .unwrap_or(false);
    if handled {
        cx.stop_propagation();
    }
}

/// 纯按键判定：macOS 裸 ⌘Q（不带其他修饰键、非长按连发）。
pub(crate) fn is_app_quit_shortcut(
    key: &str,
    mods: Modifiers,
    is_macos: bool,
    is_held: bool,
) -> bool {
    is_macos
        && !is_held
        && key.eq_ignore_ascii_case("q")
        && mods.platform
        && !mods.control
        && !mods.alt
        && !mods.shift
}
