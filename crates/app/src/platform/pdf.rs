//! 跨平台 A4 PDF 输出通道。
//!
//! Windows 走 WebView2 无头 `PrintToPdf`（隐藏 Win32 宿主 + 独立 STA 线程），
//! macOS 走 WKWebView 原生 `NSPrintOperation`（隐藏离屏 NSWindow 宿主 + 页范围硬上限 +
//! 主线程 watchdog + 输出校验，详见 `pdf/macos.rs`），页面先等本地图片与字体就绪。
//! Linux/Wasm 返回明确人话提示。

use std::path::Path;

/// 当前平台是否已接通真实 PDF 输出。
pub(crate) fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 页面就绪握手结果（与渲染页内的 `window.__fullfoldPdfReady` 约定一致）。
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq, Eq)]
enum PdfReadyProbe {
    Pending,
    Ready,
    Failed(String),
}

#[cfg(any(target_os = "macos", test))]
fn classify_pdf_ready(raw: &str) -> PdfReadyProbe {
    if raw.contains("pdf-ready") {
        PdfReadyProbe::Ready
    } else if let Some(pos) = raw.find("pdf-error") {
        let detail = raw[pos + "pdf-error".len()..]
            .trim_matches('"')
            .trim_start_matches(':')
            .trim();
        PdfReadyProbe::Failed(if detail.is_empty() {
            "PDF 页面资源加载失败".to_string()
        } else {
            format!("PDF 页面资源加载失败：{detail}")
        })
    } else {
        PdfReadyProbe::Pending
    }
}

#[cfg(any(target_os = "macos", test))]
fn pdf_file_looks_valid(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let mut head = [0u8; 5];
    file.read_exact(&mut head).is_ok() && &head == b"%PDF-"
}

/// macOS 单次导出的硬安全上限：防止打印引擎异常分页时无限写盘或卡死主线程。
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_MAX_BYTES: usize = 64 * 1024 * 1024;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_MAX_PAGES: usize = 200;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_PAGE_MARGIN: usize = 3;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_PRINT_TIMEOUT_SECS: u64 = 25;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_WATCHDOG_INTERVAL_SECS: f64 = 0.1;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_HEIGHT_SAFETY_FACTOR: f64 = 1.08;
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_MIN_CONTENT_STREAM_BYTES: usize = 24;

/// 根据页面 CSS 高度估算打印页范围 `(first, last)`：估计值乘保守系数并加安全余量，
/// 超过硬页数上限直接拒绝，绝不让打印引擎按无限页范围展开。
#[cfg(any(target_os = "macos", test))]
pub(super) fn mac_pdf_page_range(
    document_height_css_px: f64,
    content_height_css_px: f64,
) -> Result<(usize, usize), String> {
    if !document_height_css_px.is_finite() || document_height_css_px <= 0.0 {
        return Err("无法测量 PDF 文档高度，已取消导出".to_string());
    }
    if !content_height_css_px.is_finite() || content_height_css_px <= 0.0 {
        return Err("PDF 页面内容区域尺寸无效，已取消导出".to_string());
    }
    let estimated = ((document_height_css_px * PDF_HEIGHT_SAFETY_FACTOR) / content_height_css_px)
        .ceil()
        .max(1.0) as usize;
    if estimated > PDF_MAX_PAGES {
        return Err(format!(
            "文档过长（预计 {estimated} 页），超过 A4 PDF 导出上限 {PDF_MAX_PAGES} 页"
        ));
    }
    let last = estimated
        .saturating_add(PDF_PAGE_MARGIN)
        .min(PDF_MAX_PAGES)
        .max(1);
    Ok((1, last))
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PdfWatchdogHit {
    Size,
    Timeout,
}

/// `NSNotFound`（`NSIntegerMax`）按无符号读取时的值。AppKit 在 `NSPrintOperation` 尚未运行/
/// 未初始化时可能用它在 `pageRange.length` 中表示“页范围未知”，不能当成页数上限。
#[cfg(any(target_os = "macos", test))]
pub(super) const PDF_NS_NOT_FOUND: u64 = i64::MAX as u64;

/// 运行前 `pageRange` 预检：只有同时不是 `0`、`NSNotFound`、负值强转或其它异常高位值，
/// 且确实是已知有效整数并超过上限时才拒绝。`NSNotFound`/`0` 等未知值直接放行，
/// 由 JS 页数估算、NSPrintInfo 的 `NSPrintLastPage`、watchdog 与运行后校验兜底。
#[cfg(any(target_os = "macos", test))]
pub(super) fn pdf_preflight_page_range_exceeds_limit(length: u64, max_pages: usize) -> bool {
    if length == 0 || length == PDF_NS_NOT_FOUND || length > PDF_NS_NOT_FOUND {
        return false;
    }
    length > max_pages as u64
}

/// 打印 watchdog 判定：文件大小先于耗时检查，任一越界即需取消打印。
#[cfg(any(target_os = "macos", test))]
pub(super) fn pdf_watchdog_hit(
    elapsed_ms: u128,
    file_bytes: u64,
    timeout_secs: u64,
    max_bytes: u64,
) -> Option<PdfWatchdogHit> {
    if file_bytes > max_bytes {
        Some(PdfWatchdogHit::Size)
    } else if elapsed_ms >= u128::from(timeout_secs.saturating_mul(1000)) {
        Some(PdfWatchdogHit::Timeout)
    } else {
        None
    }
}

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

/// 校验生成的 PDF 字节：文件头、大小上限、页数上限、至少一页且非全空白。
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
pub(crate) fn print_html_to_pdf(html: &str, dest: &Path) -> Result<(), String> {
    macos::print_html_to_pdf(html, dest)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn print_html_to_pdf(_html: &str, _dest: &Path) -> Result<(), String> {
    Err(crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string())
}


#[cfg(test)]
mod tests {
    use super::{
        classify_pdf_ready, mac_pdf_page_range, pdf_file_looks_valid,
        pdf_preflight_page_range_exceeds_limit, pdf_watchdog_hit, validate_pdf_bytes,
        PdfReadyProbe, PdfWatchdogHit, PDF_MAX_BYTES, PDF_MAX_PAGES, PDF_NS_NOT_FOUND,
        PDF_PAGE_MARGIN, PDF_PRINT_TIMEOUT_SECS, PDF_WATCHDOG_INTERVAL_SECS,
    };

    #[test]
    fn ready_probe_classifies_pending_ready_and_errors() {
        assert_eq!(classify_pdf_ready(""), PdfReadyProbe::Pending);
        assert_eq!(classify_pdf_ready("\"\""), PdfReadyProbe::Pending);
        assert_eq!(classify_pdf_ready("pdf-ready"), PdfReadyProbe::Ready);
        assert_eq!(classify_pdf_ready("\"pdf-ready\""), PdfReadyProbe::Ready);
        assert_eq!(
            classify_pdf_ready("\"pdf-error:image decode failed\""),
            PdfReadyProbe::Failed("PDF 页面资源加载失败：image decode failed".to_string())
        );
        assert_eq!(
            classify_pdf_ready("pdf-error"),
            PdfReadyProbe::Failed("PDF 页面资源加载失败".to_string())
        );
    }

    #[test]
    fn pdf_file_validation_requires_pdf_header() {
        let dir = tempfile::tempdir().expect("tempdir");
        let good = dir.path().join("good.pdf");
        std::fs::write(&good, b"%PDF-1.7\nbody").unwrap();
        assert!(pdf_file_looks_valid(&good));
        let bad = dir.path().join("bad.pdf");
        std::fs::write(&bad, b"not a pdf").unwrap();
        assert!(!pdf_file_looks_valid(&bad));
        let short = dir.path().join("short.pdf");
        std::fs::write(&short, b"%PDF").unwrap();
        assert!(!pdf_file_looks_valid(&short));
        assert!(!pdf_file_looks_valid(&dir.path().join("missing.pdf")));
    }

    #[test]
    fn mac_page_range_is_bounded_estimates_with_margin_and_rejects_huge_docs() {
        let content_h = 963.78;
        let (first, last) = mac_pdf_page_range(content_h * 2.2, content_h).unwrap();
        assert_eq!(first, 1);
        // 2.2 * 1.08 = 2.376 → 3 页估计，加安全余量 3 = 6 页上限。
        assert_eq!(last, 3 + PDF_PAGE_MARGIN);
        let (_, tiny_last) = mac_pdf_page_range(1.0, content_h).unwrap();
        assert_eq!(tiny_last, 1 + PDF_PAGE_MARGIN);
        // 估计页数越上限直接拒绝，不静默截断。
        let too_tall = content_h * PDF_MAX_PAGES as f64;
        let err = mac_pdf_page_range(too_tall, content_h).unwrap_err();
        assert!(err.contains(&PDF_MAX_PAGES.to_string()), "err={err}");
        assert!(mac_pdf_page_range(0.0, content_h).is_err());
        assert!(mac_pdf_page_range(f64::NAN, content_h).is_err());
        assert!(mac_pdf_page_range(content_h, 0.0).is_err());
        assert!(PDF_WATCHDOG_INTERVAL_SECS > 0.0 && PDF_WATCHDOG_INTERVAL_SECS <= 0.5);
    }

    #[test]
    fn preflight_page_range_treats_unknown_values_as_unknown_and_rejects_known_overflow() {
        // AppKit 未初始化/未运行时可能返回 NSNotFound、0 或异常高位值：一律视为未知、不拒绝。
        assert_eq!(PDF_NS_NOT_FOUND, 9_223_372_036_854_775_807);
        assert!(!pdf_preflight_page_range_exceeds_limit(0, PDF_MAX_PAGES));
        assert!(!pdf_preflight_page_range_exceeds_limit(
            PDF_NS_NOT_FOUND,
            PDF_MAX_PAGES
        ));
        assert!(!pdf_preflight_page_range_exceeds_limit(
            u64::MAX,
            PDF_MAX_PAGES
        ));
        assert!(!pdf_preflight_page_range_exceeds_limit(
            PDF_NS_NOT_FOUND + 1,
            PDF_MAX_PAGES
        ));
        // 已知有效页数在上限内不拒绝，超过上限（201+）才拒绝。
        assert!(!pdf_preflight_page_range_exceeds_limit(1, PDF_MAX_PAGES));
        assert!(!pdf_preflight_page_range_exceeds_limit(
            PDF_MAX_PAGES as u64,
            PDF_MAX_PAGES
        ));
        assert!(pdf_preflight_page_range_exceeds_limit(
            PDF_MAX_PAGES as u64 + 1,
            PDF_MAX_PAGES
        ));
        assert!(pdf_preflight_page_range_exceeds_limit(1000, PDF_MAX_PAGES));
        assert!(pdf_preflight_page_range_exceeds_limit(
            PDF_NS_NOT_FOUND - 1,
            PDF_MAX_PAGES
        ));
    }

    #[test]
    fn watchdog_hits_on_size_or_timeout_and_allows_boundary() {
        let max_bytes = 1024u64;
        let timeout = PDF_PRINT_TIMEOUT_SECS;
        let timeout_ms = u128::from(timeout.saturating_mul(1000));
        assert_eq!(pdf_watchdog_hit(0, 0, timeout, max_bytes), None);
        assert_eq!(
            pdf_watchdog_hit(timeout_ms - 1, max_bytes, timeout, max_bytes),
            None
        );
        assert_eq!(
            pdf_watchdog_hit(0, max_bytes + 1, timeout, max_bytes),
            Some(PdfWatchdogHit::Size)
        );
        assert_eq!(
            pdf_watchdog_hit(timeout_ms, 0, timeout, max_bytes),
            Some(PdfWatchdogHit::Timeout)
        );
        // 大小与耗时同时越界时优先报告大小。
        assert_eq!(
            pdf_watchdog_hit(timeout_ms, max_bytes + 1, timeout, max_bytes),
            Some(PdfWatchdogHit::Size)
        );
    }

    #[test]
    fn pdf_validation_rejects_blank_runaway_and_oversized_output() {
        let valid = b"%PDF-1.7\n/Type /Pages /Count 1\n/Type /Page\n/Font /F1\n/Length 128\n";
        assert_eq!(validate_pdf_bytes(valid, 1024, 10).unwrap(), 1);
        assert!(validate_pdf_bytes(b"not a pdf", 1024, 10).is_err());
        // 只有空白页且内容流极短（历史无限空白页事故形态）。
        let blank = b"%PDF-1.7\n/Type /Pages /Count 1\n/Type /Page\n/Length 11\n";
        let err = validate_pdf_bytes(blank, 1024, 10).unwrap_err();
        assert!(err.contains("空白页"), "err={err}");
        // 页数超限。
        let mut many = Vec::from(&b"%PDF-1.7\n"[..]);
        for _ in 0..11 {
            many.extend_from_slice(b"/Type /Page\n/Font\n/Length 128\n");
        }
        let err = validate_pdf_bytes(&many, 4096, 10).unwrap_err();
        assert!(err.contains("超过上限"), "err={err}");
        // 文件大小超限。
        let oversized = vec![b'x'; 2048];
        let err = validate_pdf_bytes(&oversized, 1024, 10).unwrap_err();
        assert!(err.contains("文件无效") || err.contains("大小上限"), "err={err}");
        let mut big_valid = Vec::from(&b"%PDF-1.7\n"[..]);
        big_valid.extend_from_slice(valid);
        assert!(big_valid.len() > 32);
        let err = validate_pdf_bytes(&big_valid, big_valid.len() - 1, 10).unwrap_err();
        assert!(err.contains("大小上限"), "err={err}");
        // typed_max 常量保持与校验上限一致。
        assert!(PDF_MAX_BYTES >= 32 * 1024 * 1024);
    }
}
