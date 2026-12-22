//! 启动闪退兜底与可选上报：轻量运行哨兵、panic 脱敏摘要与手动提交。
//!
//! 路线 B（零线上 Worker 改动）：复用现有 `feedback-api.fullfold.xyz` 通道，客户端提交
//! `kind = bug`，描述首行自动带 `[Crash]` 前缀（Worker 以首行生成标题）；绝不写入本地
//! 「我的反馈」追踪列表，也绝不在用户点击前静默上传。
//!
//! TODO(route A): 若反馈 Worker 后续增加 `kind = "crash"` 与独立「闪退」标签，可把
//! `FeedbackKind::Bug` 切换为 crash 并移除 `[Crash]` 标题前缀约定。

#[cfg(not(target_family = "wasm"))]
use std::fs::{self, File};
#[cfg(not(target_family = "wasm"))]
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
#[cfg(not(target_family = "wasm"))]
use std::sync::{Mutex, OnceLock};

use crate::feedback::{
    CreateFeedbackRequest, CreatedFeedback, FeedbackApi, FeedbackError, FeedbackKind,
    validate_request,
};
pub(crate) use crate::crash_scrub::{
    MAX_MESSAGE_CHARS, ScrubContext, clean_capped, sanitize_location, sanitize_message,
    sanitize_thread,
};
#[cfg(test)]
pub(crate) use crate::crash_scrub::MAX_THREAD_CHARS;

/// 正常运行哨兵文件名（位于日志目录）。
pub(crate) const SENTINEL_FILE: &str = "running.sentinel";
/// 脱敏崩溃摘要文件名（位于日志目录）。
pub(crate) const CRASH_FILE: &str = "last_crash.json";
/// 崩溃图标/描述标题前缀（与普通反馈区分）。
pub(crate) const CRASH_TITLE_PREFIX: &str = "[Crash]";
const MAX_OTHER_CHARS: usize = 200;

/// 脱敏后的崩溃摘要（仅 6 个字段，绝不含图库路径/文件名/正文/环境变量）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CrashRecord {
    pub app_version: String,
    pub os_version: String,
    pub thread: String,
    pub location: String,
    pub sanitized_message: String,
    pub timestamp: String,
}

#[cfg(not(target_family = "wasm"))]
static SESSION_META: OnceLock<(String, String)> = OnceLock::new();
#[cfg(not(target_family = "wasm"))]
static LIBRARY_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
#[cfg(not(target_family = "wasm"))]
static LIBRARY_TITLE: Mutex<Option<String>> = Mutex::new(None);
#[cfg(not(target_family = "wasm"))]
static PENDING_CRASH: Mutex<Option<CrashRecord>> = Mutex::new(None);

/// wasm 网页演示无本地日志/哨兵/崩溃文件，所有生命周期入口均为纯 no-op。
#[cfg(target_family = "wasm")]
pub(crate) fn init_metadata() {}
#[cfg(target_family = "wasm")]
pub(crate) fn set_library_path(_root: Option<PathBuf>) {}
#[cfg(target_family = "wasm")]
pub(crate) fn set_library_title(_title: Option<String>) {}
#[cfg(target_family = "wasm")]
pub(crate) fn store_pending(_record: Option<CrashRecord>) {}
#[cfg(target_family = "wasm")]
pub(crate) fn take_pending() -> Option<CrashRecord> {
    None
}
#[cfg(target_family = "wasm")]
pub(crate) fn begin_session(_dir: &Path) -> Option<CrashRecord> {
    None
}
#[cfg(target_family = "wasm")]
pub(crate) fn end_session(_dir: &Path) {}
#[cfg(target_family = "wasm")]
pub(crate) fn mark_running(_dir: &Path) {}
#[cfg(target_family = "wasm")]
pub(crate) fn clear_last_crash(_dir: &Path) {}
#[cfg(target_family = "wasm")]
pub(crate) fn record_panic(_dir: &Path, _info: &PanicHookInfo<'_>) {}

/// 初始化本次会话的版本元数据（供 panic 钩子使用，避免崩溃时再探测系统）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn init_metadata() {
    let _ = SESSION_META.set((
        crate::version::display(),
        crate::platform::system_info::os_version_string(),
    ));
}

#[cfg(not(target_family = "wasm"))]
fn session_meta() -> (String, String) {
    init_metadata();
    SESSION_META
        .get()
        .cloned()
        .unwrap_or_else(|| (crate::version::display(), String::new()))
}

/// 登记当前图库根路径（只用于脱敏替换，不落盘）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn set_library_path(root: Option<PathBuf>) {
    if let Ok(mut guard) = LIBRARY_PATH.lock() {
        *guard = root;
    }
}

/// 登记当前图库名称（只用于脱敏替换，不落盘）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn set_library_title(title: Option<String>) {
    if let Ok(mut guard) = LIBRARY_TITLE.lock() {
        *guard = title.filter(|value| !value.trim().is_empty());
    }
}

#[cfg(not(target_family = "wasm"))]
fn current_scrub_context() -> ScrubContext {
    let mut extra = Vec::new();
    if let Ok(guard) = LIBRARY_PATH.lock()
        && let Some(path) = guard.as_ref()
    {
        extra.push(path.display().to_string());
    }
    extra.push(crate::logging::log_dir().display().to_string());
    if let Some(dir) = crate::settings::config_dir() {
        extra.push(dir.display().to_string());
    }
    let mut ctx = ScrubContext::from_system(extra);
    if let Ok(guard) = LIBRARY_TITLE.lock()
        && let Some(title) = guard.as_ref()
    {
        ctx.user_names.push(title.clone());
    }
    ctx
}

/// 保存/取走本次启动待展示的崩溃摘要（连续崩溃只保留最近一次）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn store_pending(record: Option<CrashRecord>) {
    if let Ok(mut guard) = PENDING_CRASH.lock() {
        *guard = record;
    }
}

/// 取走本次启动待展示的崩溃摘要；取走后不再重复弹卡。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn take_pending() -> Option<CrashRecord> {
    PENDING_CRASH.lock().ok()?.take()
}

/// 启动时准备会话：读取上次残留的 `last_crash.json` 或哨兵，清理旧标记并写入本次哨兵。
///
/// 正常上次退出时哨兵已删除且无崩溃文件 → 返回 `None`（零误报）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn begin_session_with(
    dir: &Path,
    app_version: &str,
    os_version: &str,
    timestamp: &str,
) -> Option<CrashRecord> {
    let crash_path = dir.join(CRASH_FILE);
    let sentinel_path = dir.join(SENTINEL_FILE);
    let had_crash = crash_path.is_file();
    let had_sentinel = sentinel_path.exists();
    let pending = if had_crash {
        Some(read_last_crash_at(dir).unwrap_or_else(|| {
            generic_record(
                app_version,
                os_version,
                "检测到上次异常退出记录（内容不可读）",
                timestamp,
            )
        }))
    } else if had_sentinel {
        Some(generic_record(
            app_version,
            os_version,
            "上次运行未正常退出（未捕获到 Rust panic 信息）",
            timestamp,
        ))
    } else {
        None
    };
    let _ = fs::remove_file(&crash_path);
    let _ = fs::remove_file(&sentinel_path);
    let _ = write_sentinel(dir);
    pending
}

/// 使用当前应用身份/系统版本/脱敏上下文准备会话。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn begin_session(dir: &Path) -> Option<CrashRecord> {
    init_metadata();
    let (app_version, os_version) = session_meta();
    begin_session_with(
        dir,
        &app_version,
        &os_version,
        &crate::logging::timestamp_utc(),
    )
}

/// 正常退出：删除本次运行的哨兵文件（幂等，失败静默），并注销信号清理目标。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn end_session(dir: &Path) {
    let _ = fs::remove_file(dir.join(SENTINEL_FILE));
    crate::platform::signal_cleanup::clear_sentinel_path();
}

/// 主窗重新打开（如 macOS 关窗到 Dock 后再点开）时恢复哨兵。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn mark_running(dir: &Path) {
    let _ = write_sentinel(dir);
}

#[cfg(not(target_family = "wasm"))]
fn write_sentinel(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let payload = format!(
        "pid={}\nstarted={}\n",
        std::process::id(),
        crate::logging::timestamp_utc()
    );
    let sentinel = dir.join(SENTINEL_FILE);
    // Unix 信号处理器只做 async-signal-safe unlink，此处预先登记路径并安装 SIGTERM/SIGINT。
    crate::platform::signal_cleanup::set_sentinel_path(&sentinel);
    atomic_write(&sentinel, payload.as_bytes())
}

/// 仅用于启动时清理上一次会话的残留标记（当前会话哨兵另由 `end_session` 管理）。
#[cfg(not(target_family = "wasm"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn clear_last_crash(dir: &Path) {
    let _ = fs::remove_file(dir.join(CRASH_FILE));
}

#[cfg(not(target_family = "wasm"))]
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let unique = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("last_crash.json");
    let tmp = path.with_file_name(format!(
        ".{filename}.{}.{unique}.tmp",
        std::process::id()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&tmp, path) {
        // Windows 的 rename 不能覆盖已存在目标：退化为先删旧文件再改名，保证最新摘要落盘。
        if fs::remove_file(path).is_ok() && fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

/// 原子写入 `last_crash.json`（只保留最近一次崩溃）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn write_last_crash_at(dir: &Path, record: &CrashRecord) -> std::io::Result<()> {
    let normalized = normalized_record(record.clone());
    let value = serde_json::json!({
        "app_version": normalized.app_version,
        "os_version": normalized.os_version,
        "thread": normalized.thread,
        "location": normalized.location,
        "sanitized_message": normalized.sanitized_message,
        "timestamp": normalized.timestamp,
    });
    let json = serde_json::to_vec(&value).map_err(std::io::Error::other)?;
    atomic_write(&dir.join(CRASH_FILE), &json)
}

/// 读取并规范化 `last_crash.json`；缺失或损坏返回 `None`。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn read_last_crash_at(dir: &Path) -> Option<CrashRecord> {
    let bytes = fs::read(dir.join(CRASH_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let object = value.as_object()?;
    let field = |key: &str| {
        object
            .get(key)
            .and_then(|item| item.as_str())
            .unwrap_or("")
            .to_string()
    };
    Some(normalized_record(CrashRecord {
        app_version: field("app_version"),
        os_version: field("os_version"),
        thread: field("thread"),
        location: field("location"),
        sanitized_message: field("sanitized_message"),
        timestamp: field("timestamp"),
    }))
}

#[cfg(not(target_family = "wasm"))]
fn normalized_record(mut record: CrashRecord) -> CrashRecord {
    record.app_version = clean_capped(&record.app_version, MAX_OTHER_CHARS);
    record.os_version = clean_capped(&record.os_version, MAX_OTHER_CHARS);
    record.thread = sanitize_thread(&record.thread);
    record.location = sanitize_location(&record.location);
    record.sanitized_message = clean_capped(&record.sanitized_message, MAX_MESSAGE_CHARS);
    record.timestamp = clean_capped(&record.timestamp, MAX_OTHER_CHARS);
    record
}

/// 生成哨兵残留对应的通用摘要。
#[cfg(not(target_family = "wasm"))]
fn generic_record(
    app_version: &str,
    os_version: &str,
    message: &str,
    timestamp: &str,
) -> CrashRecord {
    CrashRecord {
        app_version: clean_capped(app_version, MAX_OTHER_CHARS),
        os_version: clean_capped(os_version, MAX_OTHER_CHARS),
        thread: "unknown".to_string(),
        location: "<unknown>".to_string(),
        sanitized_message: clean_capped(message, MAX_MESSAGE_CHARS),
        timestamp: clean_capped(timestamp, MAX_OTHER_CHARS),
    }
}

/// panic 钩子入口：脱敏并原子写入 `last_crash.json`（失败静默，不影响主流程）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn record_panic(dir: &Path, info: &PanicHookInfo<'_>) {
    let (app_version, os_version) = session_meta();
    let scrub = current_scrub_context();
    let thread = std::thread::current()
        .name()
        .unwrap_or("<unnamed>")
        .to_string();
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
        .unwrap_or_else(|| "<unknown>".to_string());
    let message = panic_payload(info);
    let record = build_panic_record(
        &message,
        &location,
        &thread,
        &app_version,
        &os_version,
        &scrub,
        &crate::logging::timestamp_utc(),
    );
    let _ = write_last_crash_at(dir, &record);
}

#[cfg(not(target_family = "wasm"))]
fn panic_payload(info: &PanicHookInfo<'_>) -> String {
    if let Some(text) = info.payload().downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = info.payload().downcast_ref::<String>() {
        text.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

/// 纯函数：从 panic 原始消息/位置/线程构造脱敏摘要（供钩子与单测共用）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_panic_record(
    message: &str,
    location: &str,
    thread: &str,
    app_version: &str,
    os_version: &str,
    scrub: &ScrubContext,
    timestamp: &str,
) -> CrashRecord {
    CrashRecord {
        app_version: clean_capped(app_version, MAX_OTHER_CHARS),
        os_version: clean_capped(os_version, MAX_OTHER_CHARS),
        thread: sanitize_thread(thread),
        location: sanitize_location(location),
        sanitized_message: sanitize_message(message, scrub),
        timestamp: clean_capped(timestamp, MAX_OTHER_CHARS),
    }
}

/// 服务器/Worker 标题所用的首行描述：`[Crash] {版本} · {位置}`。
pub(crate) fn crash_description(record: &CrashRecord) -> String {
    let location = if record.location.trim().is_empty() {
        "<unknown>"
    } else {
        record.location.trim()
    };
    let message = if record.sanitized_message.trim().is_empty() {
        "(无消息)"
    } else {
        record.sanitized_message.trim()
    };
    let mut description = format!(
        "{CRASH_TITLE_PREFIX} {} · {location}\n\n软件版本：{}\n系统版本：{}\n线程：{}\n位置：{}\n消息：{}\n时间：{}",
        record.app_version.trim(),
        record.app_version.trim(),
        record.os_version.trim(),
        record.thread.trim(),
        location,
        message,
        record.timestamp.trim()
    );
    if description.chars().count() > crate::feedback::MAX_DESCRIPTION_CHARS {
        description = description
            .chars()
            .take(crate::feedback::MAX_DESCRIPTION_CHARS)
            .collect();
    }
    description
}

/// 构造提交给现有反馈通道的请求（路线 B：kind=bug、[Crash] 标题前缀、截图为空）。
pub(crate) fn build_feedback_request(record: &CrashRecord) -> CreateFeedbackRequest {
    CreateFeedbackRequest {
        kind: FeedbackKind::Bug,
        description: crash_description(record),
        screenshots: Vec::new(),
        app_version: record.app_version.clone(),
        os_version: record.os_version.clone(),
    }
}

/// 通过注入的反馈 API 提交崩溃摘要（测试可替换；不写入任何本地反馈追踪列表）。
pub(crate) fn submit_crash_via(
    api: &dyn FeedbackApi,
    record: &CrashRecord,
) -> Result<CreatedFeedback, FeedbackError> {
    let request = build_feedback_request(record);
    validate_request(&request)?;
    api.create(&request)
}

#[cfg(test)]
#[path = "../tests/unit/crash_report_tests.rs"]
mod tests;
