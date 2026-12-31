//! macOS 原生内嵌 WebView 后端：wry WKWebView `build_as_child` 挂进
//! gpui-fast 的 native NSView surface（base → native → overlay）。
//!
//! 不再包自建命中宿主或 CALayer mask 挖洞：native surface 由 gpui-fast 合成树
//! 负责排序与裁剪，WKWebView 填满容器；滚动时由 native surface bounds 收敛可见交集
//! 并通过播放页 `__ffSetGeometry` 上移完整视频块。前景 UI 全部画在 GPUI overlay。

use std::cell::Cell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::NonNull;

use gpui_kit::{
    Bounds, DevicePixels, Point, Size, WindowCompositionSurface,
};
use raw_window_handle::{AppKitWindowHandle, RawWindowHandle};
use wry::WebViewExtMacOS;

use super::protocol::{build_wry_webview, trace, verify_writable_dir, SnapshotMount};
use super::{NativeWebView, PageGeometry};

/// 一个真实存在的 WKWebView 实例（连同必须与它同寿的 `WebContext` 与 native surface）。
pub(crate) struct Live {
    webview: wry::WebView,
    /// wry 文档要求：`WebContext` 一旦被 drop，macOS 上的自定义协议会失效。
    _context: wry::WebContext,
    native: WindowCompositionSurface,
    /// gpui-fast 分配的 native surface 容器 NSView（WKWebView 的父视图）。
    container: usize,
    scale: Cell<f32>,
}

impl NativeWebView for Live {
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String> {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.scale.set(scale);
        let surface = self
            .native
            .platform_surface()
            .map_err(|err| format!("native surface unavailable: {err:#}"))?;
        surface
            .set_bounds(Bounds {
                origin: Point {
                    x: DevicePixels((origin.0 * scale as f64).round() as i32),
                    y: DevicePixels((origin.1 * scale as f64).round() as i32),
                },
                size: Size {
                    width: DevicePixels(
                        ((size.0.max(0.0) * scale as f64).round() as i32).max(1),
                    ),
                    height: DevicePixels(
                        ((size.1.max(0.0) * scale as f64).round() as i32).max(1),
                    ),
                },
            })
            .map_err(|err| format!("native surface set_bounds: {err:#}"))?;
        set_wk_frame(&self.webview, size.0.max(0.0), size.1.max(0.0));
        Ok(())
    }

    fn set_page_geometry(&self, geometry: Option<PageGeometry>) -> Result<(), String> {
        let Some(page) = geometry else {
            return Ok(());
        };
        let js = format!(
            "window.__ffSetGeometry && window.__ffSetGeometry({:.3}, {:.3}, {:.3}, {:.4});",
            page.full_w, page.full_h, page.hidden_top, page.scale
        );
        self.webview
            .evaluate_script(&js)
            .map_err(|err| err.to_string())
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        set_wk_hidden(&self.webview, !visible);
        let surface = self
            .native
            .platform_surface()
            .map_err(|err| format!("native surface unavailable: {err:#}"))?;
        surface
            .set_visible(visible)
            .map_err(|err| format!("native surface set_visible: {err:#}"))?;
        Ok(())
    }

    fn focus_parent(&self) -> Result<(), String> {
        use objc::runtime::{BOOL, NO};
        use objc::{class, msg_send, sel, sel_impl};

        let container = self.container as *mut objc::runtime::Object;
        if container.is_null() {
            return Ok(());
        }
        let wk_ptr = wk_ptr(&self.webview);
        let window: *mut objc::runtime::Object = unsafe { msg_send![wk_ptr, window] };
        if window.is_null() {
            return Ok(());
        }
        let gpui = unsafe { ancestor_gpui_view(container) };
        if gpui.is_null() {
            return Ok(());
        }
        let responder: *mut objc::runtime::Object = unsafe { msg_send![window, firstResponder] };
        let owns_focus = if responder.is_null() || responder == window {
            true
        } else if responder == gpui {
            false
        } else {
            let is_view: BOOL = unsafe { msg_send![responder, isKindOfClass: class!(NSView)] };
            if is_view == NO {
                false
            } else {
                let inside_container: BOOL = unsafe { msg_send![responder, isDescendantOf: container] };
                let inside_wk: BOOL = unsafe { msg_send![responder, isDescendantOf: wk_ptr] };
                inside_container != NO || inside_wk != NO
            }
        };
        if owns_focus {
            unsafe {
                let _: BOOL = msg_send![window, makeFirstResponder: gpui];
            }
        }
        Ok(())
    }

    fn focus_webview(&self) -> Result<(), String> {
        self.webview.focus().map_err(|err| err.to_string())
    }

    fn load(&self, url: &str) -> Result<(), String> {
        self.webview.load_url(url).map_err(|err| err.to_string())
    }

    fn eval(&self, js: &str) -> Result<(), String> {
        self.webview
            .evaluate_script(js)
            .map_err(|err| err.to_string())
    }

    fn commit(&self) {}
}

impl Drop for Live {
    fn drop(&mut self) {
        use objc::{msg_send, sel, sel_impl};
        let wk_ptr = wk_ptr(&self.webview);
        let container = self.container as *mut objc::runtime::Object;
        let gpui = if container.is_null() {
            std::ptr::null_mut()
        } else {
            unsafe { ancestor_gpui_view(container) }
        };
        if !wk_ptr.is_null() && !gpui.is_null() {
            // SAFETY: 主线程、对象仍在作用域内；移除前先把 firstResponder 归还 GPUI。
            unsafe {
                crate::platform::give_up_focus_from_view(wk_ptr, gpui);
            }
        }
        if !wk_ptr.is_null() {
            unsafe {
                let _: () = msg_send![wk_ptr, removeFromSuperview];
            }
        }
        if let Ok(surface) = self.native.platform_surface() {
            let _ = surface.set_visible(false);
        }
        trace("macos webview destroyed");
    }
}

fn wk_ptr(webview: &wry::WebView) -> *mut objc::runtime::Object {
    let wk = webview.webview();
    (&*wk as *const _) as *mut objc::runtime::Object
}

unsafe fn ancestor_gpui_view(mut view: *mut objc::runtime::Object) -> *mut objc::runtime::Object {
    use objc::runtime::{BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    let gpui_class = class!(GPUIView);
    for _ in 0..32 {
        if view.is_null() {
            return std::ptr::null_mut();
        }
        let is_gpui: BOOL = unsafe { msg_send![view, isKindOfClass: gpui_class] };
        if is_gpui == YES {
            return view;
        }
        view = unsafe { msg_send![view, superview] };
    }
    std::ptr::null_mut()
}

/// 直接设置 WKWebView 在本机容器内的 frame（精确浮点点，不经过 wry 整数逻辑尺寸截断）。
fn set_wk_frame(webview: &wry::WebView, width: f64, height: f64) {
    use objc::{msg_send, sel, sel_impl};
    let wk = wk_ptr(webview);
    if wk.is_null() {
        return;
    }
    let frame = CgRect {
        origin: CgPoint { x: 0.0, y: 0.0 },
        size: CgSize {
            width: width.max(0.0),
            height: height.max(0.0),
        },
    };
    unsafe {
        let _: () = msg_send![wk, setFrame: frame];
    }
}

fn set_wk_hidden(webview: &wry::WebView, hidden: bool) {
    use objc::runtime::{NO, YES};
    use objc::{msg_send, sel, sel_impl};
    let wk = wk_ptr(webview);
    if wk.is_null() {
        return;
    }
    unsafe {
        let _: () = msg_send![wk, setHidden: if hidden { YES } else { NO }];
    }
}

fn wry_rect(size: (f64, f64)) -> wry::Rect {
    use wry::dpi::{LogicalPosition, LogicalSize, Position, Size};
    wry::Rect {
        position: Position::Logical(LogicalPosition::new(0.0_f64, 0.0_f64)),
        size: Size::Logical(LogicalSize::new(size.0.max(0.0), size.1.max(0.0))),
    }
}

fn user_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library").join("Application Support"))?;
    let dir = base
        .join(crate::edition::current().app_dir())
        .join("webview");
    verify_writable_dir(dir)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    _raw: raw_window_handle::RawWindowHandle,
    native_surface: Option<WindowCompositionSurface>,
    _native_input: Option<crate::platform::composition::NativeInputRouter>,
    mount: SnapshotMount,
    video_options: std::sync::Arc<std::sync::RwLock<super::video_player::VideoPlayerOptions>>,
    url: &str,
    origin: (f64, f64),
    size: (f64, f64),
    scale: f32,
    bg: (u8, u8, u8),
    links: async_channel::Sender<String>,
    ipc: async_channel::Sender<String>,
) -> Result<Live, String> {
    let Some(data_dir) = user_data_dir() else {
        return Err("无法创建 WebView 数据目录（用户数据目录不可写），已退回浏览器打开".to_string());
    };
    let Some(native) = native_surface else {
        return Err("窗口未启用 gpui-fast composition，无法挂载 WKWebView 原生表面".to_string());
    };
    let handle = native
        .platform_surface()
        .map_err(|err| format!("native surface unavailable: {err:#}"))?
        .platform_handle()
        .map_err(|err| format!("native surface handle: {err:#}"))?;
    let ns_view_raw = *handle
        .downcast::<usize>()
        .map_err(|_| "gpui-fast macOS native surface handle 不是 NSView 指针".to_string())?;
    let ns_view = NonNull::new(ns_view_raw as *mut c_void)
        .ok_or_else(|| "gpui-fast macOS native surface 返回空 NSView".to_string())?;
    let raw = RawWindowHandle::AppKit(AppKitWindowHandle::new(ns_view));
    let (webview, context) = build_wry_webview(
        raw,
        data_dir,
        mount,
        video_options,
        url,
        wry_rect(size),
        true,
        bg,
        links,
        ipc,
    )?;
    set_wk_frame(&webview, size.0.max(0.0), size.1.max(0.0));
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    // 初始 native bounds 与宿主可见几何同源。
    let surface = native
        .platform_surface()
        .map_err(|err| format!("native surface unavailable: {err:#}"))?;
    surface
        .set_bounds(Bounds {
            origin: Point {
                x: DevicePixels((origin.0 * scale as f64).round() as i32),
                y: DevicePixels((origin.1 * scale as f64).round() as i32),
            },
            size: Size {
                width: DevicePixels(((size.0.max(0.0) * scale as f64).round() as i32).max(1)),
                height: DevicePixels(((size.1.max(0.0) * scale as f64).round() as i32).max(1)),
            },
        })
        .map_err(|err| format!("native surface set_bounds: {err:#}"))?;
    trace(format!(
        "created composition webview url={url} rect={origin:?}/{size:?} scale={scale}"
    ));
    Ok(Live {
        webview,
        _context: context,
        native,
        container: ns_view_raw,
        scale: Cell::new(scale),
    })
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgRect {
    origin: CgPoint,
    size: CgSize,
}

unsafe impl objc::Encode for CgPoint {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
    }
}

unsafe impl objc::Encode for CgSize {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{CGSize=dd}") }
    }
}

unsafe impl objc::Encode for CgRect {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{CGRect={CGPoint=dd}{CGSize=dd}}") }
    }
}
