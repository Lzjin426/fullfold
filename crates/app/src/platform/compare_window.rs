//! 独立对照窗的平台窗口能力：真正把窗口设为系统级置顶（Always-on-Top）。
//!
//! UI 层只调用本模块，不出现任何 `target_os` 分支：
//! - Windows：`SetWindowPos(HWND_TOPMOST / HWND_NOTOPMOST)`，保留尺寸与激活态；
//! - macOS：`-[NSWindow setLevel:]`，置顶用 `NSFloatingWindowLevel`，复原用 `NSNormalWindowLevel`；
//! - Linux / wasm：没有可用的原生窗口句柄依赖，优雅退化为无操作（返回 `false`）。

use gpui_kit::Window;

/// 光标当前是否真实位于窗口范围内（含 Windows 拖动标题区等非客户区）。
///
/// Windows 的 HTCAPTION 区域会让 `Window::is_window_hovered()` 误报为 false，
/// 对照窗顶栏热区需要平台级坐标兜底，避免移入顶部时顶栏闪隐。
pub(crate) fn pointer_inside_window(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_impl::pointer_inside_window(window)
    }
    #[cfg(not(target_os = "windows"))]
    {
        window.is_window_hovered()
    }
}

/// 当前平台是否真正支持窗口置顶。
pub(crate) const fn supports_always_on_top() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 设置或取消系统级窗口置顶；返回平台是否成功执行。
///
/// 失败时保持窗口现状，由调用方决定 UI 是否退回原状态。
pub(crate) fn set_always_on_top(window: &Window, pinned: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_impl::set_always_on_top(window, pinned)
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::set_always_on_top(window, pinned)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (window, pinned);
        false
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowPos,
    };

    pub(super) fn pointer_inside_window(window: &Window) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return window.is_window_hovered();
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return window.is_window_hovered();
        };
        let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            if GetCursorPos(&mut cursor).is_err() || GetWindowRect(hwnd, &mut rect).is_err() {
                return window.is_window_hovered();
            }
        }
        cursor.x >= rect.left
            && cursor.x < rect.right
            && cursor.y >= rect.top
            && cursor.y < rect.bottom
    }

    pub(super) fn set_always_on_top(window: &Window, pinned: bool) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return false;
        };
        let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
        let insert_after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // 只改 Z 序层级：不移动、不改尺寸、不抢焦点，保持对照窗原有位置与激活态。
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
mod macos_impl {
    use gpui_kit::Window;
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// AppKit `NSWindowLevel`：普通窗口 0，浮动置顶 3（高于普通窗口、低于弹窗/屏保）。
    const NS_NORMAL_WINDOW_LEVEL: isize = 0;
    const NS_FLOATING_WINDOW_LEVEL: isize = 3;

    pub(super) fn set_always_on_top(window: &Window, pinned: bool) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
            return false;
        };
        unsafe {
            let ns_view = raw.ns_view.as_ptr() as *mut Object;
            if ns_view.is_null() {
                return false;
            }
            let ns_window: *mut Object = msg_send![ns_view, window];
            if ns_window.is_null() {
                return false;
            }
            let level = if pinned {
                NS_FLOATING_WINDOW_LEVEL
            } else {
                NS_NORMAL_WINDOW_LEVEL
            };
            let _: () = msg_send![ns_window, setLevel: level];
            true
        }
    }
}
