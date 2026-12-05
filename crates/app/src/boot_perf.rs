//! 启动与帧节奏打点。
//!
//! 仅在设置 `FULLFOLD_PERF` 时输出，正常用户零开销：未设置时所有函数立即返回。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static ENABLED: OnceLock<bool> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();
static FIRST_FRAME: AtomicBool = AtomicBool::new(false);

/// 是否开启性能打点。
pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| std::env::var_os("FULLFOLD_PERF").is_some())
}

/// 记录进程起点；应在 `main` 第一行调用。
pub fn start() {
    let _ = START.get_or_init(Instant::now);
}

/// 自进程启动以来的毫秒数。
pub fn ms() -> u128 {
    START.get_or_init(Instant::now).elapsed().as_millis()
}

/// 输出一个启动阶段标记：`BOOT <name> <ms>`。
pub fn mark(name: &str) {
    if enabled() {
        println!("BOOT {name} {}ms", ms());
    }
}

/// 首个渲染帧标记，只输出一次。
pub fn first_frame() {
    if enabled() && !FIRST_FRAME.swap(true, Ordering::Relaxed) {
        println!("BOOT first_frame {}ms", ms());
    }
}
