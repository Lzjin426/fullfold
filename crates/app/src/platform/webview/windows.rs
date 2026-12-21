//! Windows 原生内嵌 WebView 后端（WebView2 + Win32 原生裁剪区域）。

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
    /// 本 WebView2 控制器自己的父窗口（WRY_WEBVIEW 容器）HWND；0 = 尚未解析/失败。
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

    fn set_clip_rects(&self, rects: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
        let hwnd = if self.child_hwnd != 0 {
            self.child_hwnd
        } else {
            webview_child_hwnd(&self.webview)
        };
        if hwnd == 0 {
            return Err("未找到当前 WebView 实例的原生窗口句柄，无法设置裁剪".to_string());
        }
        set_child_clip_region(hwnd, rects)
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

/// 直接向当前 WebView2 控制器查询它自己的父窗口句柄，不再按类名遍历父窗口下"第一个"子窗。
fn webview_child_hwnd(webview: &wry::WebView) -> isize {
    use wry::WebViewExtWindows;
    let controller = webview.controller();
    // 类型由 ParentWindow 参数推断，避免直接依赖 wry 内部的 webview2-com windows 版本。
    let mut hwnd = unsafe { core::mem::MaybeUninit::zeroed().assume_init() };
    match unsafe { controller.ParentWindow(&mut hwnd) } {
        Ok(()) => {
            let raw: *mut core::ffi::c_void = unsafe { core::mem::transmute_copy(&hwnd) };
            raw as isize
        }
        Err(_) => 0,
    }
}

fn set_child_clip_region(
    hwnd: isize,
    rects: Option<&[(i32, i32, u32, u32)]>,
) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, ERROR, HGDIOBJ, RGN_OR,
    };
    if hwnd == 0 {
        return Err("WebView 原生窗口句柄无效".to_string());
    }
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        let Some(rects) = rects else {
            let _ = SetWindowRgn(hwnd, None, true);
            return Ok(());
        };
        // 先做精确并集（去重/合并重叠与相邻块），再逐块 OR 到 GDI 区域。
        // 注意 CombineRgn 的 dst 不能只传第一块、src2 传 NULL：那会让 GDI 返回 0 并丢掉后续块。
        let pieces = super::clip::merge_clip_rects(rects);
        let mut combined = CreateRectRgn(0, 0, 0, 0);
        if combined.is_invalid() {
            return Err("CreateRectRgn 失败".to_string());
        }
        for (x, y, w, h) in pieces {
            let right = x.saturating_add(w.min(i32::MAX as u32) as i32);
            let bottom = y.saturating_add(h.min(i32::MAX as u32) as i32);
            let piece = CreateRectRgn(x, y, right, bottom);
            if piece.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(combined.0));
                return Err("CreateRectRgn 失败".to_string());
            }
            let merged = CreateRectRgn(0, 0, 0, 0);
            if merged.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(piece.0));
                let _ = DeleteObject(HGDIOBJ(combined.0));
                return Err("CreateRectRgn 失败".to_string());
            }
            let status = CombineRgn(Some(merged), Some(combined), Some(piece), RGN_OR);
            let _ = DeleteObject(HGDIOBJ(piece.0));
            let _ = DeleteObject(HGDIOBJ(combined.0));
            if status.0 == ERROR {
                let _ = DeleteObject(HGDIOBJ(merged.0));
                return Err("CombineRgn 合并裁剪区域失败".to_string());
            }
            combined = merged;
        }
        if SetWindowRgn(hwnd, Some(combined), true) == 0 {
            let _ = DeleteObject(HGDIOBJ(combined.0));
            return Err("SetWindowRgn 失败".to_string());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    raw: raw_window_handle::RawWindowHandle,
    mount: SnapshotMount,
    video_options: std::sync::Arc<std::sync::RwLock<super::video_player::VideoPlayerOptions>>,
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
    let (webview, context) = build_wry_webview(
        raw,
        data_dir,
        mount,
        video_options,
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
    let child_hwnd = webview_child_hwnd(&webview);
    if child_hwnd == 0 {
        trace("webview child hwnd unresolved; clip requests will fail until available".to_string());
    }
    Ok(Live {
        webview,
        _context: context,
        child_hwnd,
    })
}
