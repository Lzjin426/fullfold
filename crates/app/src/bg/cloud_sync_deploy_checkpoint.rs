//! 一键自部署检查点持久化与错误人话/脱敏（M4b2b-app）。
//!
//! 检查点只含公开资源标识（非密），按图库隔离，原子落盘到
//! `<config_dir>/sync/libraries/<library_id>/deploy-checkpoint.json`；
//! 加载失败/损坏/版本不符一律忽略（可重新开始）。

#![cfg(not(target_family = "wasm"))]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use fullfold_core::sync::{DeployCheckpoint, DeployError, DeployErrorKind, SyncPaths};

use super::cloud_sync::{DEPLOY_INVALID_TOKEN_MESSAGE, DEPLOY_INTERRUPTED_MESSAGE};

/// 库外部署检查点文件名（位于 `<config_dir>/sync/libraries/<library_id>/`；按图库隔离）。
pub const DEPLOY_CHECKPOINT_FILE: &str = "deploy-checkpoint.json";
/// 暂停后保留的续跑错误文案（不展示为失败）。
const DEPLOY_PAUSED_MESSAGE: &str = "部署已暂停，可稍后继续。";
/// 服务端已完成初始化且本地没有可恢复的待保存密钥时的明确人话。
pub const DEPLOY_ALREADY_INITIALIZED_MESSAGE: &str =
    "服务已完成初始化，请使用已有连接密钥连接。";

// ---------------------------------------------------------------- 检查点持久化

/// 库外部署检查点路径：`<config_dir>/sync/libraries/<library_id>/deploy-checkpoint.json`。
pub fn deploy_checkpoint_path(config_dir: &Path, library_id: &str) -> PathBuf {
    SyncPaths::for_library(config_dir, library_id)
        .library_dir()
        .join(DEPLOY_CHECKPOINT_FILE)
}

/// 读取库外检查点；缺失、损坏或版本不符一律返回 `None`（忽略并可重来）。
pub fn load_deploy_checkpoint(config_dir: &Path, library_id: &str) -> Option<DeployCheckpoint> {
    let path = deploy_checkpoint_path(config_dir, library_id);
    let bytes = fs::read(&path).ok()?;
    let checkpoint: DeployCheckpoint = serde_json::from_slice(&bytes).ok()?;
    (checkpoint.v == 1).then_some(checkpoint)
}

/// 原子写入最新检查点（仅公开资源标识，不含任何令牌/密钥）。
pub fn save_deploy_checkpoint(
    config_dir: &Path,
    library_id: &str,
    checkpoint: &DeployCheckpoint,
) -> Result<(), String> {
    let path = deploy_checkpoint_path(config_dir, library_id);
    let parent = path
        .parent()
        .ok_or_else(|| "部署检查点路径缺少父目录".to_string())?;
    fs::create_dir_all(parent).map_err(|_| "无法创建部署检查点目录".to_string())?;
    let mut body =
        serde_json::to_vec_pretty(checkpoint).map_err(|_| "部署检查点序列化失败".to_string())?;
    body.push(b'\n');
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{DEPLOY_CHECKPOINT_FILE}.{}.{seq}.tmp",
        std::process::id()
    ));
    let result = (|| -> Result<(), String> {
        let mut file = fs::File::create(&tmp).map_err(|_| "无法写入部署检查点".to_string())?;
        file.write_all(&body)
            .map_err(|_| "无法写入部署检查点".to_string())?;
        file.sync_all()
            .map_err(|_| "无法写入部署检查点".to_string())?;
        drop(file);
        fs::rename(&tmp, &path).map_err(|_| "无法保存部署检查点".to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 删除部署检查点；不存在视为成功。
pub fn delete_deploy_checkpoint(config_dir: &Path, library_id: &str) -> Result<(), String> {
    let path = deploy_checkpoint_path(config_dir, library_id);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("删除部署检查点失败".to_string()),
    }
}

/// 检查点是否已包含可续跑的真实进度（仅 `v=1`/时间戳不算进度）。
pub fn checkpoint_has_progress(checkpoint: &DeployCheckpoint) -> bool {
    checkpoint.account_id.is_some()
        || checkpoint.subdomain.is_some()
        || checkpoint.d1_database_id.is_some()
        || checkpoint.r2_bucket.is_some()
        || checkpoint.r2_fallback
        || checkpoint.worker_uploaded
        || checkpoint.worker_subdomain_enabled
        || checkpoint.worker_url.is_some()
        || checkpoint.d1_migrated
        || checkpoint.setup_done
}

// ---------------------------------------------------------------- 人话与脱敏

/// 部署错误映射为原型人话（已脱敏；不含令牌/密钥）。
pub fn deploy_error_message(error: &DeployError) -> String {
    match &error.kind {
        DeployErrorKind::TokenInvalid => DEPLOY_INVALID_TOKEN_MESSAGE.to_string(),
        DeployErrorKind::Network => DEPLOY_INTERRUPTED_MESSAGE.to_string(),
        DeployErrorKind::Paused => DEPLOY_PAUSED_MESSAGE.to_string(),
        DeployErrorKind::Cancelled => "部署已取消。".to_string(),
        DeployErrorKind::Protocol(code) if code == "already_initialized" => {
            DEPLOY_ALREADY_INITIALIZED_MESSAGE.to_string()
        }
        _ => error.human_message(),
    }
}

pub(crate) fn redact(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        if out.contains(*secret) {
            out = out.replace(*secret, "<redacted>");
        }
    }
    out
}

