//! 跨平台 A4 PDF 输出通道。
//!
//! Windows 走 WebView2 无头 `PrintToPdf`（隐藏 Win32 宿主 + 独立 STA 线程），
//! macOS 走 WKWebView 原生 `NSPrintOperation`（主线程创建/打印，后台线程等待就绪），
//! 页面内先等待全部本地图片与字体就绪，再按 A4 尺寸与页边距输出 PDF。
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
mod macos_impl {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use async_channel::{bounded, Sender};
    use block2::RcBlock;
    use objc::runtime::Object as ObjcObject;
    use objc::{msg_send, sel, sel_impl};
    use objc2::runtime::AnyObject;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSPrintInfo, NSPrintJobSavingURL, NSPrintSaveJob, NSPaperOrientation};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{NSError, NSString, NSURL};
    use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

    type DispatchFunction = unsafe extern "C" fn(*mut c_void);

    // libSystem 符号由标准库默认链接提供；与 hotkey_macos 保持同一主线程调度方式。
    unsafe extern "C" {
        fn pthread_main_np() -> i32;
        static _dispatch_main_q: u8;
        fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: DispatchFunction);
    }

    const A4_WIDTH_PT: f64 = 210.0 / 25.4 * 72.0;
    const A4_HEIGHT_PT: f64 = 297.0 / 25.4 * 72.0;
    /// WKWebView 视口按 A4 的 CSS 像素尺寸布置；实际分页与页边距由打印管道和 `@page` CSS 决定。
    const A4_CSS_WIDTH_PX: f64 = 210.0 / 25.4 * 96.0;
    const A4_CSS_HEIGHT_PX: f64 = 297.0 / 25.4 * 96.0;

    static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

    thread_local! {
        /// WKWebView 为 MainThreadOnly；所有创建、查询、打印与释放均只在主线程执行。
        static SESSIONS: RefCell<HashMap<u64, objc2::rc::Retained<WKWebView>>> =
            RefCell::new(HashMap::new());
    }

    fn is_main_thread() -> bool {
        unsafe { pthread_main_np() != 0 }
    }

    unsafe extern "C" fn dispatch_trampoline(context: *mut c_void) {
        let work = unsafe { Box::from_raw(context as *mut Box<dyn FnOnce() + Send>) };
        work();
    }

    /// 在 macOS 主线程执行并等待结果；已在主线程时直接内联，避免自等死锁。
    fn run_on_main<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        if is_main_thread() {
            return work();
        }
        let result: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
        let result_in = Arc::clone(&result);
        let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(move || {
            let value = work();
            *result_in.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
        }));
        let context = Box::into_raw(boxed) as *mut c_void;
        unsafe {
            let main_queue = std::ptr::addr_of!(_dispatch_main_q)
                .cast_mut()
                .cast::<c_void>();
            dispatch_sync_f(main_queue, context, dispatch_trampoline);
        }
        let value = result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .expect("主线程任务必须写回结果");
        value
    }

    fn create_session(id: u64, html_path: String, read_dir: String) -> Result<(), String> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| "macOS WKWebView 必须在主线程创建".to_string())?;
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        // 等整页内容就绪后再交给打印管道，避免首屏未排完时截断。
        unsafe {
            config.setSuppressesIncrementalRendering(true);
        }
        let frame = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(A4_CSS_WIDTH_PX, A4_CSS_HEIGHT_PX),
        );
        let webview = unsafe {
            WKWebView::initWithFrame_configuration(mtm.alloc::<WKWebView>(), frame, &config)
        };
        let html_ns = NSString::from_str(&html_path);
        let dir_ns = NSString::from_str(&read_dir);
        let file_url = NSURL::fileURLWithPath(&html_ns);
        let read_url = NSURL::fileURLWithPath(&dir_ns);
        let navigation = unsafe {
            webview.loadFileURL_allowingReadAccessToURL(&file_url, &read_url)
        };
        if navigation.is_none() {
            return Err("无法加载 macOS PDF 打印页面".to_string());
        }
        SESSIONS.with(|sessions| {
            sessions.borrow_mut().insert(id, webview);
        });
        Ok(())
    }

    fn eval_ready_on_main(id: u64, tx: Sender<String>) -> Result<(), String> {
        let webview = SESSIONS
            .with(|sessions| sessions.borrow().get(&id).cloned())
            .ok_or_else(|| "macOS PDF 打印页面不存在".to_string())?;
        let js = NSString::from_str("String(window.__fullfoldPdfReady || '')");
        let block = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let raw = if !error.is_null() {
                // SAFETY: `error` 由 WebKit 在主线程回调内传入，非空且只在本次回调作用域使用。
                let desc = unsafe { (&*error).localizedDescription().to_string() };
                format!("pdf-error:{desc}")
            } else if value.is_null() {
                String::new()
            } else {
                // SAFETY: 表达式固定返回 JS 字符串，WebKit 桥接为 NSString。
                let ns: &NSString = unsafe { &*(value as *const NSString) };
                ns.to_string()
            };
            let _ = tx.try_send(raw);
        });
        // SAFETY: 主线程持有 MainThreadMarker 语义；block 由 WebKit 在回调后释放。
        unsafe {
            webview.evaluateJavaScript_completionHandler(&js, Some(&block));
        }
        Ok(())
    }

    fn remove_session_on_main(id: u64) {
        SESSIONS.with(|sessions| {
            sessions.borrow_mut().remove(&id);
        });
    }

    fn print_session_on_main(id: u64, dest: String) -> Result<(), String> {
        let Some(webview) = SESSIONS.with(|sessions| sessions.borrow_mut().remove(&id)) else {
            return Err("macOS PDF 打印页面不存在".to_string());
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let info = NSPrintInfo::new();
            info.setPaperSize(CGSize::new(A4_WIDTH_PT, A4_HEIGHT_PT));
            info.setOrientation(NSPaperOrientation::Portrait);
            // 页面 CSS @page 控制 22/28/20mm 页边距，这里把原生页边距归零，避免双重留白。
            info.setLeftMargin(0.0);
            info.setRightMargin(0.0);
            info.setTopMargin(0.0);
            info.setBottomMargin(0.0);
            info.setHorizontallyCentered(false);
            info.setVerticallyCentered(false);
            // SAFETY: AppKit 导出的只读常量。
            info.setJobDisposition(unsafe { NSPrintSaveJob });
            let dictionary = unsafe { info.dictionary() };
            let dest_ns = NSString::from_str(&dest);
            let dest_url = NSURL::fileURLWithPath(&dest_ns);
            // SAFETY: 通过 NSString/NSURL 指针向 NSMutableDictionary 写入保存 URL；对象在调用期间存活。
            unsafe {
                let dict_ptr: *mut ObjcObject = (&*dictionary
                    as *const objc2_foundation::NSMutableDictionary<
                        NSString,
                        objc2::runtime::AnyObject,
                    >)
                    .cast_mut()
                    .cast();
                let value_ptr: *mut ObjcObject = (&*dest_url as *const NSURL).cast_mut().cast();
                let key_ptr: *mut ObjcObject = (NSPrintJobSavingURL as *const NSString)
                    .cast_mut()
                    .cast();
                let _: () = msg_send![dict_ptr, setObject: value_ptr forKey: key_ptr];
            }
            let operation = unsafe { webview.printOperationWithPrintInfo(&info) };
            operation.setShowsPrintPanel(false);
            operation.setShowsProgressPanel(false);
            operation.setJobTitle(Some(&NSString::from_str("Fullfold A4 PDF")));
            if !operation.runOperation() {
                return Err("macOS 未能生成 PDF（打印任务未完成）".to_string());
            }
            Ok(())
        }))
        .unwrap_or_else(|_| Err("macOS PDF 打印发生内部异常".to_string()));
        drop(webview);
        outcome
    }

    fn wait_probe(rx: &async_channel::Receiver<String>, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(value) = rx.try_recv() {
                return Some(value);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_page_ready(id: u64) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            let (tx, rx) = bounded::<String>(1);
            let eval = run_on_main(move || eval_ready_on_main(id, tx));
            if let Err(err) = eval {
                return Err(err);
            }
            if let Some(raw) = wait_probe(&rx, Duration::from_secs(3)) {
                match classify_pdf_ready(&raw) {
                    PdfReadyProbe::Ready => return Ok(()),
                    PdfReadyProbe::Failed(detail) => return Err(detail),
                    PdfReadyProbe::Pending => {}
                }
            }
            if Instant::now() >= deadline {
                return Err("等待本地图片与字体加载超时，已取消生成 PDF".to_string());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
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
            let id = NEXT_SESSION_ID.fetch_add(1, Ordering::SeqCst);
            let html_str = html_path.to_string_lossy().to_string();
            let dir_str = base.to_string_lossy().to_string();
            if let Err(err) = run_on_main(move || create_session(id, html_str, dir_str)) {
                let _ = run_on_main(move || remove_session_on_main(id));
                return Err(err);
            }
            if let Err(err) = wait_page_ready(id) {
                let _ = run_on_main(move || remove_session_on_main(id));
                return Err(err);
            }
            let dest_abs = if dest.is_absolute() {
                dest.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(dest))
                    .unwrap_or_else(|_| dest.to_path_buf())
            };
            let dest_str = dest_abs.to_string_lossy().to_string();
            let print_result = run_on_main(move || print_session_on_main(id, dest_str));
            if let Err(err) = print_result {
                let _ = run_on_main(move || remove_session_on_main(id));
                return Err(err);
            }
            if !pdf_file_looks_valid(&dest_abs) {
                return Err("macOS 未生成有效的 PDF 文件".to_string());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&base);
        result
    }

    pub(super) fn print_html_to_pdf(html: &str, dest: &Path) -> Result<(), String> {
        if is_main_thread() {
            return Err("macOS PDF 导出必须在后台线程等待主线程完成".to_string());
        }
        print_inner(html, dest)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn print_html_to_pdf(html: &str, dest: &Path) -> Result<(), String> {
    macos_impl::print_html_to_pdf(html, dest)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn print_html_to_pdf(_html: &str, _dest: &Path) -> Result<(), String> {
    Err(crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string())
}


#[cfg(test)]
mod tests {
    use super::{classify_pdf_ready, pdf_file_looks_valid, PdfReadyProbe};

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
}
