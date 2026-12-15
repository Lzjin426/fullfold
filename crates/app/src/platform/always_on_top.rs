//! 主窗口「始终置顶」：把 GPUI 窗口句柄交给各平台原生 API 切换窗口层级。
//!
//! - Windows：`SetWindowPos(HWND_TOPMOST / HWND_NOTOPMOST)`，只改 Z 序，不移动、
//!   不缩放、不抢焦点；`WS_EX_TOPMOST` 由系统真实落在 HWND 上。
//! - macOS：`NSWindow.setLevel(NSFloatingWindowLevel / NSNormalWindowLevel)`。
//! - Linux 与其余桌面目标：安全 no-op（不改变任何窗口状态）。
//!
//! 纯函数 [`label`] 与 [`next_state`] 供顶栏按钮文案与状态切换共用，便于单测。
//! wasm 不编译本模块：浏览器页面没有系统级窗口置顶，入口在界面层直接隐藏。

use gpui_kit::Window;

/// 顶栏小图钉的悬停文案：未置顶给动作名，已置顶给取消动作名。
pub(crate) fn label(on: bool) -> &'static str {
    if on {
        crate::i18n::t("取消置顶")
    } else {
        crate::i18n::t("窗口始终置顶")
    }
}

/// 点击小图钉后的目标状态。
pub(crate) fn next_state(current: bool) -> bool {
    !current
}

/// 把窗口层级切到 `on`；返回原生调用是否成功。失败时调用方保持原状态。
pub(crate) fn apply(window: &Window, on: bool) -> bool {
    imp::apply(window, on)
}

#[cfg(target_os = "windows")]
mod imp {
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };

    pub(super) fn apply(window: &Window, on: bool) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return false;
        };
        let hwnd = HWND(handle.hwnd.get() as *mut core::ffi::c_void);
        let insert_after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .is_ok()
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)] // objc 宏内部的 `cfg(feature = "cargo-clippy")` 不是本 crate 的 feature
mod imp {
    use gpui_kit::Window;
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// AppKit 窗口层级：NSNormalWindowLevel = 0，NSFloatingWindowLevel = 3。
    const NORMAL_LEVEL: isize = 0;
    const FLOATING_LEVEL: isize = 3;

    pub(super) fn apply(window: &Window, on: bool) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return false;
        };
        unsafe {
            let ns_view = handle.ns_view.as_ptr() as *mut Object;
            let ns_window: *mut Object = msg_send![ns_view, window];
            if ns_window.is_null() {
                return false;
            }
            let level = if on { FLOATING_LEVEL } else { NORMAL_LEVEL };
            let _: () = msg_send![ns_window, setLevel: level];
        }
        true
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use gpui_kit::Window;

    /// Linux 等目标没有统一可靠的置顶协议：保持窗口层级不变。
    pub(super) fn apply(_window: &Window, _on: bool) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{label, next_state};

    #[test]
    fn label_matches_pin_state() {
        assert_eq!(label(false), "窗口始终置顶");
        assert_eq!(label(true), "取消置顶");
    }

    #[test]
    fn clicking_pin_toggles_state_each_time() {
        assert!(next_state(false));
        assert!(!next_state(true));
    }
}
