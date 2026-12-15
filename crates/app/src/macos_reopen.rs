//! macOS Dock 重开恢复：最小化、⌘H 隐藏或关窗（红叉 / ⌘W）后点击 Dock 图标 /
//! 再次双击 .app 时，把既有 GPUI 窗口搬回桌面并置前，或在无窗口时重建主窗口。
//!
//! gpui-pre 0.3.15 已在 macOS delegate 上实现
//! `applicationShouldHandleReopen:hasVisibleWindows:`（gpui-pre-macos `platform.rs`
//! 的 `should_handle_reopen`），但只有应用通过 `Application::on_reopen`
//! （gpui-pre `app.rs`）注册了回调才会被通知，且回调仅在 `hasVisibleWindows=NO`
//! 时触发；delegate 随后只返回 YES，不会替应用恢复窗口，而 AppKit 对非文档型
//! 应用也不会自动 `deminiaturize`。
//!
//! 关键约束：**严禁直接遍历 `[NSApplication sharedApplication].windows`**！
//! AppKit/TextInputUI 会在该数组中维护隐藏的内部 `NSWindow`（如 `500×500` 的
//! 透明无名窗与菜单栏辅助窗）；对它们调用 `makeKeyAndOrderFront:` 会把透明空窗
//! 强行拉上屏幕，随后永久令 `hasVisibleWindows=YES` 毒化 `on_reopen`，导致
//! 最小化的主窗口再也无法恢复。这里只通过 GPUI 自身登记的 `cx.windows()` 定位
//! 目标窗口，并在原生侧叠加 `isKindOfClass: GPUIWindow` 防御校验。

/// Dock 重开时的整体分流策略。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReopenPlan {
    /// 至少存在一个已登记的 GPUI 窗口：解除隐藏并恢复既有窗口。
    RestoreExisting,
    /// 当前没有任何 GPUI 窗口（例如用户点击红叉 / ⌘W 关窗后进程驻留）：重建主窗口。
    OpenNewMainWindow,
}

/// 根据 GPUI 自身登记的窗口数判定 Dock 重开策略。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn plan_reopen(gpui_window_count: usize) -> ReopenPlan {
    if gpui_window_count == 0 {
        ReopenPlan::OpenNewMainWindow
    } else {
        ReopenPlan::RestoreExisting
    }
}

/// Dock 重开时单个原生窗口的恢复动作。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowRestoreAction {
    /// 最小化窗口要先 `deminiaturize:` 才能重新出现在桌面。
    pub deminiaturize: bool,
    /// 仅对属于 GPUI 的窗口执行 `makeKeyAndOrderFront:` 置前。
    pub order_front: bool,
}

/// 判定 Dock 重开时对单个原生窗口的恢复动作。
///
/// - 非 `GPUIWindow`（如 AppKit/TextInputUI 内部隐藏 `500×500` 透明窗）：一律拒绝操作；
/// - 最小化的 `GPUIWindow`：先 `deminiaturize:` 再 `makeKeyAndOrderFront:`；
/// - 未最小化的 `GPUIWindow`（如 ⌘H 隐藏）：仅 `makeKeyAndOrderFront:`。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn window_restore_action(is_gpui_window: bool, minimized: bool) -> WindowRestoreAction {
    if !is_gpui_window {
        return WindowRestoreAction {
            deminiaturize: false,
            order_front: false,
        };
    }
    WindowRestoreAction {
        deminiaturize: minimized,
        order_front: true,
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)] // objc 宏内部的 `cfg(feature = "cargo-clippy")` 不是本 crate 的 feature
mod native {
    use super::{plan_reopen, window_restore_action, ReopenPlan};
    use gpui_kit::{App, Application, Window};
    use objc::runtime::{Class, Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// 在应用启动时注册 Dock 重开处理器（不替换 gpui-pre 已安装的
    /// `NSApplicationDelegate`，只挂接通告回调，不破坏原 delegate 链）。
    pub fn install(app: &Application) {
        app.on_reopen(|cx| {
            handle_reopen(cx);
        });
    }

    fn handle_reopen(cx: &mut App) {
        let handles = cx.windows();
        match plan_reopen(handles.len()) {
            ReopenPlan::OpenNewMainWindow => {
                unhide_app();
                if let Err(err) = crate::app::run::open_main_window(cx) {
                    crate::logging::line("ERROR", &format!("macos reopen: 打开主窗口失败：{err}"));
                }
                cx.activate(true);
            }
            ReopenPlan::RestoreExisting => {
                unhide_app();
                for handle in handles {
                    let _ = handle.update(cx, |_, window, _| {
                        restore_gpui_window(window);
                    });
                }
                cx.activate(true);
            }
        }
    }

    /// 解除应用级隐藏（⌘H），不触碰 `[NSApp windows]`。
    fn unhide_app() {
        unsafe {
            let ns_app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let nil = std::ptr::null_mut::<Object>();
            let _: () = msg_send![ns_app, unhide: nil];
        }
    }

    /// 经由 GPUI `Window` 的 `HasWindowHandle` 精准拿到对应的 `NSWindow`，
    /// 校验其属于 `GPUIWindow` 后再按需 `deminiaturize:` + `makeKeyAndOrderFront:`。
    fn restore_gpui_window(window: &Window) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        let Some(gpui_window_class) = Class::get("GPUIWindow") else {
            return;
        };
        unsafe {
            let ns_view = handle.ns_view.as_ptr() as *mut Object;
            if ns_view.is_null() {
                return;
            }
            let ns_window: *mut Object = msg_send![ns_view, window];
            if ns_window.is_null() {
                return;
            }
            // 用 objc::runtime::BOOL 接 BOOL 返回值：x86_64 上是 i8、arm64 上是 bool，
            // 与 objc 0.2 的编码校验一致，避免 debug 构建在 Intel 上断言失败。
            let is_gpui: BOOL = msg_send![ns_window, isKindOfClass: gpui_window_class];
            let minimized: BOOL = msg_send![ns_window, isMiniaturized];
            let action = window_restore_action(is_gpui == YES, minimized == YES);
            let nil = std::ptr::null_mut::<Object>();
            if action.deminiaturize {
                let _: () = msg_send![ns_window, deminiaturize: nil];
            }
            if action.order_front {
                let _: () = msg_send![ns_window, makeKeyAndOrderFront: nil];
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use native::install;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimized_gpui_window_is_deminiaturized_then_fronted() {
        let action = window_restore_action(true, true);
        assert!(
            action.deminiaturize,
            "最小化的 GPUI 窗口必须先 deminiaturize 才能重新出现在桌面"
        );
        assert!(action.order_front, "恢复的 GPUI 窗口必须置前");
    }

    #[test]
    fn hidden_non_minimized_gpui_window_is_only_brought_front() {
        let action = window_restore_action(true, false);
        assert!(!action.deminiaturize, "未最小化窗口不需要 deminiaturize");
        assert!(action.order_front, "隐藏的既有 GPUI 窗口仍需置前");
    }

    #[test]
    fn non_gpui_system_window_is_never_restored_or_fronted() {
        for minimized in [false, true] {
            let action = window_restore_action(false, minimized);
            assert!(
                !action.deminiaturize && !action.order_front,
                "系统内部非 GPUIWindow（如 500x500 透明辅助窗）绝不能被恢复或置前"
            );
        }
    }

    #[test]
    fn empty_window_list_triggers_new_main_window() {
        assert_eq!(plan_reopen(0), ReopenPlan::OpenNewMainWindow);
        assert_eq!(plan_reopen(1), ReopenPlan::RestoreExisting);
        assert_eq!(plan_reopen(2), ReopenPlan::RestoreExisting);
    }
}
