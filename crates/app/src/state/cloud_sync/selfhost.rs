//! 自部署同步的界面侧视图类型与状态应用：配对码展示、脱敏尾号与显式揭示密钥。
//!
//! 连接密钥（`qk_`）、一次性配对码（`qp_`）与部署令牌只在内存/系统凭据存储中流转；
//! 本模块所有 `Debug` 输出都脱敏，状态刷新会清除显式揭示的明文。

use std::fmt;

use fullfold_core::sync::{HealthInfo, PairingCode};

use super::config::CloudSecret;
use super::model::CloudSyncState;

/// 最近一次生成的一次性配对码（仅内存展示，不持久化到磁盘；`Debug` 脱敏）。
#[derive(Clone, PartialEq, Eq)]
pub struct PairingCodeView {
    /// 一次性配对码（`qp_` 开头）。
    pub code: String,
    /// 服务端给出的过期时间（Unix 毫秒）。
    pub expires_at_ms: i64,
}

impl PairingCodeView {
    /// 从核心配对码结果构造界面视图。
    pub fn from_pairing(pairing: PairingCode) -> Self {
        Self {
            code: pairing.code,
            expires_at_ms: pairing.expires_at_ms,
        }
    }

    /// 是否已过期（到点即视为过期，UI 可自行隐藏）。
    pub fn is_expired(&self, now_ms: i64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

impl fmt::Debug for PairingCodeView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingCodeView")
            .field("code", &"<redacted>")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// 显式「显示连接密钥」后的明文（仅内存、`Debug` 脱敏，任意快照更新或隐藏即清除）。
#[derive(Clone, PartialEq, Eq)]
pub struct RevealedConnectionKey(String);

impl RevealedConnectionKey {
    /// 包装一段明文连接密钥。
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// 供 UI 复制/脱敏展示的明文。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RevealedConnectionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RevealedConnectionKey(<redacted>)")
    }
}

/// 自部署连接密钥的脱敏尾号摘要（如 `qk_••••1a2b`），永远不包含完整密钥。
pub fn secret_key_hint(secret: &CloudSecret) -> Option<String> {
    let CloudSecret::SelfHosted { connection_key } = secret else {
        return None;
    };
    let trimmed = connection_key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let prefix = if trimmed.starts_with("qk_") {
        "qk_••••"
    } else {
        "••••"
    };
    let count = trimmed.chars().count();
    if count <= 8 {
        return Some(prefix.to_string());
    }
    let tail: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Some(format!("{prefix}{tail}"))
}

impl CloudSyncState {
    /// 应用自部署健康检查结果（按当前库代次过滤）。
    pub fn apply_selfhost_health(
        &mut self,
        library_gen: u64,
        result: Result<HealthInfo, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        match result {
            Ok(health) => {
                self.selfhost_health = Some(health);
                self.selfhost_error = None;
            }
            Err(message) => {
                self.selfhost_health = None;
                self.selfhost_error = Some(message);
            }
        }
        true
    }

    /// 记录一条自部署操作的人话错误（按当前库代次过滤）。
    pub fn apply_selfhost_error(&mut self, library_gen: u64, message: String) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.selfhost_error = Some(message);
        true
    }

    /// 应用一次性配对码生成结果（按当前库代次过滤；成功后覆盖旧展示）。
    pub fn apply_pairing_code(
        &mut self,
        library_gen: u64,
        result: Result<PairingCode, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        match result {
            Ok(pairing) => {
                self.pairing_code = Some(PairingCodeView::from_pairing(pairing));
                self.selfhost_error = None;
            }
            Err(message) => {
                self.selfhost_error = Some(message);
            }
        }
        true
    }

    /// 应用显式揭示连接密钥的结果（仅内存；成功才放入明文并脱敏 Debug）。
    pub fn apply_reveal_connection_key(
        &mut self,
        library_gen: u64,
        result: Result<String, String>,
    ) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        match result {
            Ok(key) => {
                self.revealed_connection_key = Some(RevealedConnectionKey::new(key));
                self.selfhost_error = None;
            }
            Err(message) => {
                self.revealed_connection_key = None;
                self.selfhost_error = Some(message);
            }
        }
        true
    }

    /// 隐藏显式揭示的连接密钥。
    pub fn hide_revealed_connection_key(&mut self) {
        self.revealed_connection_key = None;
    }

    /// 当前未过期的一次性配对码（过期后返回 `None`，UI 据此隐藏）。
    pub fn active_pairing_code(&self, now_ms: i64) -> Option<&PairingCodeView> {
        self.pairing_code
            .as_ref()
            .filter(|view| !view.is_expired(now_ms))
    }
}
