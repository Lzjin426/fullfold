//! Unix SIGTERM/SIGINT 哨兵清理回归：跨平台编译静态守卫 + Unix 子进程实测信号终止。

use super::*;

#[::core::prelude::v1::test]
fn signal_cleanup_handler_uses_only_signal_safe_operations() {
    let source = include_str!("../../src/platform/signal_cleanup.rs");
    let start = source
        .find("extern \"C\" fn handle_terminate_signal")
        .expect("缺少信号处理器");
    let end = source[start..]
        .find("fn raise_for_test")
        .expect("缺少测试辅助函数")
        + start;
    let handler = &source[start..end];
    assert!(handler.contains("SENTINEL_PATH.load"));
    assert!(handler.contains("sys::unlink"));
    for forbidden in ["Mutex", "lock(", "Vec", "String", "format!", "CString"] {
        assert!(!handler.contains(forbidden), "handler 不得使用 {forbidden}");
    }
    assert!(source.contains("sys::SIGTERM"));
    assert!(source.contains("sys::SIGINT"));
    assert!(source.contains("clear_sentinel_path"));
    assert!(source.contains("set_sentinel_path"));
    // macOS 等 Apple Unix 必须用 sigaction + SA_NODEFER 安装处理器，避免
    // 处理器内重发 SIGTERM 仍被阻塞而延迟投递，控制流走到 exit(97)。
    assert!(source.contains("target_vendor = \"apple\""));
    assert!(source.contains("SA_NODEFER"));
    assert!(source.contains("const SA_NODEFER: c_int = 0x0010;"));
    assert!(source.contains("fn sigaction(sig: c_int, act: *const SigAction"));
    assert!(source.contains("sa_sigaction: SigHandler"));
    assert!(source.contains("sa_mask: SigSet"));
    assert!(source.contains("sa_flags: c_int"));
}

#[cfg(not(all(unix, not(target_family = "wasm"))))]
#[::core::prelude::v1::test]
fn non_unix_signal_cleanup_is_noop() {
    set_sentinel_path(std::path::Path::new("example.sentinel"));
    install();
    clear_sentinel_path();
}

#[cfg(all(unix, not(target_family = "wasm")))]
#[::core::prelude::v1::test]
fn sigterm_removes_registered_sentinel_and_terminates_by_signal() {
    const CHILD_ENV: &str = "FULLFOLD_SIGNAL_CLEANUP_TEST_CHILD";
    if let Ok(path) = std::env::var(CHILD_ENV) {
        let path = std::path::PathBuf::from(path);
        set_sentinel_path(&path);
        std::fs::write(&path, b"pid=1\n").expect("写测试哨兵");
        raise_for_test(SIGTERM_NUM);
        // 处理器必须保留原有 SIGTERM 终止语义；若 raise 返回则测试失败。
        std::process::exit(97);
    }

    let tmp = tempfile::tempdir().unwrap();
    let sentinel = tmp.path().join("running.sentinel");
    let exe = std::env::current_exe().unwrap();
    let test_name =
        "platform::signal_cleanup::tests::sigterm_removes_registered_sentinel_and_terminates_by_signal";
    let status = std::process::Command::new(exe)
        .args([test_name, "--exact", "--nocapture"])
        .env(CHILD_ENV, &sentinel)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("启动信号子进程");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        status.signal(),
        Some(SIGTERM_NUM),
        "正常终止信号语义必须保留，status={status:?}"
    );
    assert!(!sentinel.exists(), "SIGTERM 处理器必须删除 running.sentinel");
}
