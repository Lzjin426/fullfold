//! Unix 正常注销/关机/中断信号的哨兵清理（SIGTERM / SIGINT）。
//!
//! 信号处理器只做 async-signal-safe 的最小操作：读取无锁原子路径指针、`unlink`
//! 预登记的 `running.sentinel`，随后恢复默认处置并重发同一信号保留原有终止语义。
//! 不做堆分配、不加锁，也不在 wasm/Windows 启用；正常退出仍由 `end_session` 负责，
//! `unlink` 幂等处理两者竞态。

#[cfg(all(unix, not(target_family = "wasm")))]
mod imp {
    use std::ffi::{CString, c_char, c_int};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

    #[cfg(target_os = "linux")]
    mod sys {
        use std::ffi::c_int;

        pub(super) fn missing_install_probe(sig: c_int, handler: extern "C" fn(c_int)) -> bool {
            unsafe {
                libc::signal(sig, handler as libc::sighandler_t) != libc::SIG_ERR
            }
        }
        pub(super) fn unlink(path: *const core::ffi::c_char) {
            unsafe {
                let _ = libc::unlink(path);
            }
        }
        pub(super) fn reset_default(sig: c_int) {
            unsafe {
                let _ = libc::signal(sig, libc::SIG_DFL);
            }
        }
        pub(super) fn raise_current(sig: c_int) {
            unsafe {
                let _ = libc::raise(sig);
            }
        }
        pub(super) fn raise_test(sig: c_int) {
            unsafe {
                let _ = libc::raise(sig);
            }
        }
        pub(super) const SIGTERM: c_int = libc::SIGTERM;
        pub(super) const SIGINT: c_int = libc::SIGINT;
    }

    /// Apple（macOS/iOS）手写 ABI，字段与常量核对自本地 cargo registry 的
    /// `libc` crate `src/unix/bsd/apple/mod.rs` 与 `src/unix/bsd/mod.rs`：
    /// `struct sigaction { sighandler_t sa_sigaction; sigset_t sa_mask; c_int sa_flags; }`，
    /// `sigset_t = u32`，`sighandler_t = size_t`，`SA_NODEFER = 0x0010`。
    #[cfg(target_vendor = "apple")]
    mod sys {
        use core::ffi::{c_char, c_int};

        type SigSet = u32;
        type SigHandler = usize;

        const SIG_DFL: SigHandler = 0;
        const SA_NODEFER: c_int = 0x0010;

        #[repr(C)]
        struct SigAction {
            sa_sigaction: SigHandler,
            sa_mask: SigSet,
            sa_flags: c_int,
        }

        unsafe extern "C" {
            fn sigaction(sig: c_int, act: *const SigAction, oldact: *mut SigAction) -> c_int;
            #[link_name = "unlink"]
            fn c_unlink(path: *const c_char) -> c_int;
            fn raise(sig: c_int) -> c_int;
        }

        pub(super) fn install(sig: c_int, handler: extern "C" fn(c_int)) -> bool {
            let action = SigAction {
                sa_sigaction: handler as SigHandler,
                sa_mask: 0,
                sa_flags: SA_NODEFER,
            };
            unsafe { sigaction(sig, &action, core::ptr::null_mut()) == 0 }
        }
        pub(super) fn unlink(path: *const c_char) {
            unsafe {
                let _ = c_unlink(path);
            }
        }
        pub(super) fn reset_default(sig: c_int) {
            let action = SigAction {
                sa_sigaction: SIG_DFL,
                sa_mask: 0,
                sa_flags: 0,
            };
            unsafe {
                let _ = sigaction(sig, &action, core::ptr::null_mut());
            }
        }
        pub(super) fn raise_current(sig: c_int) {
            // SA_NODEFER 保证处理器执行期间该信号不被阻塞，恢复默认处置后立即终止。
            unsafe {
                let _ = raise(sig);
            }
        }
        pub(super) fn raise_test(sig: c_int) {
            unsafe {
                let _ = raise(sig);
            }
        }
        pub(super) const SIGTERM: c_int = 15;
        pub(super) const SIGINT: c_int = 2;
    }

    #[cfg(all(
        unix,
        not(target_os = "linux"),
        not(target_vendor = "apple"),
        not(target_family = "wasm")
    ))]
    mod sys {
        use core::ffi::{c_char, c_int};

        type SigHandler = Option<extern "C" fn(c_int)>;

        unsafe extern "C" {
            fn signal(sig: c_int, handler: SigHandler) -> SigHandler;
            #[link_name = "unlink"]
            fn c_unlink(path: *const c_char) -> c_int;
            fn raise(sig: c_int) -> c_int;
            fn kill(pid: c_int, sig: c_int) -> c_int;
            fn getpid() -> c_int;
        }

        pub(super) fn install(sig: c_int, handler: extern "C" fn(c_int)) -> bool {
            unsafe {
                let _ = signal(sig, Some(handler));
            }
            true
        }
        pub(super) fn unlink(path: *const c_char) {
            unsafe {
                let _ = c_unlink(path);
            }
        }
        pub(super) fn reset_default(sig: c_int) {
            unsafe {
                let _ = signal(sig, None);
            }
        }
        pub(super) fn raise_current(sig: c_int) {
            unsafe {
                let _ = kill(getpid(), sig);
            }
        }
        pub(super) fn raise_test(sig: c_int) {
            unsafe {
                let _ = raise(sig);
            }
        }
        pub(super) const SIGTERM: c_int = 15;
        pub(super) const SIGINT: c_int = 2;
    }

    static SENTINEL_PATH: AtomicPtr<c_char> = AtomicPtr::new(std::ptr::null_mut());
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    pub(crate) fn set_sentinel_path(path: &Path) {
        let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
            return;
        };
        let ptr = cpath.into_raw();
        let old = SENTINEL_PATH.swap(ptr, Ordering::AcqRel);
        // 旧指针不释放：信号处理器可能在任意线程无锁读取它；路径在进程内极少变化，
        // 保留到进程结束换取信号时刻绝不出现释放后读取。
        let _ = old;
        install();
    }

    pub(crate) fn clear_sentinel_path() {
        let old = SENTINEL_PATH.swap(std::ptr::null_mut(), Ordering::AcqRel);
        let _ = old;
    }

    pub(super) fn install() {
        if INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = sys::install(sys::SIGTERM, handle_terminate_signal);
        let _ = sys::install(sys::SIGINT, handle_terminate_signal);
    }

    extern "C" fn handle_terminate_signal(sig: c_int) {
        let ptr = SENTINEL_PATH.load(Ordering::Acquire);
        if !ptr.is_null() {
            sys::unlink(ptr);
        }
        // 恢复默认处置并重发同一信号：保持被信号终止的状态与原有退出语义。
        sys::reset_default(sig);
        sys::raise_current(sig);
    }

    pub(crate) fn raise_for_test(sig: c_int) {
        sys::raise_test(sig);
    }

    pub(crate) const SIGTERM_NUM: c_int = sys::SIGTERM;
}

#[cfg(all(unix, not(target_family = "wasm")))]
pub(crate) use imp::{
    SIGTERM_NUM, clear_sentinel_path, raise_for_test, set_sentinel_path,
};

/// Windows / wasm：保持既有平台退出钩子与非阻断启动，信号清理为无操作。
#[cfg(not(all(unix, not(target_family = "wasm"))))]
pub(crate) fn set_sentinel_path(_path: &std::path::Path) {}
#[cfg(not(all(unix, not(target_family = "wasm"))))]
pub(crate) fn clear_sentinel_path() {}
#[cfg(not(all(unix, not(target_family = "wasm"))))]
pub(crate) fn install() {}

#[cfg(test)]
#[path = "../../tests/unit/signal_cleanup_tests.rs"]
mod tests;
