//! 本机已清空条目的对端原稿。状态与原件同属持久同步目录，不进入条目索引。

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{CoreError, Result};
use crate::sync::engine::ATTACHMENTS_PREFIX;
use crate::sync::protocol::{
    AttachmentRef, ChangeBody, SyncChange, validate_attachment_path, validate_sha256,
};
use crate::sync::storage::SyncStorage;
use crate::util::{atomic_write, atomic_write_json, hex_lower, sha256_file};

const RECOVERY_DIR: &str = "purge-recovery";

#[derive(Serialize, Deserialize)]
struct RecoveryManifest {
    /// 原始对端变更，恢复时可以核对条目 ID、批次内版本与变动字段。
    change: SyncChange,
    /// 对端变更覆盖后的已知原件清单，字节保存在 objects/<sha256>。
    attachments: Vec<AttachmentRef>,
}

fn archive_dir(meta: &Path) -> PathBuf {
    meta.join("sync").join(RECOVERY_DIR)
}

fn receipt_path(archive: &Path, item_id: &str, change_id: &str) -> PathBuf {
    let key = format!("{item_id}\n{change_id}");
    archive
        .join("manifests")
        .join(format!("{}.json", hex_lower(&Sha256::digest(key))))
}

fn checked_directory(path: &Path, create: bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => Ok(true),
        Ok(_) => Err(CoreError::Corrupt("同步恢复目录不是普通目录".into())),
        Err(error) if error.kind() == ErrorKind::NotFound && create => {
            fs::create_dir(path)?;
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn read_manifest(
    archive: &Path,
    item_id: &str,
    change_id: &str,
) -> Result<Option<RecoveryManifest>> {
    let path = receipt_path(archive, item_id, change_id);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => return Err(CoreError::Corrupt("同步恢复清单不是普通文件".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let manifest: RecoveryManifest = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| CoreError::Corrupt(format!("同步恢复清单损坏：{error}")))?;
    if manifest.change.item_id != item_id || manifest.change.change_id != change_id {
        return Err(CoreError::Corrupt("同步恢复清单与原始变更不一致".into()));
    }
    Ok(Some(manifest))
}

fn read_receipt(archive: &Path, change: &SyncChange) -> Result<Option<RecoveryManifest>> {
    let manifest = read_manifest(archive, &change.item_id, &change.change_id)?;
    if manifest
        .as_ref()
        .is_some_and(|manifest| manifest.change != *change)
    {
        return Err(CoreError::Corrupt("同步恢复清单与原始变更不一致".into()));
    }
    Ok(manifest)
}

pub(super) fn receipt_attachments(
    meta: &Path,
    change: &SyncChange,
) -> Result<Option<Vec<AttachmentRef>>> {
    let parent = meta.join("sync");
    let archive = archive_dir(meta);
    if !checked_directory(&parent, false)?
        || !checked_directory(&archive, false)?
        || !checked_directory(&archive.join("manifests"), false)?
    {
        return Ok(None);
    }
    Ok(read_receipt(&archive, change)?.map(|receipt| receipt.attachments))
}

pub(super) fn archived_attachments(
    meta: &Path,
    item_id: &str,
    change_id: &str,
) -> Result<Vec<AttachmentRef>> {
    let archive = archive_dir(meta);
    if checked_directory(&meta.join("sync"), false)?
        && checked_directory(&archive, false)?
        && checked_directory(&archive.join("manifests"), false)?
        && let Some(manifest) = read_manifest(&archive, item_id, change_id)?
    {
        return Ok(manifest.attachments);
    }
    Err(CoreError::Corrupt("缺少已记录的对端恢复前版清单".into()))
}

pub(super) fn has_manifests(meta: &Path) -> Result<bool> {
    let archive = archive_dir(meta);
    let receipts = archive.join("manifests");
    if !checked_directory(&meta.join("sync"), false)?
        || !checked_directory(&archive, false)?
        || !checked_directory(&receipts, false)?
    {
        return Ok(false);
    }
    Ok(fs::read_dir(receipts)?.next().transpose()?.is_some())
}

/// 先核对并保存每份内容寻址原件，再发布变更清单。重复拉取复用同一副本和清单。
pub(super) fn preserve(
    meta: &Path,
    storage: &dyn SyncStorage,
    change: &SyncChange,
    previous: impl FnOnce() -> Result<Vec<AttachmentRef>>,
    incoming: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    let archive = archive_dir(meta);
    let objects = archive.join("objects");
    checked_directory(&meta.join("sync"), false)?;
    checked_directory(&archive, true)?;
    checked_directory(&objects, true)?;
    checked_directory(&archive.join("manifests"), true)?;

    let existing = read_receipt(&archive, change)?;
    let attachments = if let Some(manifest) = &existing {
        manifest.attachments.clone()
    } else {
        let (baseline, changed) = match &change.body {
            ChangeBody::Create { attachments, .. } => (Vec::new(), attachments),
            ChangeBody::Update {
                fields,
                attachments,
                ..
            } => {
                let deletion_only = attachments.is_empty()
                    && fields.title.is_none()
                    && fields.tags.is_none()
                    && fields.extra.is_empty()
                    && fields
                        .deleted_at
                        .as_ref()
                        .is_some_and(|deleted| deleted.value.is_some());
                (
                    if deletion_only {
                        Vec::new()
                    } else {
                        previous()?
                    },
                    attachments,
                )
            }
            ChangeBody::Library { .. } => {
                return Err(CoreError::Corrupt("图库配置没有条目原稿".into()));
            }
        };
        let mut paths: BTreeMap<_, _> = baseline
            .into_iter()
            .map(|file| (file.path.clone(), file))
            .collect();
        paths.extend(changed.iter().map(|file| (file.path.clone(), file.clone())));
        paths.into_values().collect()
    };
    for file in &attachments {
        validate_attachment_path(&file.path)?;
        validate_sha256(&file.sha256)?;
        let path = objects.join(&file.sha256);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_file() => {
                let (length, digest) = sha256_file(&path)?;
                if length != file.bytes || digest != file.sha256 {
                    return Err(CoreError::Corrupt("本地恢复原件校验失败".into()));
                }
                continue;
            }
            Ok(_) => return Err(CoreError::Corrupt("同步恢复原件不是普通文件".into())),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let fetched;
        let bytes = if let Some(bytes) = incoming.get(&file.sha256) {
            bytes
        } else {
            let key = format!("{ATTACHMENTS_PREFIX}{}", file.sha256);
            fetched = storage
                .get(&key)?
                .ok_or_else(|| CoreError::Corrupt(format!("远端缺失恢复原件：{}", file.sha256)))?;
            &fetched
        };
        if bytes.len() as u64 != file.bytes || hex_lower(&Sha256::digest(bytes)) != file.sha256 {
            return Err(CoreError::Corrupt("远端恢复原件校验失败".into()));
        }
        atomic_write(&path, bytes)?;
    }
    if existing.is_none() {
        atomic_write_json(
            &receipt_path(&archive, &change.item_id, &change.change_id),
            &RecoveryManifest {
                change: change.clone(),
                attachments,
            },
        )?;
    }
    Ok(())
}
