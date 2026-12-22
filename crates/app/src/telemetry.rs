//! 桌面端匿名每日使用统计运行时。
//!
//! 硬性隔离在生成/读取随机 ID 与发起请求之前完成：开发版、单测、wasm、CI、
//! devtools/隔离测试环境、`DO_NOT_TRACK`、`FULLFOLD_NO_TELEMETRY` 与关闭设置开关
//! 一律零上报、零写文件。上报完全在独立后台线程里静默执行，永不弹错、不阻塞启动或退出。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// 启动后首次补报延迟。
pub const START_DELAY: Duration = Duration::from_secs(10);
/// 之后低频补报间隔：仅当计数相对上次成功上报有增长才真正发请求。
pub const REPORT_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// 短超时：断网或服务端异常时 5 秒内放弃，绝不拖慢进程退出。
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
/// 上报请求 User-Agent。
pub const USER_AGENT: &str = "Fullfold-Telemetry/1";

/// 影响遥测开关的全部环境/构建输入（纯数据，便于单测覆盖每一条硬拦截）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateInputs {
    pub debug_build: bool,
    pub dev_edition: bool,
    pub test_build: bool,
    pub wasm_target: bool,
    pub settings_enabled: bool,
    pub ci: Option<String>,
    pub devtools: Option<String>,
    pub isolated: Option<String>,
    pub test_library: Option<String>,
    pub do_not_track: Option<String>,
    pub no_telemetry: Option<String>,
    pub fake: Option<String>,
    pub showcase: Option<String>,
    pub demo_lib: Option<String>,
    pub perf: Option<String>,
}

fn opt_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn switch_on(value: &Option<String>) -> bool {
    matches!(value, Some(raw) if {
        let trimmed = raw.trim();
        !trimmed.is_empty() && trimmed != "0"
    })
}

impl GateInputs {
    /// 从当前进程环境与编译期身份收集开关输入。
    pub fn from_process(settings_enabled: bool) -> Self {
        let compiled_dev = matches!(option_env!("FULLFOLD_DEV_EDITION"), Some("1"));
        Self {
            debug_build: cfg!(debug_assertions),
            dev_edition: crate::edition::current().is_dev() || compiled_dev,
            test_build: cfg!(test),
            wasm_target: cfg!(target_family = "wasm"),
            settings_enabled,
            ci: opt_env("CI"),
            devtools: opt_env("FULLFOLD_DEVTOOLS"),
            isolated: opt_env("FULLFOLD_ISOLATED"),
            test_library: opt_env("FULLFOLD_TEST_LIBRARY"),
            do_not_track: opt_env("DO_NOT_TRACK"),
            no_telemetry: opt_env("FULLFOLD_NO_TELEMETRY"),
            fake: opt_env("FULLFOLD_FAKE"),
            showcase: opt_env("FULLFOLD_SHOWCASE_SCENE"),
            demo_lib: opt_env("FULLFOLD_DEMO_LIB"),
            perf: opt_env("FULLFOLD_PERF"),
        }
    }
}

/// 是否允许匿名统计（所有红线集中在此一处裁决）。
pub fn should_collect(inputs: &GateInputs) -> bool {
    if inputs.debug_build
        || inputs.dev_edition
        || inputs.test_build
        || inputs.wasm_target
        || !inputs.settings_enabled
    {
        return false;
    }
    for flag in [
        &inputs.ci,
        &inputs.devtools,
        &inputs.isolated,
        &inputs.test_library,
        &inputs.do_not_track,
        &inputs.no_telemetry,
        &inputs.fake,
        &inputs.showcase,
        &inputs.demo_lib,
        &inputs.perf,
    ] {
        if switch_on(flag) {
            return false;
        }
    }
    true
}

/// 当前系统短名（与服务端白名单一致）。
pub fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// 当前 CPU 架构短名（与服务端白名单一致）。
pub fn current_arch() -> &'static str {
    std::env::consts::ARCH
}

/// 当前界面语言短名。
pub fn current_locale() -> &'static str {
    match crate::i18n::lang() {
        crate::i18n::Lang::En => "en",
        crate::i18n::Lang::ZhCn => "zh-CN",
    }
}

/// 构造上报 JSON（只含服务端 schema 允许的字段；绝不携带内容、路径、URL、标题或 IP）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn build_payload(
    store: &fullfold_core::telemetry::TelemetryStore,
) -> serde_json::Value {
    serde_json::json!({
        "day": store.day,
        "install_id": store.install_id,
        "version": env!("CARGO_PKG_VERSION"),
        "os": current_os(),
        "arch": current_arch(),
        "locale": current_locale(),
        "counts": &store.counts,
    })
}

/// 保留默认上报地址字面量供发版成品自检直接检出；避免 LTO 把字面量折叠进立即数。
#[cfg(not(target_family = "wasm"))]
#[used]
#[unsafe(no_mangle)]
pub static FULLFOLD_TELEMETRY_ENDPOINT_ANCHOR: &str =
    fullfold_core::telemetry::DEFAULT_ENDPOINT;

/// 上报地址：环境变量 `FULLFOLD_TELEMETRY_ENDPOINT` 优先，否则默认自有域名。
#[cfg(not(target_family = "wasm"))]
pub fn endpoint_url() -> String {
    std::env::var(fullfold_core::telemetry::ENDPOINT_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fullfold_core::telemetry::DEFAULT_ENDPOINT.to_string())
}

/// 仅允许 HTTPS；本地回环 HTTP 供测试覆盖。
pub fn endpoint_allowed(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("https") {
        return true;
    }
    if !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

#[cfg(not(target_family = "wasm"))]
fn post_body(endpoint: &str, body: &str) -> bool {
    if !endpoint_allowed(endpoint) {
        return false;
    }
    let agent = fullfold_core::net::agent_with_timeouts(HTTP_TIMEOUT, HTTP_TIMEOUT, 2);
    match agent
        .post(endpoint)
        .set("Content-Type", "application/json")
        .set("User-Agent", USER_AGENT)
        .send_string(body)
    {
        Ok(response) => (200..300).contains(&response.status()),
        Err(_) => false,
    }
}

#[cfg(not(target_family = "wasm"))]
fn telemetry_path() -> Option<std::path::PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join(fullfold_core::telemetry::TELEMETRY_FILE))
}

#[cfg(not(target_family = "wasm"))]
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

#[cfg(not(target_family = "wasm"))]
static GLOBAL: OnceLock<Mutex<Option<Session>>> = OnceLock::new();

#[cfg(not(target_family = "wasm"))]
struct Session {
    path: std::path::PathBuf,
    store: fullfold_core::telemetry::TelemetryStore,
    cancel: Arc<AtomicBool>,
    generation: u64,
}

#[cfg(not(target_family = "wasm"))]
impl Session {
    fn open(path: std::path::PathBuf, day: &str, count_open: bool) -> Option<Self> {
        if !fullfold_core::telemetry::is_valid_day(day) {
            return None;
        }
        let mut store = fullfold_core::telemetry::TelemetryStore::load_or_create(&path, day);
        if count_open {
            store.counts.increment("app_open");
            let _ = store.save(&path);
        }
        Some(Self {
            path,
            store,
            cancel: Arc::new(AtomicBool::new(false)),
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
        })
    }

    fn increment(&mut self, key: &str, day: &str) {
        self.store.rotate_to(day);
        if self.store.counts.increment(key) && self.store.save(&self.path).is_err() {
            // 落盘失败保持静默：统计是尽力而为的旁路能力，绝不影响业务。
        }
    }

    fn disable(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        let _ = fullfold_core::telemetry::TelemetryStore::delete(&self.path);
    }

    /// 有增量才调用 `post`；成功后记录已上报快照，重复调用不会重复发送旧增量。
    /// 测试可注入指定日期，避免跨日时断言被真实时钟的 UTC 日期归零。
    #[cfg(test)]
    fn report_once<F>(&mut self, day: &str, post: F) -> bool
    where
        F: FnOnce(&str) -> bool,
    {
        self.store.rotate_to(day);
        if !self.store.should_report() {
            return false;
        }
        let sent = self.store.counts.clone();
        let body = build_payload(&self.store).to_string();
        if !post(&body) {
            return false;
        }
        self.store.mark_reported(&sent);
        let _ = self.store.save(&self.path);
        true
    }
}

#[cfg(not(target_family = "wasm"))]
fn global() -> &'static Mutex<Option<Session>> {
    GLOBAL.get_or_init(|| Mutex::new(None))
}

#[cfg(not(target_family = "wasm"))]
fn lock_global() -> MutexGuard<'static, Option<Session>> {
    global().lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 可取消等待：关闭统计后 250ms 内后台线程就能醒来退出（进程退出也无需等待线程）。
#[cfg(not(target_family = "wasm"))]
fn sleep_cancellable(duration: Duration, cancel: &AtomicBool) -> bool {
    let deadline = std::time::Instant::now() + duration;
    while std::time::Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(250)));
    }
    !cancel.load(Ordering::Relaxed)
}

#[cfg(not(target_family = "wasm"))]
fn session_current(generation: u64) -> bool {
    let guard = lock_global();
    guard.as_ref().is_some_and(|session| {
        session.generation == generation && !session.cancel.load(Ordering::Relaxed)
    })
}

#[cfg(not(target_family = "wasm"))]
fn attempt_report(generation: u64) {
    let prepared = {
        let mut guard = lock_global();
        let Some(session) = guard.as_mut() else {
            return;
        };
        if session.generation != generation || session.cancel.load(Ordering::Relaxed) {
            return;
        }
        session.store.rotate_to(&fullfold_core::telemetry::today_utc());
        if !session.store.should_report() {
            return;
        }
        (
            session.generation,
            session.store.day.clone(),
            session.store.counts.clone(),
            session.path.clone(),
            build_payload(&session.store).to_string(),
        )
    };
    let (generation, day, sent, path, body) = prepared;
    let endpoint = endpoint_url();
    if !post_body(&endpoint, &body) {
        return;
    }
    let mut guard = lock_global();
    let Some(session) = guard.as_mut() else {
        return;
    };
    // 上报期间用户可能关闭统计、重新开启（新 generation）或跨天：只有同一会话同一
    // 日期才回写已上报快照，绝不把旧会话的结果污染到新 ID 上。
    if session.generation == generation
        && !session.cancel.load(Ordering::Relaxed)
        && session.store.day == day
    {
        session.store.mark_reported(&sent);
        let _ = session.store.save(&path);
    }
}

#[cfg(not(target_family = "wasm"))]
fn spawn_worker(generation: u64, cancel: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new()
        .name("fullfold-telemetry".into())
        .spawn(move || {
            if !sleep_cancellable(START_DELAY, &cancel) {
                return;
            }
            while session_current(generation) {
                attempt_report(generation);
                if !sleep_cancellable(REPORT_INTERVAL, &cancel) {
                    return;
                }
            }
        });
}

/// 应用启动时调用：先过红线闸门，通过后本地 `app_open + 1` 并启动约 10 秒后的后台补报。
#[cfg(not(target_family = "wasm"))]
pub fn start_on_launch(settings_enabled: bool) {
    start_internal(settings_enabled, true);
}

#[cfg(not(target_family = "wasm"))]
fn start_internal(settings_enabled: bool, count_open: bool) {
    let inputs = GateInputs::from_process(settings_enabled);
    if !should_collect(&inputs) {
        return;
    }
    let Some(path) = telemetry_path() else {
        return;
    };
    let day = fullfold_core::telemetry::today_utc();
    let mut guard = lock_global();
    if guard.is_some() {
        return;
    }
    let Some(session) = Session::open(path, &day, count_open) else {
        return;
    };
    let generation = session.generation;
    let cancel = session.cancel.clone();
    guard.replace(session);
    drop(guard);
    spawn_worker(generation, cancel);
}

/// 业务路径轻量计数（未知键与未启用时无操作、零磁盘写入）。
#[cfg(not(target_family = "wasm"))]
pub fn increment(key: &str) {
    let mut guard = lock_global();
    let Some(session) = guard.as_mut() else {
        return;
    };
    if session.cancel.load(Ordering::Relaxed) {
        return;
    }
    let day = fullfold_core::telemetry::today_utc();
    session.increment(key, &day);
}

/// 设置页开关即时生效：关闭立即删除本地 `telemetry.json` 并取消待发送任务。
#[cfg(not(target_family = "wasm"))]
pub fn set_enabled(enabled: bool) {
    if enabled {
        start_internal(true, false);
        return;
    }
    let mut guard = lock_global();
    if let Some(mut session) = guard.take() {
        session.disable();
    }
    drop(guard);
    if let Some(path) = telemetry_path() {
        let _ = fullfold_core::telemetry::TelemetryStore::delete(&path);
        let _ = fullfold_core::telemetry::TelemetryStore::delete(&path.with_extension("json.tmp"));
    }
}

#[cfg(target_family = "wasm")]
pub fn start_on_launch(_settings_enabled: bool) {}

#[cfg(target_family = "wasm")]
pub fn increment(_key: &str) {}

#[cfg(target_family = "wasm")]
pub fn set_enabled(_enabled: bool) {}

#[cfg(all(test, not(target_family = "wasm")))]
#[path = "../tests/unit/telemetry_tests.rs"]
mod tests;
