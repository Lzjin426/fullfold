//! 防回退：Windows release 的桌面二进制必须是 GUI 子系统，否则双击会先弹一个控制台黑窗。
//!
//! Rust 的 crate 级 `windows_subsystem` inner attribute 只对**二进制 crate 入口**生效；
//! 写进 `lib.rs` 会被静默忽略。v0.1.0 正是因为它被留在 `lib.rs`、`main.rs` 里漏掉，
//! 导致 Windows 产物仍是 `IMAGE_SUBSYSTEM_WINDOWS_CUI (3)`。这里用纯文本断言把它钉住，
//! 任何平台跑 `cargo test -p fullfold-app` 都会拦住回退。

const APP_MAIN_RS: &str = include_str!("../src/main.rs");
const APP_LIB_RS: &str = include_str!("../src/lib.rs");
const CLI_MAIN_RS: &str = include_str!("../../cli/src/main.rs");

const SUBSYSTEM_ATTR: &str = "windows_subsystem = \"windows\"";

#[test]
fn desktop_binary_declares_gui_subsystem_at_crate_root() {
    let attr_line = APP_MAIN_RS
        .lines()
        .find(|line| line.contains(SUBSYSTEM_ATTR))
        .unwrap_or_else(|| {
            panic!("crates/app/src/main.rs 必须包含 `{SUBSYSTEM_ATTR}`，否则 Windows release 双击会弹控制台黑窗")
        });

    // 必须是 crate 级 inner attribute（`#![...]`），写成普通注释或放进函数体内都不生效。
    assert!(
        attr_line.trim_start().starts_with("#!["),
        "`{SUBSYSTEM_ATTR}` 必须是 crate 级 inner attribute，实际是: {attr_line:?}"
    );
    assert!(
        attr_line.contains("not(debug_assertions)"),
        "GUI 子系统应只在 release 生效，debug/cargo run 保留控制台方便看日志: {attr_line:?}"
    );
}

#[test]
fn library_crate_does_not_carry_the_subsystem_attribute() {
    // 留在 lib.rs 完全无效，只会误导后来者，必须清干净。
    assert!(
        !APP_LIB_RS.contains("windows_subsystem"),
        "crates/app/src/lib.rs 不该出现 `windows_subsystem`：该属性只对二进制入口生效，应放在 main.rs"
    );
}

#[test]
fn cli_binary_stays_a_console_app() {
    // fullfold-cli 是命令行工具，被脚本与 AI 代理调用，绝不能改成 GUI 子系统。
    assert!(
        !CLI_MAIN_RS.contains("windows_subsystem"),
        "crates/cli/src/main.rs 是命令行工具，绝不能声明 `windows_subsystem`"
    );
}
