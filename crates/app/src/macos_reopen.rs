//! macOS Dock 重开恢复：最小化（或 ⌘H 隐藏）后点击 Dock 图标 / 再次双击 .app 时，
//! 把既有窗口搬回桌面并置前。
//!
//! gpui-pre 0.3.15 已在 macOS delegate 上实现
//! `applicationShouldHandleReopen:hasVisibleWindows:`（gpui-pre-macos `platform.rs`
//! 的 `should_handle_reopen`），但只有应用通过 `Application::on_reopen`
//! （gpui-pre `app.rs`）注册了回调才会被通知，且回调仅在 `hasVisibleWindows=NO`
//! 时触发；delegate 随后只返回 YES，不会替应用恢复窗口，而 AppKit 对非文档型
//! 应用也不会自动 `deminiaturize`。因此这里必须自己恢复窗口。

/// Dock 重开时单个既有窗口的恢复动作。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowRestoreAction {
    /// 最小化窗口要先 `deminiaturize:` 才能重新出现在桌面。
    pub deminiaturize: bool,
    /// 所有既有窗口都要 `makeKeyAndOrderFront:` 置前：
    /// 回调仅在没有可见窗口时触发，此刻每个窗口都不可见。
    pub order_front: bool,
}

/// 判定 Dock 重开时对单个窗口的恢复动作。
///
/// 输入为 `NSWindow.isMiniaturized`：最小化的窗口需要先降回桌面再置前；
/// 未最小化（应用被 ⌘H 隐藏等）的窗口只需置前。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn window_restore_action(minimized: bool) -> WindowRestoreAction {
    WindowRestoreAction {
        deminiaturize: minimized,
        order_front: true,
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::window_restore_action;
    use gpui_kit::Application;
    use objc::runtime::{Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};

    /// 在应用启动时注册 Dock 重开处理器（不替换 gpui-pre 已安装的
    /// `NSApplicationDelegate`，只挂接通告回调，不破坏原 delegate 链）。
    pub fn install(app: &Application) {
        app.on_reopen(|cx| {
            restore_windows();
            cx.activate(true);
        });
    }

    /// 逐个恢复既有 `NSWindow`：解除应用隐藏（⌘H）后，最小化窗口先
    /// `deminiaturize:`，再 `makeKeyAndOrderFront:` 置前。
    /// 无窗口时只走到激活应用（新建窗口不在本修复范围）。
    fn restore_windows() {
        unsafe {
            let ns_app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            if ns_app.is_null() {
                return;
            }
            let nil = std::ptr::null_mut::<Object>();
            let _: () = msg_send![ns_app, unhide: nil];
            let windows: *mut Object = msg_send![ns_app, windows];
            if windows.is_null() {
                return;
            }
            let count: usize = msg_send![windows, count];
            for index in 0..count {
                let window: *mut Object = msg_send![windows, objectAtIndex: index];
                if window.is_null() {
                    continue;
                }
                // 用 objc::runtime::BOOL 接 BOOL 返回值：x86_64 上是 i8、arm64 上是 bool，
                // 与 objc 0.2 的编码校验一致，避免 debug 构建在 Intel 上断言失败。
                let minimized: BOOL = msg_send![window, isMiniaturized];
                let action = window_restore_action(minimized == YES);
                if action.deminiaturize {
                    let _: () = msg_send![window, deminiaturize: nil];
                }
                if action.order_front {
                    let _: () = msg_send![window, makeKeyAndOrderFront: nil];
                }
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
    fn minimized_window_is_deminiaturized_then_fronted() {
        let action = window_restore_action(true);
        assert!(
            action.deminiaturize,
            "最小化窗口必须先 deminiaturize 才能重新出现在桌面"
        );
        assert!(action.order_front, "恢复的窗口必须置前");
    }

    #[test]
    fn hidden_non_minimized_window_is_only_brought_front() {
        let action = window_restore_action(false);
        assert!(!action.deminiaturize, "未最小化窗口不需要 deminiaturize");
        assert!(action.order_front, "隐藏的既有窗口仍需置前");
    }
}
