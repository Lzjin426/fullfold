//! 翻译引擎密钥的独立本机存储（不进入 `settings.json`、日志、诊断或导出）。
//!
//! 桌面端把密钥写到配置目录下独立的 `translation-credentials.json`：Unix 上
//! 以 `0600` 权限落盘，Windows 沿用用户配置目录 ACL；读写失败静默回退空凭据，
//! 绝不把密钥写进任何日志或崩溃摘要。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::TranslationSecrets;
use crate::config::edition::Edition;
use crate::config::paths::settings_path_for;

/// 密钥文件名（与 `settings.json` 同目录、独立文件）。
pub const CREDENTIALS_FILE: &str = "translation-credentials.json";

/// 指定身份配置目录下的凭据文件路径。
pub fn credentials_path_for(edition: Edition) -> Option<PathBuf> {
    settings_path_for(edition.app_dir())
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .map(|dir| dir.join(CREDENTIALS_FILE))
}

/// 从指定文件加载凭据；缺失/损坏一律返回空凭据。
pub fn load_from(path: &Path) -> TranslationSecrets {
    let Ok(text) = fs::read_to_string(path) else {
        return TranslationSecrets::default();
    };
    let Ok(mut secrets) = serde_json::from_str::<TranslationSecrets>(&text) else {
        return TranslationSecrets::default();
    };
    secrets.deepl_key = secrets.deepl_key.trim().to_string();
    secrets
        .ai_api_keys
        .retain(|_, value| !value.trim().is_empty());
    for value in secrets.ai_api_keys.values_mut() {
        *value = value.trim().to_string();
    }
    secrets
}

/// 原子写入凭据文件并尽力收紧权限（Unix `0600`）。
pub fn save_to(path: &Path, secrets: &TranslationSecrets) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let body = serde_json::to_string_pretty(secrets)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.tmp");
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 按运行身份加载凭据。
pub fn load_for_edition(edition: Edition) -> TranslationSecrets {
    credentials_path_for(edition)
        .map(|path| load_from(&path))
        .unwrap_or_default()
}

/// 按运行身份保存凭据。
pub fn save_for_edition(edition: Edition, secrets: &TranslationSecrets) {
    if let Some(path) = credentials_path_for(edition) {
        let _ = save_to(&path, secrets);
    }
}

/// 清除凭据文件（隔离测试与用户手动清除用）。
pub fn clear_for_edition(edition: Edition) {
    if let Some(path) = credentials_path_for(edition) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_roundtrip_and_debug_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIALS_FILE);
        let mut secrets = TranslationSecrets::default();
        secrets.deepl_key = "deepl-test-key-value".into();
        secrets.set_ai_key(super::super::AiPreset::DeepSeek, "ai-test-key-value");
        save_to(&path, &secrets).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded, secrets);
        let debug = format!("{loaded:?}");
        assert!(!debug.contains("deepl-test-key-value"));
        assert!(!debug.contains("ai-test-key-value"));
        let diag = loaded.diagnostic_json();
        assert!(!diag.contains("deepl-test-key-value"));
        assert!(!diag.contains("ai-test-key-value"));
        assert!(diag.contains("deepl_key_configured\":true"));
    }
}
