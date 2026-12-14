//! 桌面二进制入口：界面与全部逻辑在 `fullfold-app` 库中，网页演示版共用同一套代码。

// Windows release（含开发版 release 构建）必须用 GUI 子系统：否则双击会附带控制台黑窗。
// crate 级 inner attribute 只对二进制入口生效，写到 `lib.rs` 完全无效；debug/cargo run 保留
// 控制台方便看日志。`crates/app/tests/windows_subsystem_entry.rs` 守住这处不被再次挪走。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_family = "wasm"))]
fn main() {
    fullfold_app::run_desktop();
}

#[cfg(target_family = "wasm")]
fn main() {}
