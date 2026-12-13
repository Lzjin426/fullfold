//! 启动与帧节奏打点。
//!
//! 仅在设置 `FULLFOLD_PERF` 时输出，正常用户零开销：未设置时所有函数立即返回。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use web_time::Instant;

static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static FIRST_FRAME: AtomicBool = AtomicBool::new(false);

// 长文首次打开：0 空闲 / 1 已开始计时 / 2 正文已就绪 / 3 已排定首帧回调。
static ARTICLE_PHASE: AtomicU8 = AtomicU8::new(0);
static ARTICLE_BYTES: AtomicUsize = AtomicUsize::new(0);
static ARTICLE_START: Mutex<Option<Instant>> = Mutex::new(None);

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

/// 长文首次打开开始计时（切到文章的瞬间）。
pub fn article_open_begin() {
    if !enabled() {
        return;
    }
    *ARTICLE_START.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    ARTICLE_BYTES.store(0, Ordering::Relaxed);
    ARTICLE_PHASE.store(1, Ordering::Relaxed);
}

/// 正文提交完成（文本布局与绘制尚未发生）。非文章或空正文直接作废本次计时。
pub fn article_open_content_ready(bytes: usize) {
    if !enabled() || ARTICLE_PHASE.load(Ordering::Relaxed) != 1 {
        return;
    }
    if bytes == 0 {
        ARTICLE_PHASE.store(0, Ordering::Relaxed);
        return;
    }
    ARTICLE_BYTES.store(bytes, Ordering::Relaxed);
    ARTICLE_PHASE.store(2, Ordering::Relaxed);
}

/// 渲染末尾调用：若正文已提交且尚未排定回调，取回计时起点；
/// 调用方应在「含正文的首帧」渲染完成后调用 [`article_open_emit`] 落点。
pub fn article_open_take_ready() -> Option<(Instant, usize)> {
    if !enabled() {
        return None;
    }
    if ARTICLE_PHASE
        .compare_exchange(2, 3, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return None;
    }
    let started = {
        let guard = ARTICLE_START.lock().unwrap_or_else(|e| e.into_inner());
        (*guard)?
    };
    Some((started, ARTICLE_BYTES.load(Ordering::Relaxed)))
}

/// 含正文的首帧渲染完成后输出 `ARTICLE_FIRST_OPEN_MS <ms> bytes=<n>`（仅一次）。
pub fn article_open_emit(started: Instant, bytes: usize) {
    if !enabled() {
        return;
    }
    ARTICLE_PHASE.store(0, Ordering::Relaxed);
    println!(
        "ARTICLE_FIRST_OPEN_MS {:.1}ms bytes={bytes}",
        started.elapsed().as_secs_f64() * 1000.0
    );
}
