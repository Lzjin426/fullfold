//! 跨平台配置目录、旧版 `.tuxia` 迁移路径与视频引擎目录解析（桌面端与 CLI 共用）。

use std::path::{Path, PathBuf};

use super::edition::Edition;

/// 老用户一次性迁移目录名（仅正式版读取，开发版绝不回退读取）。
pub const LEGACY_APP_DIR: &str = "tuxia";
/// 视频引擎目录运行期环境变量覆盖（测试与本地验证用）。
pub const ENGINES_DIR_ENV: &str = "FULLFOLD_ENGINES_DIR";

/// 返回指定应用目录名下的 `settings.json` 绝对路径。
pub fn settings_path_for(app_dir: &str) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(app_dir)
                .join("settings.json"),
        )
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var_os("APPDATA")?;
        if appdata.is_empty() {
            return None;
        }
        Some(PathBuf::from(appdata).join(app_dir).join("settings.json"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join(app_dir).join("settings.json"));
            }
        }
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".config")
                .join(app_dir)
                .join("settings.json"),
        )
    }
}

/// 指定身份的配置目录（`settings.json` 所在目录）。
pub fn config_dir_for(edition: Edition) -> Option<PathBuf> {
    settings_path_for(edition.app_dir()).and_then(|p| p.parent().map(Path::to_path_buf))
}

/// 旧 `tuxia` 设置文件路径：仅正式版允许一次性迁移，开发版恒返回 `None`。
pub fn legacy_settings_path(edition: Edition) -> Option<PathBuf> {
    if edition == Edition::Release {
        settings_path_for(LEGACY_APP_DIR)
    } else {
        None
    }
}

/// CLI 查找设置文件的候选路径：优先正式版 `fullfold`，其次旧版 `tuxia`。
pub fn cli_candidate_settings_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(current) = settings_path_for(Edition::Release.app_dir()) {
        out.push(current);
    }
    if let Some(legacy) = settings_path_for(LEGACY_APP_DIR) {
        out.push(legacy);
    }
    out
}

/// 指定身份的视频引擎根目录（`FULLFOLD_ENGINES_DIR` 优先，其次平台数据目录 + `<app_dir>/engines`）。
pub fn engines_dir_for(edition: Edition) -> PathBuf {
    if let Some(dir) = std::env::var_os(ENGINES_DIR_ENV) {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            if !local.is_empty() {
                return PathBuf::from(local).join(edition.app_dir()).join("engines");
            }
        }
    }
    config_dir_for(edition)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("engines")
}

/// CLI 默认视频引擎目录：可选优先使用已存在的 `fullfold-dev/engines`（播种命令用），
/// 否则回退正式版 `fullfold/engines`，最后回退相对路径 `engines`。
pub fn cli_default_engines_dir(prefer_dev_if_exists: bool) -> PathBuf {
    if prefer_dev_if_exists {
        let dev = engines_dir_no_env(Edition::Dev);
        if let Some(dev_path) = dev.filter(|p| p.exists()) {
            return dev_path;
        }
    }
    engines_dir_no_env(Edition::Release).unwrap_or_else(|| PathBuf::from("engines"))
}

fn engines_dir_no_env(edition: Edition) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            if !local.is_empty() {
                return Some(PathBuf::from(local).join(edition.app_dir()).join("engines"));
            }
        }
    }
    config_dir_for(edition).map(|dir| dir.join("engines"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_and_release_settings_paths_are_sibling_and_isolated() {
        let dev = settings_path_for(Edition::Dev.app_dir()).expect("开发版应解析设置路径");
        let rel = settings_path_for(Edition::Release.app_dir()).expect("正式版应解析设置路径");
        assert_ne!(dev, rel);
        assert!(
            dev.ends_with("fullfold-dev/settings.json")
                || dev.ends_with("fullfold-dev\\settings.json")
        );
        assert!(
            rel.ends_with("fullfold/settings.json") || rel.ends_with("fullfold\\settings.json")
        );
        assert_ne!(dev.parent(), rel.parent());
        assert!(!dev.starts_with(rel.parent().unwrap()));
    }

    #[test]
    fn legacy_tuxia_path_is_only_available_to_release_edition() {
        let legacy = legacy_settings_path(Edition::Release).expect("正式版保留 tuxia 迁移");
        assert!(
            legacy.ends_with("tuxia/settings.json") || legacy.ends_with("tuxia\\settings.json")
        );
        assert_eq!(legacy_settings_path(Edition::Dev), None);
    }
}
