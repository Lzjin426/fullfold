//! Windows 原生内嵌 WebView 后端（WebView2 + Win32 圆角子窗口裁剪）。

use std::path::PathBuf;

use super::freeze::FreezeOutcome;
use super::protocol::{build_wry_webview, trace, verify_writable_dir, SnapshotMount};
use super::NativeWebView;

pub(super) fn capture_freeze_supported() -> bool {
    false
}

/// 一个真实存在的 WebView2 实例（连同必须与它同寿的 `WebContext` 与子窗口句柄）。
pub(crate) struct Live {
    webview: wry::WebView,
    _context: wry::WebContext,
    /// wry 创建的 `WRY_WEBVIEW` 子窗口 HWND；0 = 未找到，圆角跳过。
    child_hwnd: isize,
}

impl NativeWebView for Live {
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String> {
        self.webview
            .set_bounds(wry_rect(origin, size, scale))
            .map_err(|e| e.to_string())
    }

    fn set_corner_radius(&self, radius: Option<u32>) -> Result<(), String> {
        set_child_round_region(self.child_hwnd, radius)
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        self.webview.set_visible(visible).map_err(|e| e.to_string())
    }

    fn focus_parent(&self) -> Result<(), String> {
        self.webview.focus_parent().map_err(|e| e.to_string())
    }

    fn focus_webview(&self) -> Result<(), String> {
        self.webview.focus().map_err(|e| e.to_string())
    }

    fn load(&self, url: &str) -> Result<(), String> {
        self.webview.load_url(url).map_err(|e| e.to_string())
    }

    fn eval(&self, js: &str) -> Result<(), String> {
        self.webview.evaluate_script(js).map_err(|e| e.to_string())
    }

    fn capture_snapshot(
        &self,
    ) -> Option<(
        async_channel::Sender<FreezeOutcome>,
        async_channel::Receiver<FreezeOutcome>,
    )> {
        None
    }
}

fn wry_rect(origin: (f64, f64), size: (f64, f64), scale: f32) -> wry::Rect {
    use wry::dpi::{PhysicalPosition, PhysicalSize, Position, Size};
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    wry::Rect {
        position: Position::Physical(PhysicalPosition::new(
            (origin.0 * scale as f64).round() as i32,
            (origin.1 * scale as f64).round() as i32,
        )),
        size: Size::Physical(PhysicalSize::new(
            (size.0 * scale as f64).round().max(0.0) as u32,
            (size.1 * scale as f64).round().max(0.0) as u32,
        )),
    }
}

fn user_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let dir = base
        .join(crate::edition::current().app_dir())
        .join("webview2");
    verify_writable_dir(dir)
}

fn find_webview_child(parent_hwnd: isize) -> isize {
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
    if parent_hwnd == 0 {
        return 0;
    }
    let parent = HWND(parent_hwnd as *mut core::ffi::c_void);
    match unsafe { FindWindowExW(Some(parent), None, w!("WRY_WEBVIEW"), None) } {
        Ok(child) => child.0 as isize,
        Err(_) => 0,
    }
}

fn set_child_round_region(hwnd: isize, radius: Option<u32>) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CreateRoundRectRgn, DeleteObject, SetWindowRgn, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    if hwnd == 0 {
        return Ok(());
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        if let Some(radius) = radius.filter(|value| *value > 0) {
            let mut client = windows::Win32::Foundation::RECT::default();
            GetClientRect(hwnd, &mut client).map_err(|e| e.to_string())?;
            if client.right <= 0 || client.bottom <= 0 {
                return Ok(());
            }
            let diameter = (radius as i32).saturating_mul(2);
            let region =
                CreateRoundRectRgn(0, 0, client.right + 1, client.bottom + 1, diameter, diameter);
            if region.is_invalid() {
                return Err("CreateRoundRectRgn 失败".to_string());
            }
            if SetWindowRgn(hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(HGDIOBJ(region.0));
                return Err("SetWindowRgn 失败".to_string());
            }
        } else {
            let _ = SetWindowRgn(hwnd, None, true);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    raw: raw_window_handle::RawWindowHandle,
    mount: SnapshotMount,
    video_options: std::sync::Arc<std::sync::RwLock<super::video_player::VideoPlayerOptions>>,
    remote_failure: super::remote_media::RemoteMediaFailureSlot,
    url: &str,
    origin: (f64, f64),
    size: (f64, f64),
    scale: f32,
    visible: bool,
    bg: (u8, u8, u8),
    links: async_channel::Sender<String>,
    ipc: async_channel::Sender<String>,
) -> Result<Live, String> {
    let Some(data_dir) = user_data_dir() else {
        return Err("无法创建 WebView 数据目录（用户数据目录不可写），已退回浏览器打开".to_string());
    };
    let parent_hwnd = match raw {
        raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get(),
        _ => 0,
    };
    let (webview, context) = build_wry_webview(
        raw,
        data_dir,
        mount,
        video_options,
        remote_failure,
        url,
        wry_rect(origin, size, scale),
        visible,
        bg,
        links,
        ipc,
    )?;
    trace(format!(
        "created url={url} rect={origin:?}/{size:?} scale={scale}"
    ));
    Ok(Live {
        webview,
        _context: context,
        child_hwnd: find_webview_child(parent_hwnd),
    })
}
