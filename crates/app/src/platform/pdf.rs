//! 跨平台 A4 PDF 输出通道。
//!
//! Windows 走 WebView2 无头 `PrintToPdf`（隐藏 Win32 宿主 + 独立 STA 线程，保持原实现不动）；
//! macOS 走原生 CoreGraphics PDF context + CoreText 直接排版绘制（后台线程同步完成，
//! 不依赖 WebKit 打印/主线程/隐藏窗口，详见 `pdf/macos.rs`）。
//! Linux/Wasm 返回明确人话提示。

use std::path::Path;

/// 当前平台是否已接通真实 PDF 输出。
pub(crate) fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 单次导出的硬安全上限。
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_MAX_BYTES: usize = 64 * 1024 * 1024;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_MAX_PAGES: usize = 200;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_MIN_CONTENT_STREAM_BYTES: usize = 24;

#[cfg(any(target_os = "macos", test))]
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// 统计 PDF 页面对象（排除 `/Type /Pages`），用于页数上限与非空校验。
#[cfg(any(target_os = "macos", test))]
fn count_pdf_pages(bytes: &[u8]) -> usize {
    let needle = b"/Type";
    let mut count = 0usize;
    let mut from = 0usize;
    while let Some(rel) = find_subslice(&bytes[from..], needle) {
        let mut j = from + rel + needle.len();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes[j..].starts_with(b"/Page") {
            let after = j + b"/Page".len();
            if after >= bytes.len() || !bytes[after].is_ascii_alphanumeric() {
                count += 1;
            }
        }
        from += rel + needle.len();
    }
    count
}

#[cfg(any(target_os = "macos", test))]
fn max_pdf_stream_length(bytes: &[u8]) -> usize {
    let needle = b"/Length";
    let mut max_len = 0usize;
    let mut from = 0usize;
    while let Some(rel) = find_subslice(&bytes[from..], needle) {
        let start = from + rel;
        let mut j = start + needle.len();
        if j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
            from = j;
            continue;
        }
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut value = 0usize;
        let mut saw_digit = false;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            saw_digit = true;
            value = value.saturating_mul(10).saturating_add((bytes[j] - b'0') as usize);
            j += 1;
        }
        if saw_digit {
            max_len = max_len.max(value);
        }
        from = j.max(start + needle.len());
    }
    max_len
}

#[cfg(any(target_os = "macos", test))]
fn pdf_has_meaningful_content(bytes: &[u8]) -> bool {
    let max_len = max_pdf_stream_length(bytes);
    let has_resource = find_subslice(bytes, b"/Font").is_some()
        || find_subslice(bytes, b"/Subtype /Image").is_some()
        || find_subslice(bytes, b"/Subtype/Image").is_some()
        || find_subslice(bytes, b"/XObject").is_some();
    (has_resource && max_len >= PDF_MIN_CONTENT_STREAM_BYTES)
        || max_len >= PDF_MIN_CONTENT_STREAM_BYTES * 3
}

/// 提取所有 `/MediaBox [...]` 数值，校验为 A4 竖版（允许 2pt 误差）。
#[cfg(any(target_os = "macos", test))]
fn pdf_has_a4_media_box(bytes: &[u8]) -> bool {
    let needle = b"/MediaBox";
    let mut from = 0usize;
    let mut found = 0usize;
    let mut all_a4 = true;
    while let Some(rel) = find_subslice(&bytes[from..], needle) {
        let mut j = from + rel + needle.len();
        from = j;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() || bytes[j] != b'[' {
            continue;
        }
        j += 1;
        let mut nums = [0.0f64; 4];
        let mut n = 0usize;
        while j < bytes.len() && n < 4 {
            while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b',') {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] == b']' {
                break;
            }
            let start = j;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && bytes[j] != b']'
                && bytes[j] != b','
            {
                j += 1;
            }
            let token = std::str::from_utf8(&bytes[start..j]).unwrap_or("");
            if let Ok(v) = token.parse::<f64>() {
                nums[n] = v;
                n += 1;
            } else {
                n = 0;
                break;
            }
        }
        if n == 4 {
            found += 1;
            let w = (nums[2] - nums[0]).abs();
            let h = (nums[3] - nums[1]).abs();
            if (w - 595.28).abs() > 2.0 || (h - 841.89).abs() > 2.0 {
                all_a4 = false;
            }
        }
    }
    found > 0 && all_a4
}

/// 校验生成的 PDF 字节：文件头、大小上限、页数上限、A4 竖版、至少一页且非全空白。
#[cfg(any(target_os = "macos", test))]
pub(super) fn validate_pdf_bytes(
    bytes: &[u8],
    max_bytes: usize,
    max_pages: usize,
) -> Result<usize, String> {
    if bytes.len() < 5 || &bytes[..5] != b"%PDF-" {
        return Err("生成的 PDF 文件无效".to_string());
    }
    if bytes.len() > max_bytes {
        return Err(format!(
            "PDF 输出超过大小上限（{} MB），已取消导出",
            max_bytes / (1024 * 1024)
        ));
    }
    let pages = count_pdf_pages(bytes);
    if pages == 0 {
        return Err("生成的 PDF 没有有效页面".to_string());
    }
    if pages > max_pages {
        return Err(format!(
            "PDF 页数 {pages} 超过上限 {max_pages}，已拒绝发布"
        ));
    }
    if !pdf_has_meaningful_content(bytes) {
        return Err("生成的 PDF 内容为空（全部为空白页），已取消导出".to_string());
    }
    if !pdf_has_a4_media_box(bytes) {
        return Err("生成的 PDF 页面尺寸不是 A4 竖版（595.28×841.89pt）".to_string());
    }
    Ok(pages)
}

/// 落盘后校验 PDF 文件；失败时由调用方删除临时文件且不发布。
#[cfg(any(target_os = "macos", test))]
pub(super) fn validate_pdf_file(path: &Path) -> Result<usize, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("读取生成的 PDF 失败：{e}"))?;
    if meta.len() > PDF_MAX_BYTES as u64 {
        return Err(format!(
            "PDF 输出超过大小上限（{} MB），已取消导出",
            PDF_MAX_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("读取生成的 PDF 失败：{e}"))?;
    validate_pdf_bytes(&bytes, PDF_MAX_BYTES, PDF_MAX_PAGES)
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
mod macos;

#[cfg(target_os = "macos")]
pub(crate) fn render_document_to_pdf(
    doc: &crate::pdf_export::PdfDocument<'_>,
    images: &std::collections::HashMap<String, crate::pdf_export::PdfImageAsset>,
    dest: &Path,
) -> Result<(), String> {
    macos::render_document_to_pdf(doc, images, dest)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn print_html_to_pdf(_html: &str, _dest: &Path) -> Result<(), String> {
    Err(crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string())
}

#[cfg(test)]
mod tests {
    use super::{validate_pdf_bytes, PDF_MAX_BYTES};

    const A4: &[u8] = b"/MediaBox [0 0 595.28 841.89]\n";

    fn valid_pdf(body: &[u8]) -> Vec<u8> {
        let mut out = Vec::from(&b"%PDF-1.7\n"[..]);
        out.extend_from_slice(A4);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn pdf_validation_checks_a4_header_size_pages_and_content() {
        let valid = valid_pdf(b"/Type /Pages /Count 1\n/Type /Page\n/Font /F1\n/Length 128\n");
        assert_eq!(validate_pdf_bytes(&valid, 2048, 10).unwrap(), 1);
        assert!(validate_pdf_bytes(b"not a pdf", 2048, 10).is_err());
        let blank = valid_pdf(b"/Type /Pages /Count 1\n/Type /Page\n/Length 11\n");
        let err = validate_pdf_bytes(&blank, 2048, 10).unwrap_err();
        assert!(err.contains("空白页"), "err={err}");
        let mut many = Vec::from(&b"%PDF-1.7\n"[..]);
        many.extend_from_slice(A4);
        for _ in 0..11 {
            many.extend_from_slice(b"/Type /Page\n/Font\n/Length 128\n");
        }
        let err = validate_pdf_bytes(&many, 4096, 10).unwrap_err();
        assert!(err.contains("超过上限"), "err={err}");
        let mut letter = Vec::from(&b"%PDF-1.7\n/MediaBox [0 0 612 792]\n"[..]);
        letter.extend_from_slice(b"/Type /Page\n/Font\n/Length 128\n");
        let err = validate_pdf_bytes(&letter, 2048, 10).unwrap_err();
        assert!(err.contains("A4"), "err={err}");
        let mut no_box = Vec::from(&b"%PDF-1.7\n"[..]);
        no_box.extend_from_slice(b"/Type /Page\n/Font\n/Length 128\n");
        assert!(validate_pdf_bytes(&no_box, 2048, 10).is_err());
        let mut big = valid.clone();
        big.resize(valid.len() + 100, b' ');
        let err = validate_pdf_bytes(&big, valid.len() + 10, 10).unwrap_err();
        assert!(err.contains("大小上限"), "err={err}");
        assert!(PDF_MAX_BYTES >= 32 * 1024 * 1024);
    }
}
