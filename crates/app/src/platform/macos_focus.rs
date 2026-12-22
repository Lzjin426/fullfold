//! macOS 主窗 firstResponder 守卫与原生子视图焦点归还。

#![allow(unexpected_cfgs)] // objc msg_send 宏内部的 cfg(feature = "cargo-clippy") 不是本 crate 的 feature

/// 用户点击 GPUI 主界面时调用：若键盘焦点被隐藏/失活的子视图或 NSWindow 本身占着，
/// 立刻把 firstResponder 归还给 GPUIView，保证 GPUI 输入框可正常打字与中文组字。
///
/// 点击 WKWebView 等原生子视图不会进入 GPUI 根级捕获监听，因此不会误抢其内部焦点。
#[cfg(target_os = "macos")]
pub(crate) fn ensure_gpui_first_responder(window: &gpui_kit::Window) {
    use objc::runtime::{BOOL, Object};
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let gpui = handle.ns_view.as_ptr() as *mut Object;
    if gpui.is_null() {
        return;
    }
    unsafe {
        let ns_window: *mut Object = msg_send![gpui, window];
        if ns_window.is_null() {
            return;
        }
        let responder: *mut Object = msg_send![ns_window, firstResponder];
        if responder != gpui {
            // 用 objc::runtime::BOOL 接 BOOL 返回值：x86_64 是 i8、arm64 是 bool，
            // 与 objc 0.2 编码校验一致。
            let _: BOOL = msg_send![ns_window, makeFirstResponder: gpui];
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn ensure_gpui_first_responder(_window: &gpui_kit::Window) {}

/// 移除原生子视图前：若 `view`（或其子视图）正握着键盘焦点，先交还给 `gpui`。
///
/// # Safety
///
/// `view` 与 `gpui` 必须是主线程上仍然存活的 `NSView` 指针。
#[cfg(target_os = "macos")]
pub(crate) unsafe fn give_up_focus_from_view(
    view: *mut objc::runtime::Object,
    gpui: *mut objc::runtime::Object,
) {
    use objc::runtime::{BOOL, NO, Object};
    use objc::{class, msg_send, sel, sel_impl};

    if view.is_null() || gpui.is_null() {
        return;
    }
    unsafe {
        let ns_window: *mut Object = msg_send![view, window];
        if ns_window.is_null() {
            return;
        }
        let responder: *mut Object = msg_send![ns_window, firstResponder];
        if responder.is_null() {
            return;
        }
        let holds_focus = if responder == view {
            true
        } else {
            let is_view: BOOL = msg_send![responder, isKindOfClass: class!(NSView)];
            if is_view == NO {
                false
            } else {
                let inside: BOOL = msg_send![responder, isDescendantOf: view];
                inside != NO
            }
        };
        if holds_focus {
            let _: BOOL = msg_send![ns_window, makeFirstResponder: gpui];
        }
    }
}
