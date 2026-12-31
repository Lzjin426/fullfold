//! 跨平台 A4 PDF 输出通道。
//!
//! Windows 走 WebView2 无头 `PrintToPdf`（隐藏 Win32 宿主 + 独立 STA 线程，保持原实现不动）；
//! macOS 走原生 CoreGraphics + CoreText 渲染，并在写入阶段限制 64MB，使用 CGPDFDocument 解析校验。
//! Linux/Wasm 返回明确人话提示。

use std::path::Path;
use std::time::{Duration, Instant};

/// 单次导出的硬安全上限（与原生排版共享）。
pub(crate) const PDF_EXPORT_TIMEOUT_SECS: u64 = 25;
#[cfg(any(target_os = "macos", test))]
pub(crate) const PDF_MAX_BYTES: usize = 64 * 1024 * 1024;
#[cfg(any(target_os = "macos", test))]
pub(crate) const PDF_MAX_PAGES: usize = 200;
/// 图片采集前的 48MB 累计预算（64MB 输出上限的 3/4）与单图硬上限；仅 macOS 采集路径启用，Windows 不改既有能力。
pub(crate) const PDF_IMAGE_PREBUDGET_BYTES: usize = 48 * 1024 * 1024;
pub(crate) const PDF_SINGLE_IMAGE_MAX_BYTES: usize = 32 * 1024 * 1024;

/// 读取文件前的图片字节预算：只查 metadata，不读取内容。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ImageBudget {
    pub used: usize,
    pub total: usize,
    pub per_file: usize,
}

impl ImageBudget {
    pub(crate) fn new(total: usize, per_file: usize) -> Self {
        Self {
            used: 0,
            total,
            per_file,
        }
    }

    pub(crate) fn check_len(&self, len: u64) -> Result<(), String> {
        if len == 0 {
            return Ok(());
        }
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        if len > self.per_file {
            return Err(format!(
                "PDF 单张图片超过大小上限（{} MB），已取消导出",
                self.per_file / (1024 * 1024)
            ));
        }
        if self.used.saturating_add(len) > self.total {
            return Err(format!(
                "PDF 图片素材总大小超过上限（{} MB），已取消导出",
                self.total / (1024 * 1024)
            ));
        }
        Ok(())
    }

    /// 仅用 metadata 判定，不读取/编码文件；超限时在打开文件前拒绝。
    pub(crate) fn check_file(&self, path: &Path) -> Result<u64, String> {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("读取 PDF 图片信息失败：{e}"))?;
        if !meta.is_file() {
            return Ok(0);
        }
        self.check_len(meta.len())?;
        Ok(meta.len())
    }

    pub(crate) fn commit(&mut self, len: usize) {
        self.used = self.used.saturating_add(len);
    }
}

/// 所有 PDF 生成/排版循环的统一截止时间检查。
pub(crate) fn check_pdf_elapsed(started: Instant) -> Result<(), String> {
    if started.elapsed() > Duration::from_secs(PDF_EXPORT_TIMEOUT_SECS) {
        Err(format!(
            "A4 PDF 导出超时（超过 {PDF_EXPORT_TIMEOUT_SECS} 秒），已取消"
        ))
    } else {
        Ok(())
    }
}

/// 当前平台是否已接通真实 PDF 输出。
pub(crate) fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 解析前快速检查：只认文件头与大小，不做对象布局假设；页数/A4/内容由平台解析器校验。
#[cfg(any(target_os = "macos", test))]
pub(super) fn validate_pdf_preflight(
    header: &[u8],
    size_bytes: usize,
    max_bytes: usize,
) -> Result<(), String> {
    if header.len() < 5 || &header[..5] != b"%PDF-" {
        return Err("生成的 PDF 文件无效".to_string());
    }
    if size_bytes > max_bytes {
        return Err(format!(
            "PDF 输出超过大小上限（{} MB），已取消导出",
            max_bytes / (1024 * 1024)
        ));
    }
    Ok(())
}

/// 平台解析器读出的真实页数/页面框/加密/内容流结果校验（纯逻辑，可在 Windows 单测）。
#[cfg(any(target_os = "macos", test))]
pub(super) fn validate_parsed_pdf(
    pages: usize,
    all_a4: bool,
    encrypted: bool,
    has_content: bool,
    size_bytes: usize,
    max_bytes: usize,
    max_pages: usize,
) -> Result<usize, String> {
    if size_bytes > max_bytes {
        return Err(format!(
            "PDF 输出超过大小上限（{} MB），已取消导出",
            max_bytes / (1024 * 1024)
        ));
    }
    if encrypted {
        return Err("生成的 PDF 已加密，无法校验".to_string());
    }
    if pages == 0 {
        return Err("生成的 PDF 没有有效页面".to_string());
    }
    if pages > max_pages {
        return Err(format!(
            "PDF 页数 {pages} 超过上限 {max_pages}，已拒绝发布"
        ));
    }
    if !has_content {
        return Err("生成的 PDF 内容为空（全部为空白页），已取消导出".to_string());
    }
    if !all_a4 {
        return Err("生成的 PDF 页面尺寸不是 A4 竖版（595.28×841.89pt）".to_string());
    }
    Ok(pages)
}

/// 校验 A4 页面框（纯逻辑，允许 ±2pt）。
#[cfg(any(target_os = "macos", test))]
pub(super) fn pdf_box_is_a4(width: f64, height: f64) -> bool {
    (width.abs() - 595.28).abs() <= 2.0 && (height.abs() - 841.89).abs() <= 2.0
}

/// 落盘后 Mac 真实解析校验：文件头/大小预检 + CGPDFDocument 页数与每页 MediaBox + 内容流存在。
/// 不依赖未压缩明文对象布局（兼容对象流、间接 /Length、间接 /MediaBox）。
#[cfg(target_os = "macos")]
pub(super) fn validate_pdf_file(path: &Path) -> Result<usize, String> {
    use std::io::Read;
    use std::ptr::NonNull;

    use objc2_core_foundation::CFURL;
    use objc2_core_graphics::{
        CGPDFArray, CGPDFBox, CGPDFDictionary, CGPDFDocument, CGPDFPage, CGPDFStream,
        CGPDFStreamRef,
    };

    let meta = std::fs::metadata(path).map_err(|e| format!("读取生成的 PDF 失败：{e}"))?;
    let size_bytes = meta.len() as usize;
    let mut file = std::fs::File::open(path).map_err(|e| format!("读取生成的 PDF 失败：{e}"))?;
    let mut header = [0u8; 8];
    let n = file
        .read(&mut header)
        .map_err(|e| format!("读取生成的 PDF 失败：{e}"))?;
    validate_pdf_preflight(&header[..n], size_bytes, PDF_MAX_BYTES)?;
    drop(file);

    let url = CFURL::from_file_path(path)
        .ok_or_else(|| "生成的 PDF 文件路径无法解析".to_string())?;
    let doc = CGPDFDocument::with_url(Some(&url))
        .ok_or_else(|| "生成的 PDF 无法解析（文件损坏或不是 PDF）".to_string())?;
    let encrypted = CGPDFDocument::is_encrypted(Some(&doc));
    let pages = CGPDFDocument::number_of_pages(Some(&doc));
    if encrypted || pages == 0 || pages > PDF_MAX_PAGES {
        return validate_parsed_pdf(pages, true, encrypted, true, size_bytes, PDF_MAX_BYTES, PDF_MAX_PAGES);
    }
    let mut all_a4 = true;
    let mut all_pages_have_content = true;
    for page_no in 1..=pages {
        let Some(page) = CGPDFDocument::page(Some(&doc), page_no) else {
            return Err("生成的 PDF 页面读取失败".to_string());
        };
        let rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::MediaBox);
        if !pdf_box_is_a4(rect.size.width, rect.size.height) {
            all_a4 = false;
        }
        let dict = CGPDFPage::dictionary(Some(&page));
        let mut page_has_content = false;
        if !dict.is_null() {
            let key = unsafe {
                NonNull::new_unchecked(c"Contents".as_ptr().cast_mut())
            };
            let stream_has_data = |stream: CGPDFStreamRef| -> bool {
                !stream.is_null()
                    && unsafe { CGPDFStream::data(stream, std::ptr::null_mut()) }
                        .is_some_and(|data| data.length() > 0)
            };
            let mut stream: CGPDFStreamRef = std::ptr::null_mut();
            if unsafe { CGPDFDictionary::stream(dict, key, &mut stream) } && stream_has_data(stream) {
                page_has_content = true;
            } else {
                let mut array = std::ptr::null_mut();
                if unsafe { CGPDFDictionary::array(dict, key, &mut array) } && !array.is_null() {
                    let count = unsafe { CGPDFArray::count(array) };
                    for idx in 0..count {
                        let mut item: CGPDFStreamRef = std::ptr::null_mut();
                        if unsafe { CGPDFArray::stream(array, idx, &mut item) }
                            && stream_has_data(item)
                        {
                            page_has_content = true;
                            break;
                        }
                    }
                }
            }
        }
        if !page_has_content {
            all_pages_have_content = false;
        }
    }
    validate_parsed_pdf(
        pages,
        all_a4,
        encrypted,
        all_pages_have_content,
        size_bytes,
        PDF_MAX_BYTES,
        PDF_MAX_PAGES,
    )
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
    started: Instant,
) -> Result<(), String> {
    macos::render_document_to_pdf(doc, images, dest, started)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn print_html_to_pdf(_html: &str, _dest: &Path) -> Result<(), String> {
    Err(crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        pdf_box_is_a4, validate_parsed_pdf, validate_pdf_preflight, ImageBudget, PDF_MAX_BYTES,
        PDF_MAX_PAGES, PDF_IMAGE_PREBUDGET_BYTES, PDF_SINGLE_IMAGE_MAX_BYTES,
    };

    #[test]
    fn parsed_pdf_validation_checks_a4_pages_content_encryption_and_size() {
        assert_eq!(
            validate_parsed_pdf(3, true, false, true, 120_000, PDF_MAX_BYTES, PDF_MAX_PAGES)
                .unwrap(),
            3
        );
        let err = validate_parsed_pdf(0, true, false, true, 100, 2048, 10).unwrap_err();
        assert!(err.contains("有效页面"), "err={err}");
        let err = validate_parsed_pdf(11, true, false, true, 100, 4096, 10).unwrap_err();
        assert!(err.contains("超过上限"), "err={err}");
        let err = validate_parsed_pdf(1, true, false, true, 100, 2048, 10);
        assert!(err.is_ok());
        let err = validate_parsed_pdf(1, true, false, false, 100, 2048, 10).unwrap_err();
        assert!(err.contains("空白页"), "err={err}");
        let err = validate_parsed_pdf(1, false, false, true, 100, 2048, 10).unwrap_err();
        assert!(err.contains("A4"), "err={err}");
        let err = validate_parsed_pdf(1, true, true, true, 100, 2048, 10).unwrap_err();
        assert!(err.contains("加密"), "err={err}");
        let err = validate_parsed_pdf(1, true, false, true, 4096, 2048, 10).unwrap_err();
        assert!(err.contains("大小上限"), "err={err}");
    }

    #[test]
    fn preflight_accepts_compressed_or_object_stream_shaped_pdf() {
        let compressed_shaped = b"%PDF-1.5\n1 0 obj << /Type /ObjStm /Filter /FlateDecode >> endobj\n%%EOF\n";
        assert!(validate_pdf_preflight(compressed_shaped, compressed_shaped.len(), 2048).is_ok());
        assert!(validate_pdf_preflight(b"not a pdf", 9, 2048).is_err());
        assert!(validate_pdf_preflight(b"%PDF-1.7\n", 4096, 2048)
            .unwrap_err()
            .contains("大小上限"));
        assert!(pdf_box_is_a4(595.28, 841.89));
        assert!(pdf_box_is_a4(595.276, 841.889));
        assert!(!pdf_box_is_a4(612.0, 792.0));
        assert_ne!(PDF_MAX_BYTES, 0);
        assert_eq!(PDF_MAX_PAGES, 200);
        assert_eq!(PDF_IMAGE_PREBUDGET_BYTES, 48 * 1024 * 1024);
        assert_eq!(PDF_SINGLE_IMAGE_MAX_BYTES, 32 * 1024 * 1024);
    }

    #[test]
    fn image_budget_rejects_oversized_file_by_metadata_without_reading() {
        let path = std::env::temp_dir().join(format!(
            "fullfold-pdf-budget-{}.bin",
            std::process::id()
        ));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(1025).unwrap();
        drop(file);
        let budget = ImageBudget::new(2048, 1024);
        let err = budget.check_file(&path).unwrap_err();
        assert!(err.contains("单张图片"), "err={err}");
        assert_eq!(budget.used, 0);
        let _ = std::fs::remove_file(&path);
        let mut budget = ImageBudget::new(2048, 1024);
        budget.check_len(1024).unwrap();
        budget.commit(1024);
        budget.check_len(1024).unwrap();
        budget.commit(1024);
        let err = budget.check_len(1).unwrap_err();
        assert!(err.contains("总大小"), "err={err}");
        assert!(budget.check_len(u64::MAX).unwrap_err().contains("单张图片"));
    }
}
