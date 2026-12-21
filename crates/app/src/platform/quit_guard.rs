//! 正常退出平台门禁：在 GPUI/AppKit 的不可取消 `on_app_quit` 之前拦截正常退出。
//!
//! macOS 的 `GPUIApplicationDelegate` 只实现了 `applicationWillTerminate:`（对应
//! GPUI 的 shutdown，已不可取消且只有 200ms）。这里通过 ObjC runtime 给已注册的
//! delegate 动态补上 `applicationShouldTerminate:`：遇到退出先返回 `NSTerminateLater`，
//! 再把检查调度到主线程下一拍交给主窗 `AppView` 的统一退出协调器，最终用
//! `replyToApplicationShouldTerminate:` 决定放行或取消。回复必须异步调度，避免在
//! GPUI 的 `AppCell` 借用内同步触发 `applicationWillTerminate` 重入。
//!
//! 决策与回复统一排到主 RunLoop 的 common modes（含 AppKit 的
//! `NSModalPanelRunLoopMode`），绝不投递到串行主 dispatch 队列：`[NSApp terminate:]`
//! 可能在某个主队列任务内同步等待 `replyToApplicationShouldTerminate:`，主队列比 RunLoop
//! 块更晚执行会形成自锁。退出触发同理收口到 [`request_app_terminate`]。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlatformTerminateDecision {
    /// 无阻塞：平台钩子回复 YES，AppKit 继续正常终止流程。
    Allow,
    /// 有未保存草稿等确定性阻塞：平台钩子回复 NO。
    Cancel,
    /// 进入异步等待：稍后由统一协调器在完成/取消时调用 `reply_termination`。
    Defer,
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn install_platform_quit_hook() {}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn register_runtime(_app: gpui_kit::AsyncApp) {}

#[cfg(not(target_os = "macos"))]
pub(crate) fn reply_termination(_allow: bool) {}

/// 更新安装完成并提交退出后的最后兜底：5 秒后进程仍在则直接结束。
/// 仅用于保存队列已排空、更新结果已落盘、安装完成且重启脚本已启动的最终阶段。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn arm_commit_exit_watchdog() {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(5));
        std::process::exit(0);
    });
}

#[cfg(target_family = "wasm")]
pub(crate) fn arm_commit_exit_watchdog() {}

/// 统一应用退出触发入口：非 macOS 保持 GPUI 默认的 `cx.quit()`；
/// macOS 在主 RunLoop common modes 的 block 内调用 `[NSApplication terminate:]`。
#[cfg(not(target_os = "macos"))]
pub(crate) fn request_app_terminate(cx: &mut gpui_kit::App) {
    cx.quit();
}

#[cfg(target_os = "macos")]
pub(crate) fn request_app_terminate(_cx: &mut gpui_kit::App) {
    native::request_app_terminate();
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
mod native {
    use super::PlatformTerminateDecision;
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    use block2::RcBlock;
    use gpui_kit::AsyncApp;
    use objc::runtime::{BOOL, Class, Imp, Object, Sel, NO, YES};
    use objc::{class, msg_send, sel, sel_impl};

    const IDLE: u8 = 0;
    const CHECKING: u8 = 1;
    const REPLY_QUEUED: u8 = 2;

    /// 0=无终止会话；1=已返回 NSTerminateLater 等待决定；2=YES/NO 已排队待回。
    static TERMINATION_STATE: AtomicU8 = AtomicU8::new(IDLE);
    static REPLY_ALLOW: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static RUNTIME: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
        /// 钉住已排入主 RunLoop 的 block 直到确认执行结束，防止任何提前释放。
        static PENDING_RUNLOOP_BLOCKS: RefCell<Vec<(Arc<AtomicBool>, RcBlock<dyn Fn()>)>> =
            const { RefCell::new(Vec::new()) };
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRunLoopGetMain() -> *mut c_void;
        fn CFRunLoopPerformBlock(
            run_loop: *mut c_void,
            mode: *const c_void,
            block: *mut c_void,
        );
        fn CFRunLoopWakeUp(run_loop: *mut c_void);
        static kCFRunLoopCommonModes: *const c_void;
    }

    /// 把工作块排到主 RunLoop 的 common modes（含 `NSModalPanelRunLoopMode`）。
    ///
    /// 不能投递到主 dispatch 队列：`[NSApp terminate:]` 正占用主队列任务并等待
    /// `replyToApplicationShouldTerminate:` 时，串行主队列无法执行排在其后的块。
    fn dispatch_on_runloop(work: impl FnOnce() + 'static) {
        // 回收此前已执行完毕但仍被钉住的 block（执行中与其后都不会提前释放）。
        PENDING_RUNLOOP_BLOCKS.with(|pending| {
            pending
                .borrow_mut()
                .retain(|(done, _)| !done.load(Ordering::Acquire));
        });
        let done = Arc::new(AtomicBool::new(false));
        let done_for_block = Arc::clone(&done);
        let work = Cell::new(Some(work));
        let block: RcBlock<dyn Fn()> = RcBlock::new(move || {
            if let Some(work) = work.take() {
                work();
            }
            done_for_block.store(true, Ordering::Release);
        });
        PENDING_RUNLOOP_BLOCKS.with(|pending| {
            pending
                .borrow_mut()
                .push((Arc::clone(&done), block.clone()));
        });
        unsafe {
            let run_loop = CFRunLoopGetMain();
            if run_loop.is_null() {
                // 主线程理论上总有 main run loop；兜底直接执行，避免丢失终止决策/回复。
                crate::logging::line(
                    "ERROR",
                    "quit guard: main run loop unavailable; running callback inline",
                );
                block.call(());
                return;
            }
            let mode = kCFRunLoopCommonModes;
            CFRunLoopPerformBlock(run_loop, mode, RcBlock::as_ptr(&block) as *mut c_void);
            CFRunLoopWakeUp(run_loop);
        }
    }

    /// 给 gpui-platform-macos 的已注册 delegate 类补 `applicationShouldTerminate:`。
    /// 必须在 `app.run` 创建 delegate 实例之前调用；已存在实现时只记日志不覆盖。
    pub(crate) fn install_platform_quit_hook() {
        static INSTALLED: AtomicBool = AtomicBool::new(false);
        if INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(class) = Class::get("GPUIApplicationDelegate") else {
            crate::logging::line(
                "ERROR",
                "quit guard: GPUIApplicationDelegate not registered; macOS terminate gate unavailable",
            );
            return;
        };
        let selector = sel!(applicationShouldTerminate:);
        unsafe {
            let existing =
                objc::runtime::class_getInstanceMethod(class as *const Class, selector);
            if !existing.is_null() {
                crate::logging::line(
                    "ERROR",
                    "quit guard: delegate already implements applicationShouldTerminate; leaving untouched",
                );
                return;
            }
            let source = application_should_terminate as *const ();
            let imp: Imp = std::mem::transmute::<*const (), Imp>(source);
            // - (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender
            // 类型编码：NSUInteger(Q) 返回、self(@)、_cmd(:)、sender(@)。
            let added = objc::runtime::class_addMethod(
                class as *const Class as *mut Class,
                selector,
                imp,
                c"Q@:@".as_ptr(),
            );
            if added == NO {
                crate::logging::line(
                    "ERROR",
                    "quit guard: class_addMethod failed for applicationShouldTerminate:",
                );
            }
        }
    }

    pub(crate) fn register_runtime(app: AsyncApp) {
        RUNTIME.with(|slot| {
            *slot.borrow_mut() = Some(app);
        });
    }

    /// 由统一退出协调器调用：回复 YES/NO 一定调度到主线程下一拍，避免 GPUI 借用重入。
    pub(crate) fn reply_termination(allow: bool) {
        if TERMINATION_STATE
            .compare_exchange(CHECKING, REPLY_QUEUED, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            crate::logging::line("warn", "quit guard: termination reply without pending session ignored");
            return;
        }
        REPLY_ALLOW.store(allow, Ordering::Release);
        dispatch_on_runloop(send_reply);
    }

    /// 由统一退出入口调用：在主 RunLoop common modes 里发起 AppKit 终止，避开主队列占位自锁。
    pub(crate) fn request_app_terminate() {
        dispatch_on_runloop(|| unsafe {
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            if app.is_null() {
                crate::logging::line(
                    "ERROR",
                    "quit guard: NSApplication unavailable; cannot terminate",
                );
                return;
            }
            let nil: *mut Object = std::ptr::null_mut();
            let _: () = msg_send![app, terminate: nil];
        });
    }

    unsafe extern "C" fn application_should_terminate(
        _this: *mut Object,
        _cmd: Sel,
        _sender: *mut Object,
    ) -> usize {
        // NSTerminateCancel = 0 / NSTerminateLater = 2
        if TERMINATION_STATE
            .compare_exchange(IDLE, CHECKING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // 已有等待中的正常退出：拒绝重复终止请求，避免开启第二个 AppKit 会话。
            return 0;
        }
        dispatch_on_runloop(run_terminate_check);
        2
    }

    fn run_terminate_check() {
        let decision = catch_unwind(AssertUnwindSafe(|| {
            RUNTIME.with(|slot| {
                let runtime = slot.borrow().clone();
                match runtime {
                    Some(runtime) => runtime.update(|cx| {
                        crate::app::run::handle_platform_termination(cx)
                    }),
                    None => PlatformTerminateDecision::Allow,
                }
            })
        }))
        .unwrap_or_else(|_| {
            crate::logging::line(
                "ERROR",
                "quit guard: terminate check panicked; cancelling quit",
            );
            PlatformTerminateDecision::Cancel
        });
        match decision {
            PlatformTerminateDecision::Allow => reply_termination(true),
            PlatformTerminateDecision::Cancel => reply_termination(false),
            PlatformTerminateDecision::Defer => {}
        }
    }

    fn send_reply() {
        let allow = REPLY_ALLOW.swap(false, Ordering::AcqRel);
        let allow_bool: BOOL = if allow { YES } else { NO };
        unsafe {
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            if !app.is_null() {
                let _: () = msg_send![app, replyToApplicationShouldTerminate: allow_bool];
            }
        }
        TERMINATION_STATE.store(IDLE, Ordering::Release);
    }
}

#[cfg(target_os = "macos")]
pub(crate) use native::{
    install_platform_quit_hook, register_runtime, reply_termination,
};

/// Windows 可取消会话结束：WM_QUERYENDSESSION 返回 0 可阻止关机/注销；
/// 强退/结束进程（TerminateProcess）仍不可拦截。这里给 GPUI 接收系统广播的隐藏
/// platform window 挂接 WndProc，在系统询问阶段同步检查统一退出门禁。
#[cfg(target_os = "windows")]
mod native_windows {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

    use gpui_kit::AsyncApp;

    type Hwnd = *mut c_void;
    type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;
    const GWLP_WNDPROC: i32 = -4;
    const WM_QUERYENDSESSION: u32 = 0x0011;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            callback: unsafe extern "system" fn(Hwnd, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn GetClassNameW(hwnd: Hwnd, class_name: *mut u16, max_count: i32) -> i32;
        fn CallWindowProcW(
            prev: WndProc,
            hwnd: Hwnd,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
    }

    #[cfg(target_pointer_width = "64")]
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, new_value: isize) -> isize;
    }

    #[cfg(target_pointer_width = "32")]
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowLongW(hwnd: Hwnd, index: i32, new_value: i32) -> i32;
    }

    static FOUND_HWND: AtomicIsize = AtomicIsize::new(0);
    static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

    thread_local! {
        static RUNTIME: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn find_platform_window(hwnd: Hwnd, _: isize) -> i32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != std::process::id() {
            return 1;
        }
        let mut buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0
            && String::from_utf16_lossy(&buf[..len as usize]) == "Zed::PlatformWindow"
        {
            FOUND_HWND.store(hwnd as isize, Ordering::Release);
            return 0;
        }
        1
    }

    unsafe extern "system" fn subclass_wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == WM_QUERYENDSESSION {
            let allow = catch_unwind(AssertUnwindSafe(|| {
                RUNTIME.with(|slot| {
                    let runtime = slot.borrow().clone();
                    match runtime {
                        Some(runtime) => runtime.update(|cx| {
                            crate::app::run::handle_windows_session_end(cx)
                        }),
                        None => true,
                    }
                })
            }))
            .unwrap_or_else(|_| {
                crate::logging::line(
                    "ERROR",
                    "quit guard: Windows session-end check panicked; blocking shutdown",
                );
                false
            });
            if !allow {
                return 0;
            }
        }
        let prev = PREV_WNDPROC.load(Ordering::Acquire);
        if prev == 0 {
            return 0;
        }
        let proc: WndProc = unsafe { std::mem::transmute::<isize, WndProc>(prev) };
        unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) }
    }

    pub(crate) fn install_platform_quit_hook() {
        static INSTALLED: AtomicBool = AtomicBool::new(false);
        if INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        FOUND_HWND.store(0, Ordering::Release);
        unsafe { EnumWindows(find_platform_window, 0) };
        let hwnd = FOUND_HWND.load(Ordering::Acquire) as Hwnd;
        if hwnd.is_null() {
            crate::logging::line(
                "ERROR",
                "quit guard: GPUI platform window not found; Windows session-end gate unavailable",
            );
            return;
        }
        #[cfg(target_pointer_width = "64")]
        let prev = unsafe {
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass_wnd_proc as *const () as isize)
        };
        #[cfg(target_pointer_width = "32")]
        let prev = unsafe {
            SetWindowLongW(hwnd, GWLP_WNDPROC, subclass_wnd_proc as *const () as usize as i32)
                as isize
        };
        if prev == 0 {
            crate::logging::line(
                "ERROR",
                "quit guard: failed to subclass Windows platform window",
            );
            return;
        }
        PREV_WNDPROC.store(prev, Ordering::Release);
    }

    pub(crate) fn register_runtime(app: AsyncApp) {
        RUNTIME.with(|slot| {
            *slot.borrow_mut() = Some(app);
        });
    }
}

#[cfg(target_os = "windows")]
pub(crate) use native_windows::{install_platform_quit_hook, register_runtime};

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use objc::runtime::Class;
    use objc::{sel, sel_impl};

    #[test]
    fn macos_delegate_gets_cancelable_application_should_terminate_selector() {
        // 仅核对 ObjC runtime 动态补方法成功，不创建 NSApplication、不启动桌面。
        super::install_platform_quit_hook();
        let class = Class::get("GPUIApplicationDelegate")
            .expect("gpui-platform-macos 的 GPUIApplicationDelegate 应已注册");
        let method = unsafe {
            objc::runtime::class_getInstanceMethod(class, sel!(applicationShouldTerminate:))
        };
        assert!(
            !method.is_null(),
            "正常退出可取消钩子必须补上 applicationShouldTerminate:"
        );
    }
}
