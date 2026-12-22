//! 启动即落盘的本地日志与崩溃钩子（纯标准库，无第三方依赖）。
//!
//! 目标：Windows 以 GUI 子系统运行时没有控制台，闪退后无处可查。这里在
//! `main` 的最早阶段创建日志文件，并注册 `panic::set_hook`，把 panic 信息、
//! 位置与线程名写盘后再交回原钩子。
//!
//! 目录约定：
//! - `FULLFOLD_LOG_DIR` 显式覆盖（测试隔离用），优先级最高；
//! - Windows：正式版 `%LOCALAPPDATA%\fullfold\logs`，开发版 `%LOCALAPPDATA%\fullfold-dev\logs`；
//! - macOS：正式版 `~/Library/Logs/fullfold`，开发版 `~/Library/Logs/fullfold-dev`；
//! - Linux/其它 Unix：`$XDG_STATE_HOME/<目录名>/logs`，缺省 `~/.local/state/<目录名>/logs`。

use std::ffi::OsString;
#[cfg(not(target_family = "wasm"))]
use std::fs::{self, File, OpenOptions};
#[cfg(not(target_family = "wasm"))]
use std::io::Write;
#[cfg(not(target_family = "wasm"))]
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
#[cfg(not(target_family = "wasm"))]
use std::sync::{Mutex, OnceLock};
use web_time::{SystemTime, UNIX_EPOCH};

/// 单个日志文件大小上限：超过后轮转为 `fullfold.log.1`（仅保留一份旧日志）。
pub(crate) const LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;

#[cfg(not(target_family = "wasm"))]
struct Logger {
    path: PathBuf,
    file: Option<File>,
}

#[cfg(not(target_family = "wasm"))]
static LOGGER: OnceLock<Mutex<Logger>> = OnceLock::new();

#[cfg(not(target_family = "wasm"))]
fn rotated_log_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

/// 日志超过 `max_bytes` 时单次轮转到 `fullfold.log.1`；返回是否发生轮转。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn rotate_log_at(path: &Path, max_bytes: u64) -> std::io::Result<bool> {
    let len = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if len <= max_bytes {
        return Ok(false);
    }
    let rotated = rotated_log_path(path);
    if rotated.exists() {
        let _ = fs::remove_file(&rotated);
    }
    fs::rename(path, &rotated)?;
    Ok(true)
}

/// wasm 网页演示没有本地日志目录与文件系统，日志入口为纯 no-op。
#[cfg(target_family = "wasm")]
pub(crate) fn line(_level: &str, _message: &str) {}

/// 写一行日志；初始化失败时静默丢弃（日志不能反过来拖垮启动）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn line(level: &str, message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    if let Ok(mut guard) = logger.lock() {
        let oversized = guard
            .file
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .is_some_and(|meta| meta.len() > LOG_MAX_BYTES);
        if oversized {
            guard.file.take();
            let _ = rotate_log_at(&guard.path, LOG_MAX_BYTES);
            guard.file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&guard.path)
                .ok();
        }
        if let Some(file) = guard.file.as_mut() {
            let safe = crate::crash_scrub::redact_translation_secrets(message);
            let _ = append_line(file, level, &safe);
        }
    }
}

/// wasm 网页演示不安装文件日志与进程 panic 落盘钩子。
#[cfg(target_family = "wasm")]
pub(crate) fn install() {}

/// 在进程最早阶段安装日志与 panic 钩子；重复调用无副作用。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn install() {
    if LOGGER.get().is_some() {
        return;
    }
    let dir = resolve_dir(std::env::var_os("FULLFOLD_LOG_DIR"));
    let Ok(path) = init_at(&dir) else {
        return;
    };
    // panic 钩子只依赖路径，和全局 logger 解耦，测试可单独验证。
    install_panic_hook(path.clone());
    line(
        "INFO",
        &format!(
            "fullfold {} 启动（{}）pid={} log={}",
            crate::version::display(),
            crate::edition::current().tag(),
            std::process::id(),
            path.display()
        ),
    );
}

/// wasm 网页演示没有文件系统路径，返回空路径且绝不调用 `std::env::temp_dir()`。
#[cfg(target_family = "wasm")]
pub(crate) fn resolve_dir(_explicit: Option<OsString>) -> PathBuf {
    PathBuf::new()
}

/// 解析日志目录：显式覆盖 > 平台默认目录 > 临时目录。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn resolve_dir(explicit: Option<OsString>) -> PathBuf {
    if let Some(dir) = explicit.filter(|value| !value.is_empty()) {
        return PathBuf::from(dir);
    }
    let target = if cfg!(target_os = "windows") {
        Target::Windows
    } else if cfg!(target_os = "macos") {
        Target::MacOs
    } else {
        Target::Linux
    };
    default_dir_for(
        target,
        crate::edition::current().app_dir(),
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("HOME"),
        std::env::var_os("XDG_STATE_HOME"),
        std::env::temp_dir(),
    )
}

/// wasm 下日志目录为空路径，不读取环境变量也不触达文件系统。
#[cfg(target_family = "wasm")]
pub(crate) fn log_dir() -> PathBuf {
    PathBuf::new()
}

/// 当前生效的日志目录（供界面「打开日志文件夹」使用）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn log_dir() -> PathBuf {
    resolve_dir(std::env::var_os("FULLFOLD_LOG_DIR"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Windows,
    MacOs,
    Linux,
}

/// 与平台无关的目录推导，便于单测覆盖三种系统。
///
/// `app_dir` 由身份决定（正式版 `fullfold`、开发版 `fullfold-dev`），
/// 保证两种版本各自写日志、互不覆盖。
fn default_dir_for(
    target: Target,
    app_dir: &str,
    local_appdata: Option<OsString>,
    home: Option<OsString>,
    xdg_state_home: Option<OsString>,
    temp: PathBuf,
) -> PathBuf {
    let local_appdata = local_appdata.filter(|value| !value.is_empty());
    let xdg_state_home = xdg_state_home.filter(|value| !value.is_empty());
    let home_path = home.filter(|value| !value.is_empty()).map(PathBuf::from);
    match target {
        Target::Windows => {
            let base = local_appdata
                .map(PathBuf::from)
                .or_else(|| home_path.map(|home| home.join("AppData").join("Local")))
                .unwrap_or_else(|| temp.join("fullfold"));
            base.join(app_dir).join("logs")
        }
        Target::MacOs => home_path
            .map(|home| home.join("Library").join("Logs").join(app_dir))
            .unwrap_or_else(|| temp.join(format!("{app_dir}-logs"))),
        Target::Linux => {
            let base = xdg_state_home
                .map(PathBuf::from)
                .or_else(|| home_path.map(|home| home.join(".local").join("state")))
                .unwrap_or_else(|| temp.join(format!("{app_dir}-state")));
            base.join(app_dir).join("logs")
        }
    }
}

/// 创建目录、追加打开 `fullfold.log`，并安装全局 logger。
#[cfg(not(target_family = "wasm"))]
fn init_at(dir: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join("fullfold.log");
    let _ = rotate_log_at(&path, LOG_MAX_BYTES);
    let file = OpenOptions::new().create(true).append(true).open(&path)?;
    let _ = LOGGER.set(Mutex::new(Logger {
        path: path.clone(),
        file: Some(file),
    }));
    Ok(path)
}

#[cfg(not(target_family = "wasm"))]
fn install_panic_hook(path: PathBuf) {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        // 顺手落盘脱敏结构化摘要（仅 6 字段）；日志与摘要任一失败都不影响原钩子。
        if let Some(dir) = path.parent() {
            crate::crash_report::record_panic(dir, info);
        }
        append_panic(&path, info);
        previous(info);
    }));
}

/// 把 panic 的线程名、位置与载荷追加到指定日志文件。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn append_panic(path: &Path, info: &PanicHookInfo<'_>) {
    let _ = rotate_log_at(path, LOG_MAX_BYTES);
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = append_line(&mut file, "PANIC", &panic_entry(info));
}

#[cfg(not(target_family = "wasm"))]
fn panic_entry(info: &PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("<unnamed>");
    let payload = panic_payload(info);
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
        .unwrap_or_else(|| "<unknown>".to_string());
    format!("thread={name} at {location}: {payload}")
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

#[cfg(not(target_family = "wasm"))]
fn append_line(file: &mut File, level: &str, message: &str) -> std::io::Result<()> {
    writeln!(
        file,
        "{} {:<5} {}",
        timestamp_utc(),
        level,
        message.replace('\n', "\\n")
    )?;
    file.flush()
}

/// UTC 时间戳（秒级），不引入 chrono 等依赖。
pub(crate) fn timestamp_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant 的 days -> (y, m, d) 算法，避免时区/闰年特判。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

#[cfg(test)]
#[path = "../tests/unit/log_rotation_tests.rs"]
mod log_rotation_tests;

#[cfg(test)]
mod tests {
    // 父模块若引入 gpui 的 `test` 宏会遮蔽内置 `#[test]`；此处只用限定路径。
    use std::ffi::OsString;
    use std::fs::{self, File, OpenOptions};
    use std::path::{Path, PathBuf};
    use web_time::{SystemTime, UNIX_EPOCH};

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "fullfold-logtest-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn open_append(dir: &Path) -> (PathBuf, File) {
        fs::create_dir_all(dir).expect("创建测试目录");
        let path = dir.join("fullfold.log");
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .expect("打开日志");
        (path, file)
    }

    #[test]
    fn resolves_platform_defaults() {
        let temp = PathBuf::from("T:/tmp");
        let win = super::default_dir_for(
            super::Target::Windows,
            "fullfold",
            Some(OsString::from("C:/Users/x/AppData/Local")),
            Some(OsString::from("C:/Users/x")),
            None,
            temp.clone(),
        );
        assert_eq!(
            win,
            PathBuf::from("C:/Users/x/AppData/Local/fullfold/logs")
        );

        let mac = super::default_dir_for(
            super::Target::MacOs,
            "fullfold",
            None,
            Some(OsString::from("/Users/x")),
            None,
            temp.clone(),
        );
        assert_eq!(mac, PathBuf::from("/Users/x/Library/Logs/fullfold"));

        let linux = super::default_dir_for(
            super::Target::Linux,
            "fullfold",
            None,
            Some(OsString::from("/home/x")),
            Some(OsString::from("/home/x/.state")),
            temp.clone(),
        );
        assert_eq!(linux, PathBuf::from("/home/x/.state/fullfold/logs"));

        let fallback = super::default_dir_for(
            super::Target::Linux,
            "fullfold",
            None,
            None,
            None,
            temp.clone(),
        );
        assert!(fallback.ends_with("fullfold/logs"));

        // 空字符串环境变量按未设置处理，不能生成相对路径。
        let win_empty = super::default_dir_for(
            super::Target::Windows,
            "fullfold",
            Some(OsString::new()),
            Some(OsString::from("C:/Users/x")),
            None,
            temp.clone(),
        );
        assert_eq!(
            win_empty,
            PathBuf::from("C:/Users/x/AppData/Local/fullfold/logs")
        );
        let linux_empty = super::default_dir_for(
            super::Target::Linux,
            "fullfold",
            None,
            Some(OsString::from("/home/x")),
            Some(OsString::new()),
            temp,
        );
        assert_eq!(linux_empty, PathBuf::from("/home/x/.local/state/fullfold/logs"));
    }

    #[test]
    fn dev_logs_use_an_isolated_directory() {
        let temp = PathBuf::from("T:/tmp");
        let win = super::default_dir_for(
            super::Target::Windows,
            "fullfold-dev",
            Some(OsString::from("C:/Users/x/AppData/Local")),
            Some(OsString::from("C:/Users/x")),
            None,
            temp.clone(),
        );
        assert_eq!(
            win,
            PathBuf::from("C:/Users/x/AppData/Local/fullfold-dev/logs")
        );

        let mac = super::default_dir_for(
            super::Target::MacOs,
            "fullfold-dev",
            None,
            Some(OsString::from("/Users/x")),
            None,
            temp.clone(),
        );
        assert_eq!(mac, PathBuf::from("/Users/x/Library/Logs/fullfold-dev"));

        let linux = super::default_dir_for(
            super::Target::Linux,
            "fullfold-dev",
            None,
            Some(OsString::from("/home/x")),
            Some(OsString::from("/home/x/.state")),
            temp,
        );
        assert_eq!(linux, PathBuf::from("/home/x/.state/fullfold-dev/logs"));
    }

    #[test]
    fn explicit_override_wins() {
        let dir = super::resolve_dir(Some(OsString::from("C:/Users/x/custom-logs")));
        assert_eq!(dir, PathBuf::from("C:/Users/x/custom-logs"));
        // 空值视为未设置，退回平台默认。
        let dir = super::resolve_dir(Some(std::ffi::OsString::new()));
        assert!(!dir.as_os_str().is_empty());
    }

    #[test]
    fn writes_lines_and_escapes_newlines() {
        let dir = unique_dir("append");
        let (path, mut file) = open_append(&dir);
        super::append_line(&mut file, "INFO", "第一条").expect("写日志");
        super::append_line(&mut file, "WARN", "第二条\n带换行").expect("写日志");
        let text = fs::read_to_string(&path).expect("读取日志");
        assert!(text.contains("第一条"), "{text}");
        assert!(text.contains("WARN"), "{text}");
        assert!(text.contains("第二条\\n带换行"), "换行应转义为一行：{text}");
        // 时间戳是 20 个字符的 ISO-8601 UTC。
        assert!(text.starts_with("20"), "{text}");
        assert!(text.contains("T") && text.contains("Z"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panic_hook_records_thread_and_location() {
        let dir = unique_dir("panic");
        let (path, file) = open_append(&dir);
        drop(file);
        let previous = std::panic::take_hook();
        super::install_panic_hook(path.clone());
        let handle = std::thread::Builder::new()
            .name("worker-test".to_string())
            .spawn(|| {
                let _ = std::panic::catch_unwind(|| panic!("模拟崩溃 payload"));
            })
            .expect("启动测试线程");
        let _ = handle.join();
        std::panic::set_hook(previous);
        let text = fs::read_to_string(&path).expect("读取日志");
        assert!(text.contains("PANIC"), "{text}");
        assert!(text.contains("thread=worker-test"), "{text}");
        assert!(text.contains("模拟崩溃 payload"), "{text}");
        assert!(text.contains("logging.rs"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }
}
