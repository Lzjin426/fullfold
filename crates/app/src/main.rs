//! 桌面二进制入口：界面与全部逻辑在 `fullfold-app` 库中，网页演示版共用同一套代码。

#[cfg(not(target_family = "wasm"))]
fn main() {
    fullfold_app::run_desktop();
}

#[cfg(target_family = "wasm")]
fn main() {}
