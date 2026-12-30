//! macOS WKWebView 原生 A4 PDF 输出。
//!
//! 关键约束：
//! - WKWebView 必须挂到真实 NSWindow 才能稳定打印；这里创建不激活、不抢焦、屏幕外、
//!   alpha=0、忽略鼠标的 borderless 隐藏宿主窗，主线程创建与销毁，不依赖普通应用窗口存在。
//! - 页面就绪后由 JS 读取文档高度，按 A4 净内容区估算页数并在 NSPrintInfo 里显式设置
//!   `NSPrintAllPages=false` / `NSPrintFirstPage=1` / `NSPrintLastPage=估计值+余量`，
//!   从根上限制打印页数，避免打印引擎异常时无限空白分页。
//! - 打印期间主线程 NSTimer watchdog 检查耗时与临时文件大小，越界即尝试取消打印并记录原因；
//!   后台线程同时等待完成回包与取消信号；失败/取消都会清理隐藏窗口、临时页面和临时 PDF。

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender, bounded};
use block2::RcBlock;
use objc::runtime::Object as ObjcObject;
use objc::{msg_send, sel, sel_impl};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSPaperOrientation, NSPrintAllPages, NSPrintCancelJob,
    NSPrintFirstPage, NSPrintHeaderAndFooter, NSPrintInfo, NSPrintJobSavingURL,
    NSPrintLastPage, NSPrintOperation, NSPrintSaveJob, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSError, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRunLoop,
    NSRunLoopCommonModes, NSString, NSTimer, NSURL,
};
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
/// 隐藏宿主窗 / WKWebView 的逻辑尺寸按 A4 净内容区布置：
/// 宽 = 210mm - 左右各 28mm，高 = 297mm - 上 22mm - 下 20mm。
/// 页面 CSS 没有屏幕/打印排版差异，JS 测得的 scrollHeight 可直接按净内容区高度折算页数。
const A4_CONTENT_CSS_WIDTH_PX: f64 = (210.0 - 28.0 * 2.0) / 25.4 * 96.0;
const A4_CONTENT_CSS_HEIGHT_PX: f64 = (297.0 - 22.0 - 20.0) / 25.4 * 96.0;
const HIDDEN_WINDOW_ORIGIN_X: f64 = -20000.0;
const HIDDEN_WINDOW_ORIGIN_Y: f64 = -20000.0;

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

struct PdfSession {
    webview: Retained<WKWebView>,
    window: Retained<NSWindow>,
    delegate: Option<Retained<PrintDoneDelegate>>,
    operation: Option<Retained<NSPrintOperation>>,
    timer: Option<Retained<NSTimer>>,
    cancel_reason: Option<Arc<Mutex<Option<String>>>>,
}

thread_local! {
    /// WKWebView/NSWindow/NSPrintOperation 均为 MainThreadOnly；所有生命周期都在主线程。
    static SESSIONS: RefCell<HashMap<u64, PdfSession>> = RefCell::new(HashMap::new());
}

struct PrintDoneIvars {
    result_tx: RefCell<Option<Sender<bool>>>,
}

define_class!(
    // SAFETY: NSObject 无子类约束，本类不实现 Drop，ivars 只在主线程访问。
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PrintDoneIvars]
    struct PrintDoneDelegate;

    unsafe impl NSObjectProtocol for PrintDoneDelegate {}

    impl PrintDoneDelegate {
        #[unsafe(method(printOperationDidRun:success:contextInfo:))]
        fn print_operation_did_run(
            &self,
            _operation: *mut NSPrintOperation,
            success: bool,
            _context_info: *mut c_void,
        ) {
            if let Some(tx) = self.ivars().result_tx.borrow_mut().take() {
                let _ = tx.try_send(success);
            }
        }
    }
);

impl PrintDoneDelegate {
    fn new(mtm: MainThreadMarker, result_tx: Sender<bool>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PrintDoneIvars {
            result_tx: RefCell::new(Some(result_tx)),
        });
        // SAFETY: NSObject init 无额外前置条件。
        unsafe { objc2::msg_send![super(this), init] }
    }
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
    let content_rect = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(A4_CONTENT_CSS_WIDTH_PX, A4_CONTENT_CSS_HEIGHT_PX),
    );
    // WKWebView 的打印实现依赖视图位于真实 NSWindow 中；边界无边框窗不进入 Dock/窗口循环、
    // 不可成为 key window，放到屏幕外并设 alpha=0，用户不可见且不会抢焦点或影响主窗 resize。
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            content_rect,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: 关闭自动释放，由 Retained<NSWindow> 在会话清理时负责生命周期。
    unsafe {
        window.setReleasedWhenClosed(false);
    }
    window.setHasShadow(false);
    window.setAlphaValue(0.0);
    window.setIgnoresMouseEvents(true);
    window.setHidesOnDeactivate(false);
    window.setCanHide(false);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenNone,
    );
    window.setFrameOrigin(NSPoint::new(
        HIDDEN_WINDOW_ORIGIN_X,
        HIDDEN_WINDOW_ORIGIN_Y,
    ));
    let webview = unsafe {
        WKWebView::initWithFrame_configuration(mtm.alloc::<WKWebView>(), content_rect, &config)
    };
    let view: &NSView = &webview;
    window.setContentView(Some(view));
    window.setFrameOrigin(NSPoint::new(
        HIDDEN_WINDOW_ORIGIN_X,
        HIDDEN_WINDOW_ORIGIN_Y,
    ));
    // orderFrontRegardless 不激活应用；无边框窗不能成为 key，因此不会抢焦点。
    window.orderFrontRegardless();

    let html_ns = NSString::from_str(&html_path);
    let dir_ns = NSString::from_str(&read_dir);
    let file_url = NSURL::fileURLWithPath(&html_ns);
    let read_url = NSURL::fileURLWithPath(&dir_ns);
    let navigation = unsafe { webview.loadFileURL_allowingReadAccessToURL(&file_url, &read_url) };
    if navigation.is_none() {
        window.orderOut(None);
        window.setContentView(None);
        window.close();
        return Err("无法加载 macOS PDF 打印页面".to_string());
    }
    SESSIONS.with(|sessions| {
        sessions.borrow_mut().insert(
            id,
            PdfSession {
                webview,
                window,
                delegate: None,
                operation: None,
                timer: None,
                cancel_reason: None,
            },
        );
    });
    Ok(())
}

fn eval_script_on_main(id: u64, script: String, tx: Sender<String>) -> Result<(), String> {
    let webview = SESSIONS
        .with(|sessions| sessions.borrow().get(&id).map(|s| s.webview.clone()))
        .ok_or_else(|| "macOS PDF 打印页面不存在".to_string())?;
    let js = NSString::from_str(&script);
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
        let eval = run_on_main(move || {
            eval_script_on_main(id, "String(window.__fullfoldPdfReady || '')".to_string(), tx)
        });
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

fn query_document_height(id: u64) -> Result<f64, String> {
    const JS: &str = r#"(() => {
      const d = document.documentElement;
      const b = document.body;
      const h = Math.max(
        d ? d.scrollHeight : 0,
        b ? b.scrollHeight : 0,
        d ? d.offsetHeight : 0,
        b ? b.offsetHeight : 0
      );
      return String(h || 0);
    })()"#;
    let (tx, rx) = bounded::<String>(1);
    run_on_main(move || eval_script_on_main(id, JS.to_string(), tx))?;
    let raw = wait_probe(&rx, Duration::from_secs(3))
        .ok_or_else(|| "读取 PDF 文档高度超时".to_string())?;
    let text = raw.trim().trim_matches('"');
    let height = text
        .parse::<f64>()
        .map_err(|_| format!("读取 PDF 文档高度失败：{text}"))?;
    Ok(height)
}

fn set_print_attr(dict: *mut ObjcObject, key: &NSString, value: *mut AnyObject) {
    // SAFETY: key/value 在调用期间存活；dictionary 是可变的 NSPrintInfo 属性字典。
    unsafe {
        let key_ptr = key as *const NSString as *mut ObjcObject;
        let _: () = msg_send![dict, setObject: value forKey: key_ptr];
    }
}

fn build_print_info(dest: &str, last_page: usize) -> Result<Retained<NSPrintInfo>, String> {
    if last_page == 0 || last_page > PDF_MAX_PAGES {
        return Err(format!(
            "PDF 打印页数上限无效（{last_page} 页，允许 1~{PDF_MAX_PAGES} 页）"
        ));
    }
    let info = NSPrintInfo::new();
    info.setPaperSize(CGSize::new(A4_WIDTH_PT, A4_HEIGHT_PT));
    info.setOrientation(NSPaperOrientation::Portrait);
    info.setScalingFactor(1.0);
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
    let dict_ptr: *mut ObjcObject = (&*dictionary
        as *const objc2_foundation::NSMutableDictionary<NSString, AnyObject>)
        .cast_mut()
        .cast();
    let dest_ns = NSString::from_str(dest);
    let dest_url = NSURL::fileURLWithPath(&dest_ns);
    let all_pages = NSNumber::numberWithBool(false);
    let first_page = NSNumber::numberWithInt(1);
    let last_page = NSNumber::numberWithInt(last_page.min(i32::MAX as usize) as i32);
    let header_footer = NSNumber::numberWithBool(false);
    // 用属性字典显式限制打印页范围；即使 WKWebView 的 pageRange 计算异常，也不会无限展开。
    set_print_attr(
        dict_ptr,
        unsafe { NSPrintJobSavingURL },
        &*dest_url as *const NSURL as *mut AnyObject,
    );
    set_print_attr(
        dict_ptr,
        unsafe { NSPrintAllPages },
        &*all_pages as *const NSNumber as *mut AnyObject,
    );
    set_print_attr(
        dict_ptr,
        unsafe { NSPrintFirstPage },
        &*first_page as *const NSNumber as *mut AnyObject,
    );
    set_print_attr(
        dict_ptr,
        unsafe { NSPrintLastPage },
        &*last_page as *const NSNumber as *mut AnyObject,
    );
    set_print_attr(
        dict_ptr,
        unsafe { NSPrintHeaderAndFooter },
        &*header_footer as *const NSNumber as *mut AnyObject,
    );
    Ok(info)
}

fn watchdog_message(hit: PdfWatchdogHit) -> String {
    match hit {
        PdfWatchdogHit::Size => format!(
            "PDF 输出超过大小上限（{} MB），已取消导出",
            PDF_MAX_BYTES / (1024 * 1024)
        ),
        PdfWatchdogHit::Timeout => {
            format!("A4 PDF 导出超时（{PDF_PRINT_TIMEOUT_SECS} 秒），已取消")
        }
    }
}

fn start_watchdog_on_main(
    id: u64,
    dest: String,
    cancel_reason: Arc<Mutex<Option<String>>>,
) -> Retained<NSTimer> {
    let started = Instant::now();
    let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
        let elapsed_ms = started.elapsed().as_millis();
        let file_bytes = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        let Some(hit) = pdf_watchdog_hit(
            elapsed_ms,
            file_bytes,
            PDF_PRINT_TIMEOUT_SECS,
            PDF_MAX_BYTES as u64,
        ) else {
            return;
        };
        let reason = watchdog_message(hit);
        let mut guard = cancel_reason
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(reason);
            drop(guard);
            cancel_active_print_on_main(id);
        }
    });
    // SAFETY: 定时器在随后 addTimer 前保持存活，block 仅访问主线程会话表。
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(PDF_WATCHDOG_INTERVAL_SECS, true, &block)
    };
    let run_loop = NSRunLoop::mainRunLoop();
    // SAFETY: 加入主 runloop common modes，模态打印循环期间也能触发。
    unsafe {
        run_loop.addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    timer
}

fn cancel_active_print_on_main(id: u64) {
    let operation = SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .get(&id)
            .and_then(|session| session.operation.clone())
    });
    let Some(operation) = operation else {
        return;
    };
    // 先兼容公开/历史 selector；若不可用再尝试把作业处置改为取消。
    let selector = objc2::sel!(cancel);
    let responds: bool =
        unsafe { objc2::msg_send![&*operation, respondsToSelector: selector] };
    if responds {
        let _: () = unsafe { objc2::msg_send![&*operation, cancel] };
    }
    let info = operation.printInfo();
    // SAFETY: AppKit 导出的只读常量。
    info.setJobDisposition(unsafe { NSPrintCancelJob });
}

fn start_print_on_main(
    id: u64,
    dest: String,
    last_page: usize,
    cancel_reason: Arc<Mutex<Option<String>>>,
) -> Result<Receiver<bool>, String> {
    let (webview, window, mtm) = SESSIONS.with(|sessions| -> Result<_, String> {
        let map = sessions.borrow();
        let session = map
            .get(&id)
            .ok_or_else(|| "macOS PDF 打印页面不存在".to_string())?;
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| "macOS PDF 打印必须在主线程".to_string())?;
        Ok((session.webview.clone(), session.window.clone(), mtm))
    })?;
    let info = build_print_info(&dest, last_page)?;
    let operation = unsafe { webview.printOperationWithPrintInfo(&info) };
    // 注意：WKWebView 的 NSPrintOperation 在尚未运行/未初始化时 pageRange().length 会返回
    // NSNotFound（NSIntegerMax）或 0，不能直接把 length 当页数上限拒绝；只拦截明确有效且
    // 超过上限的已知整数。真正的前置页数上限是 JS 高度估算 + NSPrintInfo 字典中的
    // NSPrintAllPages=false / NSPrintFirstPage / NSPrintLastPage，外加 watchdog 与落盘后校验。
    let range = operation.pageRange();
    let range_length = range.length as u64;
    if pdf_preflight_page_range_exceeds_limit(range_length, PDF_MAX_PAGES) {
        return Err(format!(
            "macOS 打印页范围超过上限（{range_length} 页，上限 {PDF_MAX_PAGES} 页），已取消导出"
        ));
    }
    operation.setShowsPrintPanel(false);
    operation.setShowsProgressPanel(false);
    operation.setJobTitle(Some(&NSString::from_str("Fullfold A4 PDF")));
    // 与 wry 的 macOS 打印路径一致：允许模态操作脱离阻塞调用线程，主线程可继续响应 watchdog。
    operation.setCanSpawnSeparateThread(true);

    let (tx, rx) = bounded::<bool>(1);
    let delegate = PrintDoneDelegate::new(mtm, tx);
    let timer = start_watchdog_on_main(id, dest, Arc::clone(&cancel_reason));
    if let Err(err) = SESSIONS.with(|sessions| -> Result<(), String> {
        let mut map = sessions.borrow_mut();
        let session = map
            .get_mut(&id)
            .ok_or_else(|| "macOS PDF 打印页面不存在".to_string())?;
        session.delegate = Some(delegate.clone());
        session.operation = Some(operation.clone());
        session.timer = Some(timer.clone());
        session.cancel_reason = Some(cancel_reason);
        Ok(())
    }) {
        timer.invalidate();
        return Err(err);
    }

    let delegate_ref: &AnyObject =
        unsafe { &*(&*delegate as *const PrintDoneDelegate as *const AnyObject) };
    let selector = objc2::sel!(printOperationDidRun:success:contextInfo:);
    // SAFETY: delegate 保存在会话中直到打印结束；selector 签名与 delegate 方法一致。
    unsafe {
        operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
            &window,
            Some(delegate_ref),
            Some(selector),
            std::ptr::null_mut(),
        );
    }
    Ok(rx)
}

fn cleanup_session_on_main(id: u64) {
    let session = SESSIONS.with(|sessions| sessions.borrow_mut().remove(&id));
    if let Some(session) = session {
        if let Some(timer) = &session.timer {
            timer.invalidate();
        }
        session.window.orderOut(None);
        session.window.setContentView(None);
        session.window.close();
        // session 在此释放 operation / delegate / webview / window。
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
    let dest_abs = if dest.is_absolute() {
        dest.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(dest))
            .unwrap_or_else(|_| dest.to_path_buf())
    };
    let _ = std::fs::remove_file(&dest_abs);
    let result = (|| -> Result<(), String> {
        std::fs::write(&html_path, html.as_bytes())
            .map_err(|e| format!("写入 PDF 临时页面失败：{e}"))?;
        let id = NEXT_SESSION_ID.fetch_add(1, Ordering::SeqCst);
        let html_str = html_path.to_string_lossy().to_string();
        let dir_str = base.to_string_lossy().to_string();
        if let Err(err) = run_on_main(move || create_session(id, html_str, dir_str)) {
            let _ = run_on_main(move || cleanup_session_on_main(id));
            return Err(err);
        }
        if let Err(err) = wait_page_ready(id) {
            let _ = run_on_main(move || cleanup_session_on_main(id));
            return Err(err);
        }
        let height = match query_document_height(id) {
            Ok(height) => height,
            Err(err) => {
                let _ = run_on_main(move || cleanup_session_on_main(id));
                return Err(err);
            }
        };
        let (_, last_page) = match mac_pdf_page_range(height, A4_CONTENT_CSS_HEIGHT_PX) {
            Ok(range) => range,
            Err(err) => {
                let _ = run_on_main(move || cleanup_session_on_main(id));
                return Err(err);
            }
        };
        let cancel_reason = Arc::new(Mutex::new(None));
        let reason_in = Arc::clone(&cancel_reason);
        let dest_str = dest_abs.to_string_lossy().to_string();
        let rx = match run_on_main(move || {
            start_print_on_main(id, dest_str, last_page, reason_in)
        }) {
            Ok(rx) => rx,
            Err(err) => {
                let _ = run_on_main(move || cleanup_session_on_main(id));
                return Err(err);
            }
        };
        let deadline = Instant::now() + Duration::from_secs(PDF_PRINT_TIMEOUT_SECS + 5);
        let success = loop {
            if let Ok(success) = rx.try_recv() {
                break success;
            }
            if let Some(reason) = cancel_reason
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                // 等取消回调短暂收口，避免在 AppKit 回调前释放 delegate / 窗口。
                let grace = Instant::now() + Duration::from_secs(2);
                while Instant::now() < grace {
                    if rx.try_recv().is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = run_on_main(move || cleanup_session_on_main(id));
                return Err(reason);
            }
            if Instant::now() >= deadline {
                let _ = run_on_main(move || cancel_active_print_on_main(id));
                let _ = run_on_main(move || cleanup_session_on_main(id));
                return Err(format!(
                    "A4 PDF 导出超时（超过 {PDF_PRINT_TIMEOUT_SECS} 秒），已取消"
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let _ = run_on_main(move || cleanup_session_on_main(id));
        if let Some(reason) = cancel_reason
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            return Err(reason);
        }
        if !success {
            return Err("macOS 未能生成 PDF（打印任务未完成）".to_string());
        }
        validate_pdf_file(&dest_abs)?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&base);
    if result.is_err() {
        let _ = std::fs::remove_file(&dest_abs);
    }
    result
}

pub(super) fn print_html_to_pdf(html: &str, dest: &Path) -> Result<(), String> {
    if is_main_thread() {
        return Err("macOS PDF 导出必须在后台线程等待主线程完成".to_string());
    }
    print_inner(html, dest)
}
