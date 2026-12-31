//! Windows WebView2 合成托管辅助：native bounds、页面几何脚本、响应构造与协议请求解析。

use std::ffi::c_void;
use std::path::PathBuf;

use gpui_kit::{Bounds, DevicePixels, Point, Size, WindowCompositionSurface};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{AddScriptToExecuteOnDocumentCreatedCompletedHandler, ExecuteScriptCompletedHandler};
use windows061::core::{HSTRING, Interface as _, PWSTR};
use windows061::Win32::Foundation::HWND;
use windows061::Win32::UI::Shell::SHCreateMemStream;

use super::protocol::{theme_backdrop_js, trace, verify_writable_dir};
use super::PageGeometry;

type IUnknown062 = windows::core::IUnknown;
type IUnknown061 = windows061::core::IUnknown;

pub(super) const EMBED_URL_PREFIX: &str = "http://fullfold.";
pub(super) const NATIVE_URL_PREFIX: &str = "fullfold://";


pub(super) fn push_page_geometry_to(webview: &ICoreWebView2, geometry: Option<PageGeometry>) {
    let Some(page) = geometry else {
        return;
    };
    let js = format!(
        "window.__ffSetGeometry && window.__ffSetGeometry({:.3}, {:.3}, {:.3}, {:.4});",
        page.full_w, page.full_h, page.hidden_top, page.scale
    );
    execute_script(webview, &js);
}

pub(super) fn execute_script(webview: &ICoreWebView2, js: &str) {
    let script = HSTRING::from(js);
    let handler = ExecuteScriptCompletedHandler::create(Box::new(|_hr, _result| Ok(())));
    unsafe {
        let _ = webview.ExecuteScript(&script, &handler);
    }
}

pub(super) fn add_init_script(webview: &ICoreWebView2, script: &str) -> windows061::core::Result<()> {
    let script = HSTRING::from(script);
    let handler =
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_hr, _id| Ok(())));
    unsafe { webview.AddScriptToExecuteOnDocumentCreated(&script, &handler) }
}

pub(super) fn webview_target_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix(NATIVE_URL_PREFIX) {
        format!("{EMBED_URL_PREFIX}{rest}")
    } else {
        url.to_string()
    }
}

pub(super) fn user_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let dir = base.join(crate::edition::current().app_dir()).join("webview2");
    verify_writable_dir(dir)
}

pub(super) fn set_native_bounds(
    native: &WindowCompositionSurface,
    origin: (f64, f64),
    size: (f64, f64),
    scale: f32,
    visible: bool,
) -> Result<(), String> {
    let surface = native
        .platform_surface()
        .map_err(|err| format!("native surface unavailable: {err:#}"))?;
    surface
        .set_visible(visible)
        .map_err(|err| format!("native surface set_visible: {err:#}"))?;
    if !visible {
        return surface
            .commit()
            .map_err(|err| format!("native surface commit: {err:#}"));
    }
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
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
    surface
        .commit()
        .map_err(|err| format!("native surface commit: {err:#}"))
}

pub(super) fn clone_visual_to_061(visual062: &IUnknown062) -> IUnknown061 {
    let cloned = visual062.clone();
    let raw = windows::core::Interface::as_raw(&cloned) as *mut c_void;
    let converted = unsafe { IUnknown061::from_raw(raw) };
    std::mem::forget(cloned);
    converted
}

pub(super) fn build_filtered_request(
    webview_request: &ICoreWebView2WebResourceRequest,
    uri: &str,
) -> Result<wry::http::Request<Vec<u8>>, String> {
    use std::fmt::Write as _;
    let mut method_raw = PWSTR::null();
    unsafe {
        webview_request
            .Method(&mut method_raw)
            .map_err(|err| format!("request method: {err}"))?;
    }
    let method = webview2_com::take_pwstr(method_raw);
    let mut builder = wry::http::Request::builder()
        .method(method.as_str())
        .uri(uri);
    let headers = unsafe {
        webview_request
            .Headers()
            .and_then(|headers| headers.GetIterator())
            .map_err(|err| format!("request headers: {err}"))?
    };
    let mut has_current = windows061::core::BOOL(0);
    unsafe {
        headers
            .HasCurrentHeader(&mut has_current)
            .map_err(|err| format!("headers iterate: {err}"))?;
    }
    while has_current.as_bool() {
        let mut key_raw = PWSTR::null();
        let mut value_raw = PWSTR::null();
        unsafe {
            headers
                .GetCurrentHeader(&mut key_raw, &mut value_raw)
                .map_err(|err| format!("headers read: {err}"))?;
        }
        let key = webview2_com::take_pwstr(key_raw);
        let value = webview2_com::take_pwstr(value_raw);
        builder = builder.header(key, value);
        unsafe {
            headers
                .MoveNext(&mut has_current)
                .map_err(|err| format!("headers next: {err}"))?;
        }
    }
    let mut body = Vec::new();
    if let Ok(content) = unsafe { webview_request.Content() } {
        let mut buffer = [0u8; 4096];
        loop {
            let mut read = 0u32;
            let result = unsafe {
                content.Read(
                    buffer.as_mut_ptr() as *mut c_void,
                    buffer.len() as u32,
                    Some(&mut read),
                )
            };
            if result.is_err() || read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > 8 * 1024 * 1024 {
                break;
            }
        }
    }
    builder
        .body(body)
        .map_err(|err| format!("request build: {err}"))
}

pub(super) fn build_web_resource_response(
    environment: &ICoreWebView2Environment,
    response: wry::http::Response<std::borrow::Cow<'static, [u8]>>,
) -> windows061::core::Result<ICoreWebView2WebResourceResponse> {
    use std::fmt::Write as _;
    let status = response.status();
    let reason = HSTRING::from(status.canonical_reason().unwrap_or("OK"));
    let mut headers = String::new();
    for (name, value) in response.headers() {
        if let Ok(value) = value.to_str() {
            let _ = writeln!(headers, "{name}: {value}");
        }
    }
    let headers = HSTRING::from(headers);
    let content = response.body();
    let stream = if content.is_empty() {
        None
    } else {
        unsafe { SHCreateMemStream(Some(content.as_ref())) }
    };
    unsafe {
        environment.CreateWebResourceResponse(
            stream.as_ref(),
            status.as_u16() as i32,
            &reason,
            &headers,
        )
    }
}
