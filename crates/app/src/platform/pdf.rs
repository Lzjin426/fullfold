//! 跨平台 A4 PDF 输出通道。
//!
//! Windows 走 WebView2 无头 `PrintToPdf`（隐藏 Win32 宿主 + 独立 STA 线程），
//! 页面内先等待全部本地图片与字体就绪，再按 A4 尺寸与页边距打印。
//! macOS 侧按现有 WKWebView 能力预留，尚未接入；Linux/Wasm 返回明确人话提示。

use std::path::Path;

/// 当前平台是否已接通真实 PDF 输出。预留平台仍可给出明确失败提示。
pub(crate) fn supported() -> bool {
    cfg!(target_os = "windows")
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT, ICoreWebView2_7, ICoreWebView2Environment6,
    };
    use webview2_com::{PrintToPdfCompletedHandler, pwstr_from_str};
    use windows::core::{PCWSTR as WinPCWSTR, w};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE,
        PeekMessageW, RegisterClassW, TranslateMessage, UnregisterClassW, WINDOW_EX_STYLE,
        WNDCLASSW, WS_POPUP,
    };
    use windows_core::Interface;

    unsafe extern "system" fn hidden_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    struct HiddenWindow {
        hwnd: HWND,
        class_name: Vec<u16>,
        instance: HINSTANCE,
    }

    impl HiddenWindow {
        fn create() -> Result<Self, String> {
            let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
                .map(|m| HINSTANCE(m.0))
                .map_err(|e| format!("获取模块句柄失败：{e}"))?;
            let pid = std::process::id();
            let class_name: Vec<u16> = format!("FullfoldPdfHidden-{pid}")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(hidden_wnd_proc),
                hInstance: instance,
                lpszClassName: WinPCWSTR::from_raw(class_name.as_ptr()),
                ..Default::default()
            };
            unsafe { RegisterClassW(&wc) };
            let title = w!("Fullfold PDF Export");
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    WinPCWSTR::from_raw(class_name.as_ptr()),
                    title,
                    WS_POPUP,
                    -32000,
                    -32000,
                    1024,
                    1400,
                    None,
                    None,
                    Some(instance),
                    None,
                )
            }
            .map_err(|e| format!("创建 PDF 打印宿主窗口失败：{e}"))?;
            Ok(Self {
                hwnd,
                class_name,
                instance,
            })
        }
    }

    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
                let _ = UnregisterClassW(WinPCWSTR::from_raw(self.class_name.as_ptr()), Some(self.instance));
            }
        }
    }

    struct RawWindow(isize);

    impl raw_window_handle::HasWindowHandle for RawWindow {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            let Some(hwnd) = std::num::NonZeroIsize::new(self.0) else {
                return Err(raw_window_handle::HandleError::Unavailable);
            };
            let raw = raw_window_handle::RawWindowHandle::Win32(
                raw_window_handle::Win32WindowHandle::new(hwnd),
            );
            Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
        }
    }

    fn file_url(path: &Path) -> String {
        let raw = path.to_string_lossy().replace('\\', "/");
        let raw = raw.trim_start_matches('/');
        let mut out = String::from("file:///");
        for b in raw.as_bytes() {
            let c = *b;
            if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~' | b'/' | b':') {
                out.push(c as char);
            } else {
                out.push_str(&format!("%{c:02X}"));
            }
        }
        out
    }

    fn pump_messages() {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn eval_string(webview: &wry::WebView, js: &str) -> Result<String, String> {
        let (tx, rx) = async_channel::bounded::<String>(1);
        webview
            .evaluate_script_with_callback(js, move |value| {
                let _ = tx.try_send(value);
            })
            .map_err(|e| format!("查询 PDF 页面就绪状态失败：{e}"))?;
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if let Ok(value) = rx.try_recv() {
                return Ok(value);
            }
            if Instant::now() >= deadline {
                return Err("查询 PDF 页面就绪状态超时".to_string());
            }
            pump_messages();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_page_ready(webview: &wry::WebView) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            match eval_string(webview, "String(window.__fullfoldPdfReady || '')") {
                Ok(value) => {
                    if value.contains("pdf-ready") {
                        return Ok(());
                    }
                    if value.contains("pdf-error") {
                        return Err(format!("PDF 页面资源加载失败：{value}"));
                    }
                }
                Err(_) => {}
            }
            if Instant::now() >= deadline {
                return Err("等待本地图片与字体加载超时，已取消生成 PDF".to_string());
            }
            pump_messages();
            std::thread::sleep(Duration::from_millis(80));
        }
    }

    fn print_ready_webview(
        webview: &wry::WebView,
        dest: &Path,
    ) -> Result<(), String> {
        use wry::WebViewExtWindows;
        let core = webview.webview();
        let env = webview.environment();
        let core7: ICoreWebView2_7 = core
            .cast()
            .map_err(|e| format!("当前 WebView2 Runtime 版本过旧，不支持 PrintToPdf：{e}"))?;
        let env6: ICoreWebView2Environment6 = env
            .cast()
            .map_err(|e| format!("当前 WebView2 Runtime 无法创建打印设置：{e}"))?;
        let settings = unsafe { env6.CreatePrintSettings() }
            .map_err(|e| format!("创建 WebView2 打印设置失败：{e}"))?;
        // A4 竖版；页边距与页脚由页面 CSS @page 控制，这里把原生页边距归零。
        const A4_W_IN: f64 = 210.0 / 25.4;
        const A4_H_IN: f64 = 297.0 / 25.4;
        unsafe {
            settings
                .SetOrientation(COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT)
                .map_err(|e| format!("设置 PDF 方向失败：{e}"))?;
            settings
                .SetPageWidth(A4_W_IN)
                .map_err(|e| format!("设置 A4 页宽失败：{e}"))?;
            settings
                .SetPageHeight(A4_H_IN)
                .map_err(|e| format!("设置 A4 页高失败：{e}"))?;
            settings
                .SetMarginTop(0.0)
                .map_err(|e| format!("设置 PDF 页边距失败：{e}"))?;
            settings
                .SetMarginBottom(0.0)
                .map_err(|e| format!("设置 PDF 页边距失败：{e}"))?;
            settings
                .SetMarginLeft(0.0)
                .map_err(|e| format!("设置 PDF 页边距失败：{e}"))?;
            settings
                .SetMarginRight(0.0)
                .map_err(|e| format!("设置 PDF 页边距失败：{e}"))?;
            settings
                .SetScaleFactor(1.0)
                .map_err(|e| format!("设置 PDF 缩放失败：{e}"))?;
            settings
                .SetShouldPrintBackgrounds(true)
                .map_err(|e| format!("设置 PDF 背景打印失败：{e}"))?;
            settings
                .SetShouldPrintSelectionOnly(false)
                .map_err(|e| format!("设置 PDF 打印范围失败：{e}"))?;
            settings
                .SetShouldPrintHeaderAndFooter(false)
                .map_err(|e| format!("关闭原生页眉页脚失败：{e}"))?;
        }
        let path_wide = pwstr_from_str(&dest.to_string_lossy());
        let dest_string = dest.to_string_lossy().to_string();
        let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::new(RefCell::new(None));
        let outcome_cb = outcome.clone();
        let print_res = PrintToPdfCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                unsafe {
                    core7.PrintToPdf(
                        windows_core::PCWSTR::from_raw(path_wide.0),
                        &settings,
                        &handler,
                    )
                }
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |res, success| {
                let value = match res {
                    Err(e) => Err(format!("PrintToPdf 调用失败：{e}")),
                    Ok(()) if !success => Err("WebView2 未能生成 PDF（PrintToPdf 返回失败）".to_string()),
                    Ok(()) => {
                        let ok = std::fs::metadata(&dest_string)
                            .map(|m| m.len() >= 5)
                            .unwrap_or(false);
                        if ok {
                            Ok(())
                        } else {
                            Err("打印完成后未找到有效的 PDF 文件".to_string())
                        }
                    }
                };
                *outcome_cb.borrow_mut() = Some(value);
                Ok(())
            }),
        );
        if let Err(e) = print_res {
            return Err(format!("PrintToPdf 未能启动：{e}"));
        }
        outcome
            .borrow_mut()
            .take()
            .unwrap_or_else(|| Err("PrintToPdf 未返回结果".to_string()))
    }

    fn print_inner(html: &str, dest: &Path) -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!(
            "fullfold-pdf-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&base)
            .map_err(|e| format!("创建 PDF 临时目录失败：{e}"))?;
        let html_path = base.join("document.html");
        let result = (|| -> Result<(), String> {
            std::fs::write(&html_path, html.as_bytes())
                .map_err(|e| format!("写入 PDF 临时页面失败：{e}"))?;
            let window = HiddenWindow::create()?;
            let raw_window = RawWindow(window.hwnd.0 as isize);
            let data_dir = base.join("webview2");
            let mut context = wry::WebContext::new(Some(data_dir));
            let url = file_url(&html_path);
            let bounds = wry::Rect {
                position: wry::dpi::Position::Physical(wry::dpi::PhysicalPosition::new(0, 0)),
                size: wry::dpi::Size::Physical(wry::dpi::PhysicalSize::new(1024, 1400)),
            };
            let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                .with_url(url)
                .with_bounds(bounds)
                .with_visible(true)
                .with_background_color((255, 255, 255, 255))
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny);
            let webview = builder
                .build_as_child(&raw_window)
                .map_err(|e| format!("创建 WebView2 打印页面失败（可能缺少 WebView2 Runtime）：{e}"))?;
            wait_page_ready(&webview)?;
            print_ready_webview(&webview, dest)?;
            drop(webview);
            drop(context);
            drop(window);
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&base);
        result
    }

    pub(super) fn print_html_to_pdf(html: &str, dest: &Path) -> Result<(), String> {
        print_inner(html, dest)
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn print_html_to_pdf(html: &str, dest: &Path) -> Result<(), String> {
    windows_impl::print_html_to_pdf(html, dest)
}

#[cfg(target_os = "macos")]
pub(crate) fn print_html_to_pdf(_html: &str, _dest: &Path) -> Result<(), String> {
    // 预留：后续复用现有 WKWebView 能力（createPDFWithConfiguration / NSPrintOperation）
    // 在本机验证后接入；当前明确提示而不是静默失败。
    Err(crate::i18n::t("macOS 版 A4 PDF 导出尚未接入，将在后续版本提供").to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn print_html_to_pdf(_html: &str, _dest: &Path) -> Result<(), String> {
    Err(crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string())
}

