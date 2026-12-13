//! Bearer token 的生成与 `<库>/.fullfold/bridge.json` 持久化。

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::BridgeError;

pub(crate) struct TokenStore {
    path: Option<PathBuf>,
    tokens: Mutex<Vec<String>>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TokenFile {
    #[serde(default = "schema_version")]
    schema_version: u32,
    #[serde(default)]
    tokens: Vec<String>,
}

fn schema_version() -> u32 {
    1
}

impl TokenStore {
    pub(crate) fn load(path: Option<PathBuf>) -> Result<Self, BridgeError> {
        let mut tokens = Vec::new();
        if let Some(path) = &path {
            if path.is_file() {
                let bytes = fs::read(path).map_err(|error| {
                    BridgeError::TokenStore(format!("{}: {error}", path.display()))
                })?;
                let file: TokenFile = serde_json::from_slice(&bytes).map_err(|error| {
                    BridgeError::TokenStore(format!("{} 解析失败：{error}", path.display()))
                })?;
                for token in file.tokens {
                    if is_token(&token) && !tokens.contains(&token) {
                        tokens.push(token);
                    }
                }
            }
        }
        Ok(Self {
            path,
            tokens: Mutex::new(tokens),
        })
    }

    pub(crate) fn contains(&self, token: &str) -> bool {
        let tokens = self
            .tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        tokens.iter().any(|stored| stored == token)
    }

    pub(crate) fn add(&self, token: &str) -> Result<(), BridgeError> {
        let mut tokens = self
            .tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if tokens.iter().any(|stored| stored == token) {
            return Ok(());
        }
        tokens.push(token.to_string());
        if let Err(error) = self.persist(&tokens) {
            tokens.pop();
            return Err(error);
        }
        Ok(())
    }

    /// 清空全部已配对浏览器（撤销所有 token），并立即落盘。
    pub(crate) fn revoke_all(&self) -> Result<(), BridgeError> {
        let mut tokens = self
            .tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = std::mem::take(&mut *tokens);
        if let Err(error) = self.persist(&tokens) {
            *tokens = previous;
            return Err(error);
        }
        Ok(())
    }

    fn persist(&self, tokens: &[String]) -> Result<(), BridgeError> {
        let Some(path) = &self.path else {
            return Ok(());
        };        let parent = path
            .parent()
            .ok_or_else(|| BridgeError::TokenStore(format!("{} 没有父目录", path.display())))?;
        fs::create_dir_all(parent)?;
        let file = TokenFile {
            schema_version: 1,
            tokens: tokens.to_vec(),
        };
        let bytes = serde_json::to_vec_pretty(&file)
            .map_err(|error| BridgeError::TokenStore(format!("序列化失败：{error}")))?;
        let temp = parent.join(format!(
            ".bridge.json.{}.{}.tmp",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let result = (|| -> Result<(), BridgeError> {
            let mut output = File::create(&temp)?;
            output.write_all(&bytes)?;
            output.sync_all()?;
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

/// 生成 64 位小写十六进制 token。
pub(crate) fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // 极端情况下用进程内随机源兜底；正常环境不会走到。
        let state = std::collections::hash_map::RandomState::new();
        use std::hash::{BuildHasher, Hasher};
        let mut hasher = state.build_hasher();
        hasher.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0),
        );
        let value = hasher.finish();
        bytes[..8].copy_from_slice(&value.to_le_bytes());
    }
    let mut out = String::with_capacity(64);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn is_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}
