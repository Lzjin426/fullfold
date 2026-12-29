//! 本机已清空条目的对端原稿。状态与原件同属持久同步目录，不进入条目索引。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{CoreError, Result};
use crate::sync::engine::{ATTACHMENTS_PREFIX, AttachmentPreflightFailure, PreflightAttachments};
use crate::sync::protocol::{
    AttachmentBudget, AttachmentRef, ChangeBody, SyncChange, validate_attachment_path,
    validate_sha256,
};
use crate::sync::storage::SyncStorage;
use crate::util::{atomic_write, atomic_write_json, hex_lower, sha256_file};

const RECOVERY_DIR: &str = "purge-recovery";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct UnavailableObject {
    pub(super) path: String,
    pub(super) sha256: String,
    pub(super) bytes: u64,
    pub(super) reason: String,
}

#[derive(Serialize, Deserialize)]
struct RecoveryManifest {
    /// 原始对端变更，恢复时可以核对条目 ID、批次内版本与变动字段。
    change: SyncChange,
    /// 本批次能核实版本的原件，字节保存在 objects/<sha256>。
    attachments: Vec<AttachmentRef>,
    /// 旧批次只有变化的原件可核对；原件齐套时才能据此恢复整份原稿。
    #[serde(default)]
    complete: bool,
    /// 源批次引用但远端不可用的对象，按路径与哈希明确列出。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    missing: Vec<UnavailableObject>,
}

#[derive(Serialize, Deserialize)]
struct RecoveryProgress {
    change_digest: String,
    #[serde(default)]
    verified: Vec<String>,
    #[serde(default)]
    missing: Vec<UnavailableObject>,
}

/// 同一次接收操作里实际完成的附件下载量（增量与恢复共用）。
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct DownloadUsage {
    pub(super) attachments: usize,
    pub(super) bytes: u64,
}

impl DownloadUsage {
    pub(super) fn record_download(&mut self, bytes: u64) {
        self.attachments = self.attachments.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
    }

    fn fits(&self, budget: AttachmentBudget, bytes: u64) -> bool {
        self.attachments < budget.max_attachments
            && self
                .bytes
                .checked_add(bytes)
                .is_some_and(|total| total <= budget.max_bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PreserveStatus {
    Ready,
    Pending,
}

fn archive_dir(meta: &Path) -> PathBuf {
    meta.join("sync").join(RECOVERY_DIR)
}

fn receipt_stem(item_id: &str, change_id: &str) -> String {
    let key = format!("{item_id}\n{change_id}");
    hex_lower(&Sha256::digest(key))
}

fn receipt_path(archive: &Path, item_id: &str, change_id: &str) -> PathBuf {
    archive
        .join("manifests")
        .join(format!("{}.json", receipt_stem(item_id, change_id)))
}

fn progress_path(archive: &Path, item_id: &str, change_id: &str) -> PathBuf {
    archive
        .join("progress")
        .join(format!("{}.json", receipt_stem(item_id, change_id)))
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

fn change_digest(change: &SyncChange) -> Result<String> {
    let bytes = serde_json::to_vec(change)
        .map_err(|error| CoreError::Corrupt(format!("恢复变更序列化失败：{error}")))?;
    Ok(hex_lower(&Sha256::digest(&bytes)))
}

fn read_progress(archive: &Path, change: &SyncChange) -> Result<Option<RecoveryProgress>> {
    let path = progress_path(archive, &change.item_id, &change.change_id);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => return Err(CoreError::Corrupt("同步恢复进度不是普通文件".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let progress: RecoveryProgress = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| CoreError::Corrupt(format!("同步恢复进度损坏：{error}")))?;
    if progress.change_digest != change_digest(change)? {
        return Err(CoreError::Corrupt("同步恢复进度与原始变更不一致".into()));
    }
    Ok(Some(progress))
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

/// 已落盘且校验通过的内容寻址原件；供重复拉取和重试直接复用，不请求远端。
pub(super) fn cached_object(meta: &Path, attachment: &AttachmentRef) -> Result<Option<Vec<u8>>> {
    let path = archive_dir(meta).join("objects").join(&attachment.sha256);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => return Err(CoreError::Corrupt("同步恢复原件不是普通文件".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let bytes = fs::read(&path)?;
    if bytes.len() as u64 != attachment.bytes
        || hex_lower(&Sha256::digest(&bytes)) != attachment.sha256
    {
        return Err(CoreError::Corrupt("本地恢复原件校验失败".into()));
    }
    Ok(Some(bytes))
}

fn verify_existing_object(path: &Path, attachment: &AttachmentRef) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => return Err(CoreError::Corrupt("同步恢复原件不是普通文件".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    }
    let (length, digest) = sha256_file(path)?;
    if length != attachment.bytes || digest != attachment.sha256 {
        return Err(CoreError::Corrupt("本地恢复原件校验失败".into()));
    }
    Ok(true)
}

fn write_progress(
    archive: &Path,
    change: &SyncChange,
    verified: &BTreeSet<String>,
    missing: &BTreeMap<(String, String), String>,
    plan: &[AttachmentRef],
) -> Result<()> {
    checked_directory(&archive.join("progress"), true)?;
    let bytes_by_key: BTreeMap<(&str, &str), u64> = plan
        .iter()
        .map(|file| ((file.path.as_str(), file.sha256.as_str()), file.bytes))
        .collect();
    let mut missing_list: Vec<UnavailableObject> = missing
        .iter()
        .map(|((path, sha256), reason)| UnavailableObject {
            path: path.clone(),
            sha256: sha256.clone(),
            bytes: bytes_by_key
                .get(&(path.as_str(), sha256.as_str()))
                .copied()
                .unwrap_or(0),
            reason: reason.clone(),
        })
        .collect();
    missing_list.sort_by(|a, b| a.path.cmp(&b.path).then(a.sha256.cmp(&b.sha256)));
    let progress = RecoveryProgress {
        change_digest: change_digest(change)?,
        verified: verified.iter().cloned().collect(),
        missing: missing_list,
    };
    atomic_write_json(
        &progress_path(archive, &change.item_id, &change.change_id),
        &progress,
    )
}

fn clear_progress(archive: &Path, change: &SyncChange) {
    let path = progress_path(archive, &change.item_id, &change.change_id);
    let _ = fs::remove_file(&path);
    if let Some(dir) = path.parent() {
        let _ = fs::remove_dir(dir);
    }
}

/// 先按预算分段核对并保存原件，再发布完整清单。预算不足时持久化进度并待下次继续。
pub(super) fn preserve(
    meta: &Path,
    storage: &dyn SyncStorage,
    change: &SyncChange,
    preflight: &PreflightAttachments,
    budget: AttachmentBudget,
    used: &mut DownloadUsage,
) -> Result<PreserveStatus> {
    let archive = archive_dir(meta);
    let objects = archive.join("objects");
    checked_directory(&meta.join("sync"), false)?;
    checked_directory(&archive, true)?;
    checked_directory(&objects, true)?;
    checked_directory(&archive.join("manifests"), true)?;

    if read_receipt(&archive, change)?.is_some() {
        return Ok(PreserveStatus::Ready);
    }
    let (plan, plan_complete): (&[AttachmentRef], bool) = match &change.body {
        ChangeBody::Create { attachments, .. } => (attachments.as_slice(), true),
        ChangeBody::Update {
            base,
            fields,
            attachments,
        } => {
            let deletion_only = attachments.is_empty()
                && fields.title.is_none()
                && fields.tags.is_none()
                && fields.extra.is_empty()
                && fields
                    .deleted_at
                    .as_ref()
                    .is_some_and(|deleted| deleted.value.is_some());
            if deletion_only {
                (&[][..], true)
            } else if !change.body.needs_recovery_refs() {
                // 纯元数据更新（含旧候选批次已携带恢复字段）：不发起恢复网络请求。
                (attachments.as_slice(), false)
            } else if let Some(recovery) = &base.recovery_attachments {
                (recovery.as_slice(), true)
            } else {
                // 旧批次没有完整引用：只保存本批次明确变化的文件。
                (attachments.as_slice(), false)
            }
        }
        ChangeBody::Library { .. } => {
            return Err(CoreError::Corrupt("图库配置没有条目原稿".into()));
        }
    };
    for file in plan {
        validate_attachment_path(&file.path)?;
        validate_sha256(&file.sha256)?;
    }

    let existing_progress = read_progress(&archive, change)?;
    let mut verified: BTreeSet<String> = existing_progress
        .as_ref()
        .map(|progress| progress.verified.iter().cloned().collect())
        .unwrap_or_default();
    let mut missing: BTreeMap<(String, String), String> = existing_progress
        .as_ref()
        .map(|progress| {
            progress
                .missing
                .iter()
                .map(|entry| {
                    (
                        (entry.path.clone(), entry.sha256.clone()),
                        entry.reason.clone(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut progress_changed = false;

    let mut grouped: BTreeMap<&str, Vec<&AttachmentRef>> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();
    for file in plan {
        if !grouped.contains_key(file.sha256.as_str()) {
            order.push(file.sha256.as_str());
        }
        grouped.entry(file.sha256.as_str()).or_default().push(file);
    }
    let mut pending = false;
    for sha in order {
        let refs = &grouped[sha];
        let first = refs[0];
        if verified.contains(sha) {
            let path = objects.join(sha);
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_file() => continue,
                Ok(_) => return Err(CoreError::Corrupt("同步恢复原件不是普通文件".into())),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    verified.remove(sha);
                    progress_changed = true;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let object_path = objects.join(sha);
        if verify_existing_object(&object_path, first)? {
            verified.insert(sha.to_string());
            progress_changed = true;
            continue;
        }
        if refs
            .iter()
            .all(|file| missing.contains_key(&(file.path.clone(), file.sha256.clone())))
            || missing.keys().any(|(_, missing_sha)| missing_sha == sha)
        {
            for file in refs {
                missing
                    .entry((file.path.clone(), file.sha256.clone()))
                    .or_insert_with(|| "missing".to_string());
            }
            continue;
        }
        if let Some(failure) = preflight.failed.get(sha) {
            let reason = match failure {
                AttachmentPreflightFailure::Missing => "missing",
                AttachmentPreflightFailure::Invalid(_) => "invalid",
            };
            for file in refs {
                missing.insert((file.path.clone(), file.sha256.clone()), reason.to_string());
            }
            progress_changed = true;
            continue;
        }
        if let Some(bytes) = preflight.bytes.get(sha) {
            if bytes.len() as u64 != first.bytes
                || hex_lower(&Sha256::digest(bytes)) != first.sha256
            {
                for file in refs {
                    missing.insert(
                        (file.path.clone(), file.sha256.clone()),
                        "invalid".to_string(),
                    );
                }
            } else {
                atomic_write(&object_path, bytes)?;
                verified.insert(sha.to_string());
            }
            progress_changed = true;
            continue;
        }
        if budget.max_attachments == 0 || first.bytes > budget.max_bytes {
            return Err(CoreError::Unsupported(format!(
                "单次恢复下载预算不足以容纳原件：{}",
                first.path
            )));
        }
        if !used.fits(budget, first.bytes) {
            pending = true;
            break;
        }
        let key = format!("{ATTACHMENTS_PREFIX}{sha}");
        match storage.get(&key) {
            Err(error) => {
                if progress_changed {
                    write_progress(&archive, change, &verified, &missing, plan)?;
                }
                return Err(error);
            }
            Ok(None) => {
                used.record_download(0);
                for file in refs {
                    missing.insert(
                        (file.path.clone(), file.sha256.clone()),
                        "missing".to_string(),
                    );
                }
                progress_changed = true;
            }
            Ok(Some(bytes)) => {
                used.record_download(bytes.len() as u64);
                if bytes.len() as u64 != first.bytes
                    || hex_lower(&Sha256::digest(&bytes)) != first.sha256
                {
                    for file in refs {
                        missing.insert(
                            (file.path.clone(), file.sha256.clone()),
                            "invalid".to_string(),
                        );
                    }
                } else {
                    atomic_write(&object_path, &bytes)?;
                    verified.insert(sha.to_string());
                }
                progress_changed = true;
            }
        }
    }

    if pending {
        write_progress(&archive, change, &verified, &missing, plan)?;
        return Ok(PreserveStatus::Pending);
    }
    let attachments: Vec<AttachmentRef> = plan
        .iter()
        .filter(|file| verified.contains(&file.sha256))
        .cloned()
        .collect();
    let missing_list: Vec<UnavailableObject> = plan
        .iter()
        .filter(|file| !verified.contains(&file.sha256))
        .map(|file| UnavailableObject {
            path: file.path.clone(),
            sha256: file.sha256.clone(),
            bytes: file.bytes,
            reason: missing
                .get(&(file.path.clone(), file.sha256.clone()))
                .cloned()
                .unwrap_or_else(|| "missing".to_string()),
        })
        .collect();
    let complete = plan_complete && missing_list.is_empty();
    atomic_write_json(
        &receipt_path(&archive, &change.item_id, &change.change_id),
        &RecoveryManifest {
            change: change.clone(),
            attachments,
            complete,
            missing: missing_list,
        },
    )?;
    clear_progress(&archive, change);
    Ok(PreserveStatus::Ready)
}
