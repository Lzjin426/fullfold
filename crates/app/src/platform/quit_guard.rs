//! 正常退出平台门禁：在 GPUI/AppKit 的不可取消 `on_app_quit` 之前拦截正常退出。
//!
//! macOS 的 `GPUIApplicationDelegate` 只实现了 `applicationWillTerminate:`（对应
//! GPUI 的 shutdown，已不可取消且只有 200ms）。这里通过 ObjC runtime 给已注册的
//! delegate 动态补上 `applicationShouldTerminate:`：遇到退出先返回 `NSTerminateLater`，
//! 再把检查调度到主线程下一拍交给主窗 `AppView` 的统一退出协调器，最终用
//! `replyToApplicationShouldTerminate:` 决定放行或取消。回复必须异步调度，避免在
//! GPUI 的 `AppCell` 借用内同步触发 `applicationWillTerminate` 重入。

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

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
mod native {
    use super::PlatformTerminateDecision;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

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
    }

    unsafe extern "C" {
        static _dispatch_main_q: u8;
        fn dispatch_async_f(
            queue: *mut c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
    }

    fn dispatch_on_main(work: unsafe extern "C" fn(*mut c_void)) {
        unsafe {
            let queue = std::ptr::addr_of!(_dispatch_main_q)
                .cast_mut()
                .cast::<c_void>();
            dispatch_async_f(queue, std::ptr::null_mut(), work);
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
        dispatch_on_main(send_reply);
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
        dispatch_on_main(run_terminate_check);
        2
    }

    unsafe extern "C" fn run_terminate_check(_: *mut c_void) {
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

    unsafe extern "C" fn send_reply(_: *mut c_void) {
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
