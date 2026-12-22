//! wasm 启动安全静态守卫：确保网页演示运行路径绝不调用 std::env::temp_dir / 本地日志 / 哨兵文件系统。

fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let a = source.find(start).unwrap_or_else(|| panic!("缺少标记：{start}"));
    let rest = &source[a..];
    let b = rest
        .find(end)
        .unwrap_or_else(|| panic!("缺少结束标记：{end}"));
    &rest[..b]
}

#[::core::prelude::v1::test]
fn logging_wasm_paths_never_resolve_environment_or_filesystem() {
    let logging = include_str!("../../src/logging.rs").replace("\r\n", "\n");
    let resolve = between(
        &logging,
        "pub(crate) fn resolve_dir(_explicit: Option<OsString>) -> PathBuf {",
        "/// 解析日志目录：显式覆盖",
    );
    for forbidden in ["temp_dir", "var_os", "fs::", "OpenOptions", "PathBuf::from"] {
        assert!(!resolve.contains(forbidden), "wasm resolve_dir 不得调用 {forbidden}");
    }
    let log_dir = between(
        &logging,
        "pub(crate) fn log_dir() -> PathBuf {",
        "/// 当前生效的日志目录",
    );
    for forbidden in ["temp_dir", "var_os", "fs::", "resolve_dir"] {
        assert!(!log_dir.contains(forbidden), "wasm log_dir 不得调用 {forbidden}");
    }
    assert!(logging.contains("#[cfg(target_family = \"wasm\")]\npub(crate) fn install() {}"));
    assert!(logging.contains("#[cfg(target_family = \"wasm\")]\npub(crate) fn line(_level: &str, _message: &str) {}"));
    // 真正解析 temp_dir 的桌面实现必须留在非 wasm 分支。
    let desktop = between(&logging, "pub(crate) fn resolve_dir(explicit:", "/// wasm 下日志目录为空路径");
    assert!(desktop.contains("std::env::temp_dir()"));
}

#[::core::prelude::v1::test]
fn crash_lifecycle_is_stubbed_for_wasm_without_fs_or_locks() {
    let crash = include_str!("../../src/crash_report.rs").replace("\r\n", "\n");
    let stub = between(&crash, "/// wasm 网页演示无本地日志/哨兵", "/// 初始化本次会话的版本元数据");
    for needed in [
        "pub(crate) fn init_metadata()",
        "pub(crate) fn set_library_path",
        "pub(crate) fn set_library_title",
        "pub(crate) fn store_pending",
        "pub(crate) fn take_pending",
        "pub(crate) fn begin_session",
        "pub(crate) fn end_session",
        "pub(crate) fn mark_running",
        "pub(crate) fn clear_last_crash",
        "pub(crate) fn record_panic",
    ] {
        assert!(stub.contains(needed), "wasm 缺少 no-op：{needed}");
    }
    for forbidden in ["fs::", "File", "Mutex", "create_dir_all", "remove_file", "write_last_crash_at", "log_dir"] {
        assert!(!stub.contains(forbidden), "wasm stub 不得引用 {forbidden}");
    }
    // 桌面生命周期入口明确带非 wasm 门控。
    assert!(crash.contains("#[cfg(not(target_family = \"wasm\"))]\npub(crate) fn begin_session"));
    assert!(crash.contains("#[cfg(not(target_family = \"wasm\"))]\npub(crate) fn end_session"));
    assert!(crash.contains("#[cfg(not(target_family = \"wasm\"))]\npub(crate) fn mark_running"));
    assert!(crash.contains("#[cfg(not(target_family = \"wasm\"))]\npub(crate) fn record_panic"));
}

#[::core::prelude::v1::test]
fn wasm_call_sites_never_touch_log_dir_or_sentinel() {
    let startup = include_str!("../../src/app/startup.rs").replace("\r\n", "\n");
    assert!(startup.contains("#[cfg(not(target_family = \"wasm\"))]\n        crash_report::mark_running"));
    assert!(startup.contains("#[cfg(not(target_family = \"wasm\"))]\n            crash_report::end_session"));
    let exit_guard = include_str!("../../src/app/exit_guard.rs").replace("\r\n", "\n");
    assert!(exit_guard.contains("#[cfg(not(target_family = \"wasm\"))]\n        crate::crash_report::end_session"));
    let window_state = include_str!("../../src/app/window_state.rs").replace("\r\n", "\n");
    assert!(window_state.contains("#[cfg(not(target_family = \"wasm\"))]\n        crash_report::end_session"));
    let session_end = include_str!("../../src/app/session_end.rs").replace("\r\n", "\n");
    assert!(session_end.contains("#[cfg(not(target_family = \"wasm\"))]\n            crate::crash_report::end_session"));
    let library = include_str!("../../src/app/library.rs").replace("\r\n", "\n");
    assert!(library.contains("#[cfg(not(target_family = \"wasm\"))]\n        {\n            crash_report::set_library_path"));
    let log_actions = include_str!("../../src/app/log_actions.rs").replace("\r\n", "\n");
    let wasm_open_log = between(
        &log_actions,
        "#[cfg(target_family = \"wasm\")]\n    pub fn open_log_folder",
        "/// 打开日志文件夹",
    );
    for forbidden in ["log_dir", "fs::", "open_path"] {
        assert!(!wasm_open_log.contains(forbidden), "wasm open_log_folder 不得调用 {forbidden}");
    }
}

#[::core::prelude::v1::test]
fn unix_signal_cleanup_is_wired_and_async_signal_safe() {
    let cleanup = include_str!("../../src/platform/signal_cleanup.rs").replace("\r\n", "\n");
    let handler = between(
        &cleanup,
        "extern \"C\" fn handle_terminate_signal",
        "pub(super) fn raise_for_test",
    );
    for needed in ["SENTINEL_PATH.load", "sys::unlink", "reset_default", "raise_current"] {
        assert!(handler.contains(needed), "信号处理器缺少：{needed}");
    }
    for forbidden in ["Mutex", "Vec", "String", "format!", "CString", "lock("] {
        assert!(!handler.contains(forbidden), "信号处理器不得使用 {forbidden}");
    }
    for needed in ["sys::SIGTERM", "sys::SIGINT", "AtomicPtr", "Ordering::Acquire", "libc::unlink"] {
        assert!(cleanup.contains(needed), "信号清理缺少：{needed}");
    }
    let crash = include_str!("../../src/crash_report.rs").replace("\r\n", "\n");
    assert!(crash.contains("signal_cleanup::set_sentinel_path"));
    assert!(crash.contains("signal_cleanup::clear_sentinel_path"));
}
