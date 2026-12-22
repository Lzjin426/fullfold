//! 读取 Fullfold 设置文件：命令行总开关 `cli_enabled` 与当前图库路径。
//!
//! 路径解析与 JSON 兼容规则全部委托 `fullfold_core::config` 唯一真相源；
//! `FULLFOLD_CONFIG` 可指向任意设置文件，`FULLFOLD_LIBRARY` 可覆盖图库路径。

use std::path::{Path, PathBuf};

/// 设置文件路径覆盖。
pub const CONFIG_ENV: &str = "FULLFOLD_CONFIG";
/// 图库路径覆盖。
pub const LIBRARY_ENV: &str = "FULLFOLD_LIBRARY";

#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// 命令行总开关；缺省 false。
    pub cli_enabled: bool,
    /// 允许 Agent 写入资料库；缺省 false（仅只读）。
    pub cli_write_enabled: bool,
    /// 上次打开的图库（`last` 字段）。
    pub library: Option<PathBuf>,
    /// 实际读取的设置文件路径。
    pub config_path: Option<PathBuf>,
    /// 完整解析结果；CLI 只关心其中少数字段，保留全量避免重复实现迁移规则。
    pub app: fullfold_core::config::settings::AppSettings,
}

impl Settings {
    /// 代理设置交给核心唯一真相源解析（与桌面端共用同一套迁移与归一化）。
    pub fn proxy_config(&self) -> fullfold_core::net::ProxyConfig {
        self.app.proxy_config()
    }
}

/// 读取设置；`override_path` 优先于环境变量，再回退平台默认位置。
pub fn load(override_path: Option<&Path>) -> Settings {
    let path = resolve_path(override_path);
    let Some(path) = path else {
        return Settings::default();
    };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let app = fullfold_core::config::settings::parse_settings_json(&text);
    Settings {
        cli_enabled: app.cli_enabled,
        cli_write_enabled: app.cli_write_enabled,
        library: app.last.clone().map(PathBuf::from),
        config_path: Some(path),
        app,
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
    let parsed = fullfold_core::config::settings::parse_settings_json(text);
    (parsed.cli_enabled, parsed.last.map(PathBuf::from))
}

/// 平台默认设置文件；优先新目录 `fullfold`，回退旧目录 `tuxia`。
fn default_path() -> Option<PathBuf> {
    let candidates = fullfold_core::config::paths::cli_candidate_settings_paths();
    candidates
        .iter()
        .find(|path| path.is_file())
        .or_else(|| candidates.first())
        .cloned()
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
        assert_eq!(library, Some(PathBuf::from(r"C:\Fullfold\图库")));
    }

    #[test]
    fn blank_last_is_ignored() {
        assert_eq!(parse(r#"{"last":"  "}"#), (false, None));
    }
}
