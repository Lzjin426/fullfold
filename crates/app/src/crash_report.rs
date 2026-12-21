//! 启动闪退兜底与可选上报：轻量运行哨兵、panic 脱敏摘要与手动提交。
//!
//! 路线 B（零线上 Worker 改动）：复用现有 `feedback-api.fullfold.xyz` 通道，客户端提交
//! `kind = bug`，描述首行自动带 `[Crash]` 前缀（Worker 以首行生成标题）；绝不写入本地
//! 「我的反馈」追踪列表，也绝不在用户点击前静默上传。
//!
//! TODO(route A): 若反馈 Worker 后续增加 `kind = "crash"` 与独立「闪退」标签，可把
//! `FeedbackKind::Bug` 切换为 crash 并移除 `[Crash]` 标题前缀约定。

use std::fs::{self, File};
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::feedback::{
    CreateFeedbackRequest, CreatedFeedback, FeedbackApi, FeedbackError, FeedbackKind,
    validate_request,
};

/// 正常运行哨兵文件名（位于日志目录）。
pub(crate) const SENTINEL_FILE: &str = "running.sentinel";
/// 脱敏崩溃摘要文件名（位于日志目录）。
pub(crate) const CRASH_FILE: &str = "last_crash.json";
/// 崩溃图标/描述标题前缀（与普通反馈区分）。
pub(crate) const CRASH_TITLE_PREFIX: &str = "[Crash]";
/// 脱敏消息字符上限。
pub(crate) const MAX_MESSAGE_CHARS: usize = 2000;
const MAX_THREAD_CHARS: usize = 80;
const MAX_LOCATION_CHARS: usize = 240;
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

/// 脱敏上下文：仅用于替换，绝不写入崩溃摘要或上报内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct ScrubContext {
    pub home_paths: Vec<String>,
    pub user_names: Vec<String>,
    pub extra_paths: Vec<String>,
}

impl ScrubContext {
    /// 从环境变量与进程内已登记的隐私路径构造；只读取，不落盘。
    pub(crate) fn from_system(extra_paths: Vec<String>) -> Self {
        let mut home_paths = Vec::new();
        for key in ["HOME", "USERPROFILE"] {
            if let Ok(value) = std::env::var(key)
                && !value.trim().is_empty()
            {
                home_paths.push(value);
            }
        }
        let mut user_names = Vec::new();
        for key in ["USER", "USERNAME"] {
            if let Ok(value) = std::env::var(key) {
                let trimmed = value.trim();
                if trimmed.chars().count() >= 2 {
                    user_names.push(trimmed.to_string());
                }
            }
        }
        Self {
            home_paths,
            user_names,
            extra_paths,
        }
    }
}

static SESSION_META: OnceLock<(String, String)> = OnceLock::new();
static LIBRARY_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static PENDING_CRASH: Mutex<Option<CrashRecord>> = Mutex::new(None);

/// 初始化本次会话的版本元数据（供 panic 钩子使用，避免崩溃时再探测系统）。
pub(crate) fn init_metadata() {
    let _ = SESSION_META.set((
        crate::version::display(),
        crate::platform::system_info::os_version_string(),
    ));
}

fn session_meta() -> (String, String) {
    init_metadata();
    SESSION_META
        .get()
        .cloned()
        .unwrap_or_else(|| (crate::version::display(), String::new()))
}

/// 登记当前图库根路径（只用于脱敏替换，不落盘）。
pub(crate) fn set_library_path(root: Option<PathBuf>) {
    if let Ok(mut guard) = LIBRARY_PATH.lock() {
        *guard = root;
    }
}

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
    ScrubContext::from_system(extra)
}

/// 保存/取走本次启动待展示的崩溃摘要（连续崩溃只保留最近一次）。
pub(crate) fn store_pending(record: Option<CrashRecord>) {
    if let Ok(mut guard) = PENDING_CRASH.lock() {
        *guard = record;
    }
}

/// 取走本次启动待展示的崩溃摘要；取走后不再重复弹卡。
pub(crate) fn take_pending() -> Option<CrashRecord> {
    PENDING_CRASH.lock().ok()?.take()
}

/// 启动时准备会话：读取上次残留的 `last_crash.json` 或哨兵，清理旧标记并写入本次哨兵。
///
/// 正常上次退出时哨兵已删除且无崩溃文件 → 返回 `None`（零误报）。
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

/// 正常退出：删除本次运行的哨兵文件（幂等，失败静默）。
pub(crate) fn end_session(dir: &Path) {
    let _ = fs::remove_file(dir.join(SENTINEL_FILE));
}

/// 主窗重新打开（如 macOS 关窗到 Dock 后再点开）时恢复哨兵。
pub(crate) fn mark_running(dir: &Path) {
    let _ = write_sentinel(dir);
}

fn write_sentinel(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let payload = format!(
        "pid={}\nstarted={}\n",
        std::process::id(),
        crate::logging::timestamp_utc()
    );
    atomic_write(&dir.join(SENTINEL_FILE), payload.as_bytes())
}

/// 仅用于启动时清理上一次会话的残留标记（当前会话哨兵另由 `end_session` 管理）。
pub(crate) fn clear_last_crash(dir: &Path) {
    let _ = fs::remove_file(dir.join(CRASH_FILE));
}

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

fn normalized_record(mut record: CrashRecord) -> CrashRecord {
    record.app_version = clean_capped(&record.app_version, MAX_OTHER_CHARS);
    record.os_version = clean_capped(&record.os_version, MAX_OTHER_CHARS);
    record.thread = sanitize_thread(&record.thread);
    record.location = sanitize_location(&record.location);
    record.sanitized_message = clean_capped(&record.sanitized_message, MAX_MESSAGE_CHARS);
    record.timestamp = clean_capped(&record.timestamp, MAX_OTHER_CHARS);
    record
}

fn clean_capped(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    let count = trimmed.chars().count();
    if count > max_chars {
        trimmed.chars().take(max_chars).collect()
    } else {
        trimmed.to_string()
    }
}

/// 生成哨兵残留对应的通用摘要。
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

/// 线程名脱敏：只保留安全字符并限长。
pub(crate) fn sanitize_thread(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if out.chars().count() >= MAX_THREAD_CHARS {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':') {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('_');
        }
    }
    if out.is_empty() {
        "<unnamed>".to_string()
    } else {
        out
    }
}

fn has_drive_prefix(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// 位置脱敏：只保留相对 crate 源码路径（如 `crates/app/src/foo.rs:12:3`），
/// 绝对路径/用户家目录/可疑路径一律折叠为 `<redacted>`。
pub(crate) fn sanitize_location(raw: &str) -> String {
    let normalized: String = raw
        .trim()
        .replace('\\', "/")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if normalized.is_empty() {
        return "<unknown>".to_string();
    }
    if normalized == "<unknown>" {
        return normalized;
    }
    let candidate = if let Some(ix) = normalized.find("/crates/") {
        &normalized[ix + 1..]
    } else if normalized.starts_with("crates/") {
        normalized.as_str()
    } else if let Some(ix) = normalized.find("/src/") {
        &normalized[ix + 1..]
    } else if normalized.starts_with("src/") {
        normalized.as_str()
    } else if normalized.starts_with('/')
        || normalized.starts_with("//")
        || has_drive_prefix(&normalized)
        || normalized.split('/').any(|part| part == "..")
    {
        return "<redacted>".to_string();
    } else {
        normalized.as_str()
    };
    let lowered = candidate.to_ascii_lowercase();
    if lowered.contains("/users/")
        || lowered.contains("/home/")
        || lowered.contains("/root/")
        || lowered.contains("/private/")
        || lowered.contains("\\")
        || !candidate
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-' | ':'))
    {
        return "<redacted>".to_string();
    }
    if candidate.chars().count() > MAX_LOCATION_CHARS {
        candidate.chars().take(MAX_LOCATION_CHARS).collect()
    } else {
        candidate.to_string()
    }
}

fn find_ascii_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() + from {
        return None;
    }
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    hay[from..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|ix| ix + from)
}

fn replace_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    let needle = needle.trim().trim_end_matches(['/', '\\']);
    if needle.is_empty() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    while let Some(ix) = find_ascii_ci(haystack, needle, cursor) {
        out.push_str(&haystack[cursor..ix]);
        out.push_str(replacement);
        cursor = ix + needle.len();
    }
    out.push_str(&haystack[cursor..]);
    out
}

fn replace_word_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    let needle = needle.trim();
    if needle.is_empty() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    let bytes = haystack.as_bytes();
    while let Some(ix) = find_ascii_ci(haystack, needle, cursor) {
        let end = ix + needle.len();
        let before_ok = ix == 0
            || !bytes
                .get(ix.wrapping_sub(1))
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        let after_ok = end >= bytes.len()
            || !bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        out.push_str(&haystack[cursor..ix]);
        if before_ok && after_ok {
            out.push_str(replacement);
        } else {
            out.push_str(&haystack[ix..end]);
        }
        cursor = end;
    }
    out.push_str(&haystack[cursor..]);
    out
}

fn is_cjk_punct(ch: char) -> bool {
    matches!(ch, '；' | '，' | '。' | '！' | '？' | '：' | '）' | '（' | '】' | '【' | '》' | '《' | '、')
}

fn is_path_stop(ch: char) -> bool {
    ch.is_whitespace()
        || is_cjk_punct(ch)
        || matches!(
            ch,
            '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '|'
                | '\n' | '\r'
        )
}

fn is_wide_path_stop(ch: char) -> bool {
    ch.is_whitespace()
        || is_cjk_punct(ch)
        || matches!(
            ch,
            '"' | '\'' | '`' | '<' | '>' | '|' | '\n' | '\r' | ')' | ']' | '}' | ',' | ';'
        )
}

/// 把文本中的绝对路径/Windows 盘符路径/家目录 `~` 路径替换为 `<path>`。
fn scrub_paths(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut ix = 0usize;
    while ix < chars.len() {
        let ch = chars[ix];
        let prev = if ix == 0 { None } else { Some(chars[ix - 1]) };
        let boundary = ix == 0
            || prev.is_some_and(|p| {
                p.is_whitespace()
                    || is_cjk_punct(p)
                    || matches!(p, '"' | '\'' | '`' | '(' | '[' | '{' | '<' | '=' | ',' | ';' | ':')
            });
        let rest: String = chars[ix..].iter().take(4).collect();
        let is_drive = rest.len() >= 3
            && chars[ix].is_ascii_alphabetic()
            && chars[ix + 1] == ':'
            && matches!(chars[ix + 2], '\\' | '/');
        let is_unc = rest.starts_with("\\\\");
        let is_unix_abs = ch == '/'
            && !rest.starts_with("//")
            && prev != Some(':')
            && prev != Some('/');
        let is_home_tilde = rest.starts_with("~/") || rest.starts_with("~\\");
        if boundary && (is_drive || is_unc || is_unix_abs || is_home_tilde) {
            let wide = is_drive || is_unc;
            ix += 1;
            while ix < chars.len() {
                let c = chars[ix];
                if wide {
                    if is_wide_path_stop(c) {
                        break;
                    }
                } else if is_path_stop(c) {
                    break;
                }
                ix += 1;
            }
            out.push_str("<path>");
            continue;
        }
        out.push(ch);
        ix += 1;
    }
    out
}

fn is_redacted_filename_core(core: &str) -> bool {
    let Some((stem, ext)) = core.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() || ext.is_empty() || ext.len() > 5 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    if ext.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    const EXTS: &[&str] = &[
        "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "svg", "bmp", "tif", "tiff",
        "mp4", "mov", "m4v", "webm", "mkv", "avi", "flv", "wmv", "mp3", "wav", "flac", "pdf",
        "md", "txt", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "zip", "rar", "7z", "json",
        "html", "htm", "xml", "csv", "log", "toml", "yaml", "yml", "rs", "js", "ts", "css",
    ];
    EXTS.contains(&ext.to_ascii_lowercase().as_str())
}

/// 把文本中任意位置的环境变量 `$NAME` 与 `KEY=VALUE` 赋值替换为 `<env>`。
fn scrub_env_segments(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut ix = 0usize;
    while ix < chars.len() {
        let ch = chars[ix];
        if ch == '$' {
            let mut end = ix + 1;
            while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            if end > ix + 1 {
                out.push_str("<env>");
                ix = end;
                continue;
            }
        }
        if ch.is_ascii_uppercase() {
            let mut end = ix + 1;
            while end < chars.len()
                && (chars[end].is_ascii_uppercase()
                    || chars[end].is_ascii_digit()
                    || chars[end] == '_')
            {
                end += 1;
            }
            if end < chars.len() && chars[end] == '=' && end - ix >= 3 {
                let mut value_end = end + 1;
                while value_end < chars.len()
                    && !chars[value_end].is_whitespace()
                    && !is_cjk_punct(chars[value_end])
                    && !matches!(chars[value_end], '"' | '\'' | '`' | '<' | '>' | ')' | ']' | '}')
                {
                    value_end += 1;
                }
                out.push_str("<env>");
                ix = value_end;
                continue;
            }
        }
        out.push(ch);
        ix += 1;
    }
    out
}

fn scrub_token(token: &str) -> String {
    let leading: String = token.chars().take_while(|c| !c.is_alphanumeric() && *c != '$' && *c != '_').collect();
    let rest = &token[leading.len()..];
    let trailing_len = rest
        .chars()
        .rev()
        .take_while(|c| !c.is_alphanumeric() && *c != '_')
        .map(char::len_utf8)
        .sum::<usize>();
    let trailing = if trailing_len > 0 {
        &rest[rest.len() - trailing_len..]
    } else {
        ""
    };
    let core = &rest[..rest.len() - trailing_len];
    if core.is_empty() {
        return token.to_string();
    }
    if core.starts_with('$') && core.len() > 1 {
        return format!("{leading}<env>{trailing}");
    }
    if let Some((name, _value)) = core.split_once('=')
        && name.len() >= 3
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && name.chars().any(|c| c.is_ascii_uppercase())
    {
        return format!("{leading}<env>{trailing}");
    }
    if is_redacted_filename_core(core) {
        return format!("{leading}<file>{trailing}");
    }
    token.to_string()
}

/// 消息脱敏：剔除已知隐私路径/家目录/用户名/绝对路径/文件名/env 变量，并限长。
pub(crate) fn sanitize_message(raw: &str, ctx: &ScrubContext) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut text = cleaned;
    for path in ctx
        .home_paths
        .iter()
        .chain(ctx.extra_paths.iter())
        .filter(|path| path.trim().len() >= 3)
    {
        let trimmed = path.trim();
        let forward = trimmed.replace('\\', "/");
        let back = trimmed.replace('/', "\\");
        for variant in [trimmed.to_string(), forward, back] {
            text = replace_ci(&text, &variant, "<path>");
        }
    }
    for user in ctx.user_names.iter().filter(|name| name.trim().len() >= 2) {
        text = replace_word_ci(&text, user, "<user>");
    }
    text = scrub_paths(&text);
    // 再清一次用户名：路径折叠后残余的独立用户名同样剔除。
    for user in ctx.user_names.iter().filter(|name| name.trim().len() >= 2) {
        text = replace_word_ci(&text, user, "<user>");
    }
    text = scrub_env_segments(&text);
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&scrub_token(word));
    }
    let count = out.chars().count();
    if count > MAX_MESSAGE_CHARS {
        let mut truncated: String = out.chars().take(MAX_MESSAGE_CHARS - 1).collect();
        truncated.push('…');
        truncated
    } else {
        out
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
