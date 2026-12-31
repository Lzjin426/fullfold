//! 合并模块共享常量、计划/结果持久化与路径安全检查。
//!
//! 这里的检查全部是本地只读或本地清理：不访问远端，不触碰原图库。

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{CloudSyncMergePreview, CloudSyncMergeResult, CoreError, Result};
use crate::backend::Fullfold;
use crate::util::hex_lower;

pub(crate) const PLAN_KEY: &str = "merge/plan.json";
pub(crate) const READY_KEY: &str = "merge/ready.json";
pub(crate) const IN_PROGRESS_KEY: &str = "merge/in-progress";
pub(crate) const JOURNAL_KEY: &str = "merge/imported.log";
pub(crate) const CLOUD_LIBRARY_BACKUP_KEY: &str = "merge/cloud-library.json";
pub(crate) const CLOUD_STATE_BACKUP_KEY: &str = "merge/cloud-state.db";
pub(crate) const PLAN_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredPlan {
    pub version: u32,
    pub source_library_id: String,
    pub source_library_name: String,
    pub source_fingerprint: String,
    pub cloud_library_id: String,
    pub cloud_fingerprint: String,
    pub dest_name: String,
    pub dest_created: bool,
    pub preview: CloudSyncMergePreview,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredReady {
    pub version: u32,
    pub result: CloudSyncMergeResult,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(Sha256::digest(bytes).as_slice())
}

pub(crate) fn meta_file(dest: &Fullfold, key: &str) -> PathBuf {
    dest.meta_path().join(key)
}

pub(crate) fn ensure_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        Err(CoreError::Canceled)
    } else {
        Ok(())
    }
}

pub(crate) fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let path = Path::new(rel);
    if path.is_absolute()
        || rel.contains('\\')
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(CoreError::Corrupt(format!("相对路径非法：{rel}")));
    }
    Ok(root.join(path))
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

/// 归一化绝对路径（展开 `.` 与 `..`，不读取符号链接）。
pub(crate) fn absolute_lexical(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// 比较用真实路径：能规范化已有部分（解析符号链接），其余部分按词法拼接。
fn comparison_path(path: &Path) -> PathBuf {
    let lexical = absolute_lexical(path);
    if let Ok(canonical) = fs::canonicalize(&lexical) {
        return canonical;
    }
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut current = lexical.as_path();
    loop {
        if let Ok(canonical) = fs::canonicalize(current) {
            let mut out = canonical;
            for part in suffix.iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = current.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        match current.parent() {
            Some(parent) => current = parent,
            None => break,
        }
    }
    lexical
}

pub(crate) fn validate_roots_disjoint(source: &Path, dest: &Path) -> Result<()> {
    let source_abs = comparison_path(source);
    let dest_abs = comparison_path(dest);
    if path_is_within(&dest_abs, &source_abs) || path_is_within(&source_abs, &dest_abs) {
        return Err(CoreError::Unsupported(
            "合并图库位置不能与原图库相同或互相嵌套，请选择独立位置".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_preview_dest_empty(dest: &Path) -> Result<()> {
    if !dest.exists() {
        return Ok(());
    }
    if !dest.is_dir() {
        return Err(CoreError::Unsupported(
            "所选合并图库位置不是文件夹，请选择新的空文件夹".to_string(),
        ));
    }
    let mut entries = fs::read_dir(dest)?;
    if entries.next().is_some() {
        let meta = crate::meta_dir(dest);
        if meta.join(READY_KEY).is_file() {
            return Err(CoreError::Unsupported(
                "所选位置已完成合并准备，不能作为新的合并预览位置，请选择新的空文件夹".to_string(),
            ));
        }
        if meta.join(PLAN_KEY).is_file() {
            return Err(CoreError::Unsupported(
                "所选位置已有未完成的合并预览暂存，请先取消/丢弃后再试，或选择新的空文件夹"
                    .to_string(),
            ));
        }
        return Err(CoreError::Unsupported(
            "所选合并图库位置不是空文件夹，请选择新的空位置".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn cleanup_created_dest(dest_root: &Path, dest_created: bool) {
    if dest_created {
        let _ = fs::remove_dir_all(dest_root);
    } else if dest_root.is_dir() {
        if let Ok(entries) = fs::read_dir(dest_root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

pub(crate) fn read_plan(dest_root: &Path) -> Result<Option<StoredPlan>> {
    let path = crate::meta_dir(dest_root).join(PLAN_KEY);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let stored: StoredPlan = serde_json::from_slice(&bytes)
        .map_err(|error| CoreError::Corrupt(format!("合并计划损坏：{error}")))?;
    if stored.version != PLAN_VERSION {
        return Err(CoreError::Unsupported(
            "合并计划版本不受支持，请重新预览合并".to_string(),
        ));
    }
    Ok(Some(stored))
}

pub(crate) fn read_ready(dest_root: &Path) -> Result<Option<StoredReady>> {
    let path = crate::meta_dir(dest_root).join(READY_KEY);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let ready: StoredReady = serde_json::from_slice(&bytes)
        .map_err(|error| CoreError::Corrupt(format!("合并结果损坏：{error}")))?;
    if ready.version != PLAN_VERSION {
        return Err(CoreError::Unsupported(
            "合并结果版本不受支持，请重新合并".to_string(),
        ));
    }
    Ok(Some(ready))
}

pub(crate) fn item_dir_rel(dest_root: &Path, target: &Path) -> Result<String> {
    target
        .strip_prefix(dest_root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .map_err(|_| CoreError::Corrupt("合并目标路径越界".to_string()))
}
