//! 一键自部署运行时的共享会话状态与待保存连接结果（M4b2b-app）。
//!
//! 部署成功但本地保存连接失败时，待保存的 `connection_key` 只存在于内存或系统
//! 凭据存储的临时条目（`...deploy-pending`），绝不写入非密检查点、连接配置、日志、
//! 错误文案或 `Debug`；重试只重跑保存事务，不再请求 Cloudflare。

#![cfg(not(target_family = "wasm"))]

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use fullfold_core::config::edition::Edition;
use fullfold_core::sync::{DeployCheckpoint, DeployControl};

use super::cloud_sync::CloudSyncContext;
use crate::state::cloud_sync::{cloud_secret_account, CloudLibraryTarget};

/// 临时待保存凭据在库/连接账户命名中的固定连接 ID（非连接配置 ID）。
const PENDING_CONNECTION_ID: &str = "deploy-pending";
/// 待保存结果载荷版本。
const PENDING_PAYLOAD_VERSION: u64 = 1;

/// 待保存的部署结果（Worker 地址/存储模式非密；连接密钥仅内存/系统凭据存储）。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct PendingSave {
    /// Worker 根地址。
    pub worker_url: String,
    /// 首次初始化返回的连接密钥（`qk_...`）。
    pub connection_key: String,
    /// 实际存储模式（`r2` 或 `do`）。
    pub storage: String,
}

impl fmt::Debug for PendingSave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingSave")
            .field("worker_url", &self.worker_url)
            .field("connection_key", &"<redacted>")
            .field("storage", &self.storage)
            .finish()
    }
}

/// 某个图库的待保存凭据临时账户名（系统凭据存储内；不会与真实连接凭据冲突）。
pub fn pending_secret_account_for(edition: Edition, library_id: &str) -> String {
    cloud_secret_account(edition, library_id, PENDING_CONNECTION_ID)
}

fn pending_secret_account(ctx: &CloudSyncContext) -> String {
    pending_secret_account_for(ctx.edition, &ctx.library_id)
}

/// 把待保存结果写入系统凭据存储临时条目（成功才返回 `Ok`；失败调用方仍可保留内存副本）。
pub(super) fn save_pending_secret(
    ctx: &CloudSyncContext,
    pending: &PendingSave,
) -> Result<(), String> {
    let payload = serde_json::json!({
        "v": PENDING_PAYLOAD_VERSION,
        "worker_url": pending.worker_url,
        "connection_key": pending.connection_key,
        "storage": pending.storage,
    });
    let body = serde_json::to_string(&payload)
        .map_err(|_| "待保存部署结果序列化失败".to_string())?;
    ctx.store.save(&pending_secret_account(ctx), &body)
}

/// 从系统凭据存储临时条目读取待保存结果（缺失/损坏/版本不符返回 `None`）。
pub(super) fn load_pending_secret(ctx: &CloudSyncContext) -> Option<PendingSave> {
    let raw = ctx
        .store
        .load(&pending_secret_account(ctx))
        .ok()
        .flatten()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if value.get("v").and_then(serde_json::Value::as_u64) != Some(PENDING_PAYLOAD_VERSION) {
        return None;
    }
    let text = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let worker_url = text("worker_url")?;
    let connection_key = text("connection_key")?;
    let storage = text("storage").unwrap_or_else(|| "do".to_string());
    if worker_url.trim().is_empty() || connection_key.trim().is_empty() {
        return None;
    }
    Some(PendingSave {
        worker_url,
        connection_key,
        storage,
    })
}

/// 删除系统凭据存储临时条目；不存在视为成功。
pub(super) fn delete_pending_secret(ctx: &CloudSyncContext) -> Result<(), String> {
    ctx.store.delete(&pending_secret_account(ctx))
}

/// 部署运行时共享状态（同库代次；令牌仅内存）。
pub(super) struct DeployShared {
    pub next_attempt: u64,
    pub current_attempt: u64,
    pub library_gen: u64,
    pub library_id: String,
    pub target: Option<CloudLibraryTarget>,
    pub control: Option<Arc<DeployControl>>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub api_token: Option<String>,
    pub setup_token: Option<String>,
    pub checkpoint: Option<DeployCheckpoint>,
    pub pending: Option<PendingSave>,
}

impl DeployShared {
    pub fn new() -> Self {
        Self {
            next_attempt: 0,
            current_attempt: 0,
            library_gen: 0,
            library_id: String::new(),
            target: None,
            control: None,
            cancel: None,
            api_token: None,
            setup_token: None,
            checkpoint: None,
            pending: None,
        }
    }

    pub fn identity_matches(&self, target: &CloudLibraryTarget) -> bool {
        self.library_gen != 0
            && self.library_gen == target.library_gen
            && self.library_id == target.library_id
    }

    /// 清空全部内存令牌、待保存项与检查点副本（成功/失败/取消/切库/退出）。
    pub fn clear_tokens(&mut self) {
        self.api_token = None;
        self.setup_token = None;
        self.checkpoint = None;
        self.pending = None;
    }

    pub fn clear_session(&mut self) {
        self.clear_tokens();
        self.library_gen = 0;
        self.library_id.clear();
        self.target = None;
    }

    /// 清理本次启动对应的库目标（用于切库/退出时清理旧库待保存项与检查点）。
    pub fn take_target_for_cleanup(&mut self) -> Option<CloudLibraryTarget> {
        self.target.take().or_else(|| {
            (self.library_gen != 0 && !self.library_id.is_empty()).then(|| CloudLibraryTarget {
                library_gen: self.library_gen,
                root: PathBuf::new(),
                library_id: self.library_id.clone(),
            })
        })
    }

    pub fn cancel_active(&mut self) -> (Option<Arc<DeployControl>>, Option<Arc<AtomicBool>>) {
        self.current_attempt = 0;
        (self.control.take(), self.cancel.take())
    }
}

pub(super) fn lock(shared: &Mutex<DeployShared>) -> MutexGuard<'_, DeployShared> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}
