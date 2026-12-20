//! Bearer token 的生成与 `<库>/.fullfold/bridge.json` 持久化。
//!
//! 每个已配对浏览器持有独立 token；文件在兼容旧版 `tokens` 数组的基础上
//! 追加 `browsers`（token → 浏览器标识）映射，供设置页按浏览器单独断开。
//! 旧文件里没有映射的 token 仍可用，首次带浏览器标识的鉴权请求会补写映射。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::BridgeError;

/// 持久化 schema 版本：2 起在 `tokens` 之外记录按 token 的浏览器归属。
const SCHEMA_VERSION: u32 = 2;

/// 单个已签发 token 及其（可选）浏览器归属。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TokenEntry {
    pub(crate) token: String,
    pub(crate) browser: Option<String>,
}

pub(crate) struct TokenStore {
    path: Option<PathBuf>,
    entries: Mutex<Vec<TokenEntry>>,
    /// 测试注入：第 N 次 persist（1 起）失败一次，用于覆盖双写失败与回滚报错。
    #[cfg(test)]
    fail_persist_on_call: AtomicUsize,
    /// 测试注入：下一次 persist 延迟（毫秒），用于覆盖批准过程中到期/并发清除。
    #[cfg(test)]
    delay_persist_once_ms: AtomicUsize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TokenFile {
    #[serde(default = "schema_version")]
    schema_version: u32,
    #[serde(default)]
    tokens: Vec<String>,
    /// token → 规范化浏览器标识；旧版文件缺省为空。
    #[serde(default)]
    browsers: BTreeMap<String, String>,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

impl TokenStore {
    pub(crate) fn load(path: Option<PathBuf>) -> Result<Self, BridgeError> {
        let mut entries: Vec<TokenEntry> = Vec::new();
        if let Some(path) = &path {
            if path.is_file() {
                let bytes = fs::read(path).map_err(|error| {
                    BridgeError::TokenStore(format!("{}: {error}", path.display()))
                })?;
                let file: TokenFile = serde_json::from_slice(&bytes).map_err(|error| {
                    BridgeError::TokenStore(format!("{} 解析失败：{error}", path.display()))
                })?;
                for token in file.tokens {
                    if !is_token(&token) || entries.iter().any(|entry| entry.token == token) {
                        continue;
                    }
                    let browser = file
                        .browsers
                        .get(&token)
                        .and_then(|raw| crate::extension_reports::normalize_browser_id(raw));
                    entries.push(TokenEntry { token, browser });
                }
            }
        }
        Ok(Self {
            path,
            entries: Mutex::new(entries),
            #[cfg(test)]
            fail_persist_on_call: AtomicUsize::new(0),
            #[cfg(test)]
            delay_persist_once_ms: AtomicUsize::new(0),
        })
    }

    pub(crate) fn contains(&self, token: &str) -> bool {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.iter().any(|entry| entry.token == token)
    }

    pub(crate) fn add(&self, token: &str) -> Result<(), BridgeError> {
        self.add_entry(token, None)
    }

    pub(crate) fn add_for_browser(&self, token: &str, browser: &str) -> Result<(), BridgeError> {
        let browser = crate::extension_reports::normalize_browser_id(browser);
        self.add_entry(token, browser.as_deref())
    }

    fn add_entry(&self, token: &str, browser: Option<&str>) -> Result<(), BridgeError> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if entries.iter().any(|entry| entry.token == token) {
            return Ok(());
        }
        entries.push(TokenEntry {
            token: token.to_string(),
            browser: browser.map(str::to_string),
        });
        if let Err(error) = self.persist(&entries) {
            entries.pop();
            return Err(error);
        }
        Ok(())
    }

    /// 为旧版未归属 token 补写浏览器归属；已归属或 token 不存在时不改动。
    pub(crate) fn bind_browser(&self, token: &str, browser: &str) -> Result<bool, BridgeError> {
        let Some(normalized) = crate::extension_reports::normalize_browser_id(browser) else {
            return Ok(false);
        };
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(index) = entries.iter().position(|entry| entry.token == token) else {
            return Ok(false);
        };
        if entries[index].browser.is_some() {
            return Ok(false);
        }
        entries[index].browser = Some(normalized);
        if let Err(error) = self.persist(&entries) {
            entries[index].browser = None;
            return Err(error);
        }
        Ok(true)
    }

    /// 当前 token 快照（仅供测试/回滚检查 token 列表；只存在内存）。
    pub(crate) fn snapshot(&self) -> Vec<String> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .map(|entry| entry.token.clone())
            .collect()
    }

    /// 带浏览器归属的完整快照，供清除全部失败时原样回滚。
    pub(crate) fn snapshot_entries(&self) -> Vec<TokenEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// 用给定条目集合替换全部 token 并立即落盘；落盘失败时内存保持原样。
    pub(crate) fn replace_entries(&self, next: Vec<TokenEntry>) -> Result<(), BridgeError> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = std::mem::replace(&mut *entries, next);
        if let Err(error) = self.persist(&entries) {
            *entries = previous;
            return Err(error);
        }
        Ok(())
    }

    /// 定向移除单个 token（撤销未被领取的批准凭据或当前浏览器自断开），不影响其他授权。
    pub(crate) fn remove(&self, token: &str) -> Result<bool, BridgeError> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(index) = entries.iter().position(|entry| entry.token == token) else {
            return Ok(false);
        };
        let removed = entries.remove(index);
        if let Err(error) = self.persist(&entries) {
            entries.insert(index, removed);
            return Err(error);
        }
        Ok(true)
    }

    /// 吊销指定浏览器的全部 token；只保留其他浏览器与未归属的 token。
    pub(crate) fn revoke_browser(&self, browser: &str) -> Result<bool, BridgeError> {
        let Some(target) = crate::extension_reports::normalize_browser_id(browser) else {
            return Ok(false);
        };
        let matches = |entry: &TokenEntry| match entry.browser.as_deref() {
            Some(entry_browser) => entry_browser == target,
            // 旧版未归属 token 归入 `other`，避免升级后无法单独断开。
            None => target == "other",
        };
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !entries.iter().any(matches) {
            return Ok(false);
        }
        let previous = entries.clone();
        entries.retain(|entry| !matches(entry));
        if let Err(error) = self.persist(&entries) {
            *entries = previous;
            return Err(error);
        }
        Ok(true)
    }

    /// 当前仍有 token 的浏览器标识（去重排序）；未归属的旧 token 归入 `other`。
    pub(crate) fn connected_browsers(&self) -> Vec<String> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut browsers: Vec<String> = entries
            .iter()
            .map(|entry| {
                entry
                    .browser
                    .clone()
                    .unwrap_or_else(|| "other".to_string())
            })
            .collect();
        browsers.sort();
        browsers.dedup();
        browsers
    }

    /// 清空全部已配对浏览器（撤销所有 token），并立即落盘。
    pub(crate) fn revoke_all(&self) -> Result<(), BridgeError> {
        self.replace_entries(Vec::new())
    }

    #[cfg(test)]
    pub(crate) fn fail_persist_on_call(&self, call: usize) {
        self.fail_persist_on_call.store(call, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn delay_next_persist_ms(&self, ms: usize) {
        self.delay_persist_once_ms.store(ms, Ordering::SeqCst);
    }

    fn persist(&self, entries: &[TokenEntry]) -> Result<(), BridgeError> {
        #[cfg(test)]
        {
            let delay = self.delay_persist_once_ms.swap(0, Ordering::SeqCst);
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay as u64));
            }
            let call = self.fail_persist_on_call.load(Ordering::SeqCst);
            if call == 1 {
                self.fail_persist_on_call.store(0, Ordering::SeqCst);
                return Err(BridgeError::TokenStore("注入 token 写盘失败".into()));
            }
            if call > 1 {
                self.fail_persist_on_call.store(call - 1, Ordering::SeqCst);
            }
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        let parent = path
            .parent()
            .ok_or_else(|| BridgeError::TokenStore(format!("{} 没有父目录", path.display())))?;
        fs::create_dir_all(parent)?;
        let file = TokenFile {
            schema_version: SCHEMA_VERSION,
            tokens: entries.iter().map(|entry| entry.token.clone()).collect(),
            browsers: entries
                .iter()
                .filter_map(|entry| {
                    entry
                        .browser
                        .as_ref()
                        .map(|browser| (entry.token.clone(), browser.clone()))
                })
                .collect(),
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

/// 读取库内 token 文件，按与 `TokenStore` 相同的过滤规则判断是否仍有有效授权。
pub(crate) fn token_file_has_valid_tokens(path: &std::path::Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(file) = serde_json::from_slice::<TokenFile>(&bytes) else {
        return false;
    };
    file.tokens.iter().any(|token| is_token(token))
}
