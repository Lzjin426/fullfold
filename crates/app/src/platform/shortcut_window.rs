use gpui_kit::{App, Window};

pub(crate) fn toggle_main_window(window: &Window, cx: &App, x11_time: Option<u32>) -> bool {
    #[cfg(target_os = "macos")]
    let active = crate::macos_reopen::app_is_active();
    #[cfg(target_os = "windows")]
    let active = windows_has_foreground(window);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let active = window.is_window_active();
    set_main_window_visible(window, cx, !active, x11_time)
}

/// Whether the platform accepted the activation request. X11 leaves the final decision
/// to the window manager even after delivery succeeds.
pub(crate) fn set_main_window_visible(
    window: &Window,
    _cx: &App,
    visible: bool,
    _x11_time: Option<u32>,
) -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::macos_reopen::set_main_window_visible(window, _cx, visible);
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        if !visible {
            window.minimize_window();
            return true;
        }
        #[cfg(target_os = "windows")]
        let requested = windows_has_foreground(window) || activate_windows(window);
        #[cfg(target_os = "linux")]
        let requested = window.is_window_active()
            || _x11_time.is_some_and(|time| activate_x11(window, time).is_some());
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let requested = false;
        if !requested {
            #[cfg(target_os = "windows")]
            flash_windows_taskbar(window);
            #[cfg(not(target_os = "windows"))]
            window.request_attention();
        }
        requested
    }
}

#[cfg(target_os = "windows")]
fn window_hwnd(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _))
}

#[cfg(target_os = "windows")]
fn windows_has_foreground(window: &Window) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    window_hwnd(window).is_some_and(|hwnd| hwnd == unsafe { GetForegroundWindow() })
}

#[cfg(target_os = "windows")]
fn activate_windows(window: &Window) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_SHOWNOACTIVATE, SetForegroundWindow, ShowWindowAsync,
    };
    let Some(hwnd) = window_hwnd(window) else {
        return false;
    };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
        }
        SetForegroundWindow(hwnd).as_bool()
    }
}

#[cfg(target_os = "windows")]
fn flash_windows_taskbar(window: &Window) {
    use windows::Win32::UI::WindowsAndMessaging::{FLASHW_TRAY, FLASHWINFO, FlashWindowEx};
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: FLASHW_TRAY,
        uCount: 1,
        dwTimeout: 0,
    };
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

#[cfg(target_os = "linux")]
fn activate_x11(window: &Window, timestamp: u32) -> Option<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};

    if timestamp == 0 {
        return None;
    }
    let target = match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        RawWindowHandle::Xlib(handle) => handle.window.try_into().ok()?,
        _ => return None,
    };
    let (conn, _) = x11rb::connect(None).ok()?;
    let root = conn.get_geometry(target).ok()?.reply().ok()?.root;
    let atom = conn
        .intern_atom(true, b"_NET_ACTIVE_WINDOW")
        .ok()?
        .reply()
        .ok()?
        .atom;
    if atom == 0 {
        return None;
    }
    // EWMH source 1 is an application request. The captured KeyPress supplies server time.
    let event = ClientMessageEvent::new(32, target, atom, [1, timestamp, 0, 0, 0]);
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )
    .ok()?
    .check()
    .ok()?;
    conn.flush().ok()
}
