//! 读取 Fullfold 设置文件：命令行总开关 `cli_enabled` 与当前图库路径。
//!
//! 设置文件位置与桌面程序一致：
//! - macOS:   `~/Library/Application Support/fullfold/settings.json`（旧版 `tuxia`）
//! - Windows: `%APPDATA%\fullfold\settings.json`（旧版 `tuxia`）
//! - Linux:   `$XDG_CONFIG_HOME/fullfold/settings.json`（回退 `~/.config/...`）
//!
//! `FULLFOLD_CONFIG` 可指向任意设置文件，便于测试隔离；`FULLFOLD_LIBRARY`
//! 可覆盖图库路径。开关默认关闭：字段缺失、文件缺失或无法解析都按 false 处理。

use std::path::{Path, PathBuf};

/// 设置文件路径覆盖。
pub const CONFIG_ENV: &str = "FULLFOLD_CONFIG";
/// 图库路径覆盖。
pub const LIBRARY_ENV: &str = "FULLFOLD_LIBRARY";

#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// 命令行总开关；缺省 false。
    pub cli_enabled: bool,
    /// 上次打开的图库（`last` 字段）。
    pub library: Option<PathBuf>,
    /// 实际读取的设置文件路径。
    pub config_path: Option<PathBuf>,
}

/// 读取设置；`override_path` 优先于环境变量，再回退平台默认位置。
pub fn load(override_path: Option<&Path>) -> Settings {
    let path = resolve_path(override_path);
    let Some(path) = path else {
        return Settings::default();
    };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let (cli_enabled, library) = parse(&text);
    Settings {
        cli_enabled,
        library,
        config_path: Some(path),
    }
}

fn resolve_path(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = override_path {
        return Some(path.to_path_buf());
    }
    if let Some(value) = std::env::var_os(CONFIG_ENV) {
        let path = PathBuf::from(value);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    default_path()
}

fn parse(text: &str) -> (bool, Option<PathBuf>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return (false, None);
    };
    let enabled = value
        .get("cli_enabled")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let library = value
        .get("last")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    (enabled, library)
}

/// 平台默认设置文件；优先新目录 `fullfold`，回退旧目录 `tuxia`。
fn default_path() -> Option<PathBuf> {
    let candidates = candidate_paths();
    candidates
        .iter()
        .find(|path| path.is_file())
        .or_else(|| candidates.first())
        .cloned()
}

#[cfg(target_os = "windows")]
fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if !appdata.is_empty() {
            let appdata = PathBuf::from(appdata);
            out.push(appdata.join("fullfold").join("settings.json"));
            out.push(appdata.join("tuxia").join("settings.json"));
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let base = PathBuf::from(home)
            .join("Library")
            .join("Application Support");
        out.push(base.join("fullfold").join("settings.json"));
        out.push(base.join("tuxia").join("settings.json"));
    }
    out
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            let base = PathBuf::from(xdg);
            out.push(base.join("fullfold").join("settings.json"));
            out.push(base.join("tuxia").join("settings.json"));
            return out;
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let base = PathBuf::from(home).join(".config");
        out.push(base.join("fullfold").join("settings.json"));
        out.push(base.join("tuxia").join("settings.json"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_defaults_to_disabled() {
        assert_eq!(parse("{}"), (false, None));
        assert_eq!(parse("not json"), (false, None));
        assert_eq!(parse(r#"{"cli_enabled": "true"}"#), (false, None));
    }

    #[test]
    fn parse_reads_flag_and_library() {
        let (enabled, library) =
            parse(r#"{"cli_enabled":true,"last":"C:\\Fullfold\\图库"}"#);
        assert!(enabled);
        assert_eq!(
            library,
            Some(PathBuf::from(r"C:\Fullfold\图库"))
        );
    }

    #[test]
    fn blank_last_is_ignored() {
        assert_eq!(parse(r#"{"last":"  "}"#), (false, None));
    }
}
