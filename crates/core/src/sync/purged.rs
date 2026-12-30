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
    validate_item_id, validate_sha256,
};
use crate::sync::storage::{BoundedObject, SyncStorage};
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

/// 已写入清单但仍有缺失/无效对象的待补记录；下次正常同步按有界预算重试。
#[derive(Serialize, Deserialize)]
struct PendingRetry {
    item_id: String,
    change_id: String,
    plan_complete: bool,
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

    pub(super) fn fits(&self, budget: AttachmentBudget, declared_bytes: u64) -> bool {
        self.attachments < budget.max_attachments
            && declared_bytes <= budget.max_bytes.saturating_sub(self.bytes)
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

fn retry_dir(archive: &Path) -> PathBuf {
    archive.join("retry")
}

fn pending_path(archive: &Path, item_id: &str, change_id: &str) -> PathBuf {
    retry_dir(archive).join(format!("{}.json", receipt_stem(item_id, change_id)))
}

/// 仍等待补取原件的恢复任务数；只读取持久待补目录，不扫描图库或清单。
pub(super) fn pending_retry_count(meta: &Path) -> Result<usize> {
    let retry = retry_dir(&archive_dir(meta));
    match fs::symlink_metadata(&retry) {
        Ok(meta) if meta.file_type().is_dir() => {}
        Ok(_) => return Err(CoreError::Corrupt("同步恢复待补目录不是普通目录".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    }
    let mut count = 0usize;
    for entry in fs::read_dir(&retry)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            return Err(CoreError::Corrupt("同步恢复待补记录不是普通文件".into()));
        }
        if file_type.is_file() && entry.path().extension().is_some_and(|ext| ext == "json") {
            count += 1;
        }
    }
    Ok(count)
}

fn write_recovery_readme(archive: &Path) -> Result<()> {
    let readme = archive.join("README.txt");
    let body = "Fullfold 同步清空恢复文件取回说明\n\
\n\
本目录保存对端修改过、但本机已清空的条目原稿；条目不会自动回到图库。\n\
\n\
1. 打开 manifests/ 下的 .json 清单，按其中的 change.item_id 与 change.change_id 找到目标版本。\n\
2. complete=true 表示清单完整覆盖当时版本的正文/配图引用。新建一个空目录，把清单 attachments 中每个文件从本目录 objects/<sha256> 复制到该空目录的 <path>（保留 files/ 相对路径）；打开空目录里的 files/content.md 即可看到对应配图。\n\
3. complete=false 或缺少 complete 字段表示这是旧记录或原件尚未补齐：清单 attachments 中列出的都是已核实文件，可按同样方法取出；missing 列出缺失或不完整的 path、sha256 与原因，缺失内容无法由该记录还原，不要从其他版本拼凑。\n\
4. 若对象暂时缺失，下一次正常同步会继续补取；补完后清单会更新。\n\
5. 本目录位于图库的 .fullfold/sync/purge-recovery/ 下，所有文件只在本地，不删除远端对象。\n";
    atomic_write(&readme, body.as_bytes())?;
    Ok(())
}

fn write_conflict_readme(root: &Path) -> Result<()> {
    let readme = root.join("README.txt");
    match fs::symlink_metadata(&readme) {
        Ok(meta) if meta.file_type().is_file() => return Ok(()),
        Ok(_) => return Err(CoreError::Corrupt("清空冲突稿说明不是普通文件".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let body = "Fullfold 清空冲突稿取回说明\n\
\n\
本目录保存对端清空条目时，本机该条目尚未同步的完整修改；条目不会自动回到图库。\n\
\n\
1. 进入 <操作标识的 SHA-256>/<条目 ID>/，其中 item.json 是该条目当时的完整元数据，files/ 下是正文与配图原件。\n\
2. 若要还原该版本，新建一个空目录，把 item.json 与 files/ 按原相对路径复制进去；打开 files/content.md 即可看到对应配图。manifest.json 列出每个文件的路径、字节数与 SHA-256，可用于校验。\n\
3. 若清空因文件占用等原因失败并重试，同一条目在同一位置会刷新为最新一次编辑后的快照，不会生成多份冲突稿。\n\
4. 本目录位于图库的 .fullfold/sync/purge-conflicts/ 下，所有文件只在本地，不删除远端对象。\n";
    atomic_write(&readme, body.as_bytes())?;
    Ok(())
}

fn ensure_recovery_dirs(meta: &Path) -> Result<PathBuf> {
    let archive = archive_dir(meta);
    checked_directory(&archive, true)?;
    checked_directory(&archive.join("objects"), true)?;
    checked_directory(&archive.join("manifests"), true)?;
    if !archive.join("README.txt").is_file() {
        write_recovery_readme(&archive)?;
    }
    Ok(archive)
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

/// 接收对端清空操作前，把本机未同步修改的完整条目快照持久化到稳定路径。
/// 目录按 `(operation_id, item_id)` 确定；失败重试覆盖同一目录，不生成重复副本。
pub(super) fn preserve_conflict_draft(
    meta: &Path,
    operation_id: &str,
    item_id: &str,
    item_dir: &Path,
) -> Result<PathBuf> {
    validate_item_id(item_id)?;
    if operation_id.is_empty() {
        return Err(CoreError::Corrupt("清空操作标识为空".to_string()));
    }
    let sync_dir = meta.join("sync");
    checked_directory(&sync_dir, false)?;
    let root = sync_dir.join("purge-conflicts");
    checked_directory(&root, true)?;
    write_conflict_readme(&root)?;
    let operation_key = hex_lower(&Sha256::digest(operation_id.as_bytes()));
    let op_dir = root.join(operation_key);
    checked_directory(&op_dir, true)?;
    let target = op_dir.join(item_id);
    let target_exists = match fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_dir() => true,
        Ok(_) => return Err(CoreError::Corrupt("清空冲突稿目标不是普通目录".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    let staging = op_dir.join(format!(".{item_id}.tmp"));
    let backup = op_dir.join(format!(".{item_id}.old"));
    for leftover in [&staging, &backup] {
        match fs::symlink_metadata(leftover) {
            Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(leftover)?,
            Ok(_) => return Err(CoreError::Corrupt("清空冲突稿临时路径不是普通目录".into())),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    fs::create_dir(&staging)?;
    let build = (|| -> Result<()> {
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        for entry in walkdir::WalkDir::new(item_dir)
            .follow_links(false)
            .sort_by_file_name()
        {
            let entry = entry.map_err(|error| {
                CoreError::Io(std::io::Error::other(format!(
                    "扫描清空冲突稿失败：{error}"
                )))
            })?;
            if !entry.file_type().is_file() {
                if entry.file_type().is_symlink() {
                    return Err(CoreError::Corrupt(
                        "清空冲突稿含符号链接，已拒绝保存".into(),
                    ));
                }
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(item_dir)
                .map_err(|_| CoreError::Corrupt("清空冲突稿路径越界".into()))?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = fs::read(entry.path())?;
            entries.push((rel, bytes));
        }
        let mut files = Vec::new();
        for (rel, bytes) in &entries {
            let destination = staging.join(rel);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            atomic_write(&destination, bytes)?;
            files.push(serde_json::json!({
                "path": rel,
                "sha256": hex_lower(&Sha256::digest(bytes)),
                "bytes": bytes.len() as u64,
            }));
        }
        atomic_write_json(
            &staging.join("manifest.json"),
            &serde_json::json!({
                "operation_id": operation_id,
                "item_id": item_id,
                "files": files,
            }),
        )?;
        Ok(())
    })();
    if let Err(error) = build {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    if target_exists {
        // 失败后用户可能继续编辑；重试必须用最新快照替换旧同址草稿。
        // 先备份旧目录，再换入新目录；换入失败时恢复旧稿，避免半写或丢失。
        fs::rename(&target, &backup)?;
        if let Err(error) = fs::rename(&staging, &target) {
            let _ = fs::rename(&backup, &target);
            let _ = fs::remove_dir_all(&staging);
            return Err(error.into());
        }
        let _ = fs::remove_dir_all(&backup);
    } else if let Err(error) = fs::rename(&staging, &target) {
        let _ = fs::remove_dir_all(&staging);
        return Err(error.into());
    }
    Ok(target)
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

fn write_pending_marker(
    archive: &Path,
    item_id: &str,
    change_id: &str,
    plan_complete: bool,
) -> Result<()> {
    checked_directory(&retry_dir(archive), true)?;
    atomic_write_json(
        &pending_path(archive, item_id, change_id),
        &PendingRetry {
            item_id: item_id.to_string(),
            change_id: change_id.to_string(),
            plan_complete,
        },
    )
}

fn remove_pending_marker(archive: &Path, item_id: &str, change_id: &str) {
    let path = pending_path(archive, item_id, change_id);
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
    defer_on_budget: bool,
) -> Result<PreserveStatus> {
    checked_directory(&meta.join("sync"), false)?;
    let archive = ensure_recovery_dirs(meta)?;
    let objects = archive.join("objects");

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
            } else if let Some(recovery) = &base.recovery_attachments {
                // 写入端提供的完整同版引用（含标题/元数据编辑）可核对整份原稿。
                (recovery.as_slice(), true)
            } else {
                // 旧批次没有完整引用：只保存本批次明确变化的文件。
                (attachments.as_slice(), false)
            }
        }
        ChangeBody::Library { .. } | ChangeBody::Purge { .. } => {
            return Err(CoreError::Corrupt("该变更类型没有条目原稿".into()));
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

    // 第一阶段只做本地/入站复用与不可用判定，不消耗下载预算；先固化入站字节，
    // 保证后续预算暂停后重试可直接复用已下载增量。
    let mut to_fetch: Vec<&str> = Vec::new();
    for &sha in &order {
        let refs = &grouped[sha];
        let first = refs[0];
        let object_path = objects.join(sha);
        if verified.contains(sha) {
            match fs::symlink_metadata(&object_path) {
                Ok(meta) if meta.file_type().is_file() => continue,
                Ok(_) => return Err(CoreError::Corrupt("同步恢复原件不是普通文件".into())),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    verified.remove(sha);
                    progress_changed = true;
                }
                Err(error) => return Err(error.into()),
            }
        }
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
        if preflight.deferred.contains(sha) {
            for file in refs {
                missing
                    .entry((file.path.clone(), file.sha256.clone()))
                    .or_insert_with(|| "pending".to_string());
            }
            progress_changed = true;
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
        to_fetch.push(sha);
    }

    let mut pending = false;
    for sha in to_fetch {
        let refs = &grouped[sha];
        let first = refs[0];
        if budget.max_attachments == 0
            || first.bytes > budget.max_bytes
            || !used.fits(budget, first.bytes)
        {
            if defer_on_budget {
                for file in refs {
                    missing
                        .entry((file.path.clone(), file.sha256.clone()))
                        .or_insert_with(|| "pending".to_string());
                }
                progress_changed = true;
                continue;
            }
            pending = true;
            break;
        }
        let remaining = budget.max_bytes.saturating_sub(used.bytes);
        let key = format!("{ATTACHMENTS_PREFIX}{sha}");
        let attempt = storage.get_bounded_with_usage(&key, remaining);
        let consumed = attempt.bytes_read.min(remaining);
        let outcome = match attempt.outcome {
            Ok(object) => object,
            Err(error) => {
                used.record_download(consumed);
                if progress_changed {
                    write_progress(&archive, change, &verified, &missing, plan)?;
                }
                return Err(error);
            }
        };
        match outcome {
            BoundedObject::Missing => {
                used.record_download(consumed);
                for file in refs {
                    missing.insert(
                        (file.path.clone(), file.sha256.clone()),
                        "missing".to_string(),
                    );
                }
                progress_changed = true;
            }
            BoundedObject::TooLarge { .. } => {
                used.record_download(consumed);
                for file in refs {
                    missing.insert(
                        (file.path.clone(), file.sha256.clone()),
                        "invalid".to_string(),
                    );
                }
                progress_changed = true;
            }
            BoundedObject::Deferred { .. } => {
                used.record_download(consumed);
                if defer_on_budget {
                    for file in refs {
                        missing
                            .entry((file.path.clone(), file.sha256.clone()))
                            .or_insert_with(|| "pending".to_string());
                    }
                    progress_changed = true;
                    continue;
                }
                pending = true;
                break;
            }
            BoundedObject::Found(bytes) => {
                used.record_download(consumed);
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
                    atomic_write(&objects.join(sha), &bytes)?;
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
    if !missing_list.is_empty() {
        write_pending_marker(&archive, &change.item_id, &change.change_id, plan_complete)?;
    }
    atomic_write_json(
        &receipt_path(&archive, &change.item_id, &change.change_id),
        &RecoveryManifest {
            change: change.clone(),
            attachments,
            complete,
            missing: missing_list.clone(),
        },
    )?;
    if missing_list.is_empty() {
        remove_pending_marker(&archive, &change.item_id, &change.change_id);
    }
    clear_progress(&archive, change);
    Ok(PreserveStatus::Ready)
}

fn pending_retries(archive: &Path) -> Result<Vec<PendingRetry>> {
    let dir = retry_dir(archive);
    if !checked_directory(&dir, false)? {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if !meta.file_type().is_file() {
            return Err(CoreError::Corrupt("同步恢复待补记录不是普通文件".into()));
        }
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let pending: PendingRetry = serde_json::from_slice(&fs::read(&path)?)
            .map_err(|error| CoreError::Corrupt(format!("同步恢复待补记录损坏：{error}")))?;
        if path != pending_path(archive, &pending.item_id, &pending.change_id) {
            return Err(CoreError::Corrupt("同步恢复待补记录名称不一致".into()));
        }
        entries.push(pending);
    }
    entries.sort_by(|left, right| {
        left.item_id
            .cmp(&right.item_id)
            .then(left.change_id.cmp(&right.change_id))
    });
    Ok(entries)
}

fn save_retry_manifest(
    archive: &Path,
    pending: &PendingRetry,
    manifest: &mut RecoveryManifest,
    attachments: &BTreeMap<String, AttachmentRef>,
    missing: &BTreeMap<(String, String), UnavailableObject>,
    changed: bool,
) -> Result<()> {
    let mut attachment_list: Vec<AttachmentRef> = Vec::new();
    for existing in &manifest.attachments {
        if let Some(current) = attachments.get(&existing.path) {
            attachment_list.push(current.clone());
        }
    }
    for (_, current) in attachments {
        if !attachment_list
            .iter()
            .any(|entry| entry.path == current.path)
        {
            attachment_list.push(current.clone());
        }
    }
    let mut missing_list: Vec<UnavailableObject> = Vec::new();
    for existing in &manifest.missing {
        if let Some(current) = missing.get(&(existing.path.clone(), existing.sha256.clone())) {
            missing_list.push(current.clone());
        }
    }
    for (key, current) in missing {
        if !manifest
            .missing
            .iter()
            .any(|entry| entry.path == key.0 && entry.sha256 == key.1)
        {
            missing_list.push(current.clone());
        }
    }
    let complete = pending.plan_complete && missing_list.is_empty();
    let dirty = changed
        || manifest.attachments != attachment_list
        || manifest.missing != missing_list
        || manifest.complete != complete;
    if dirty {
        manifest.attachments = attachment_list;
        manifest.missing = missing_list;
        manifest.complete = complete;
        atomic_write_json(
            &receipt_path(
                archive,
                &manifest.change.item_id,
                &manifest.change.change_id,
            ),
            manifest,
        )?;
    }
    if missing.is_empty() {
        remove_pending_marker(archive, &pending.item_id, &pending.change_id);
        clear_progress(archive, &manifest.change);
    }
    Ok(())
}

fn retry_one(
    archive: &Path,
    storage: &dyn SyncStorage,
    pending: &PendingRetry,
    budget: AttachmentBudget,
    usage: &mut DownloadUsage,
) -> Result<()> {
    let Some(mut manifest) = read_manifest(archive, &pending.item_id, &pending.change_id)? else {
        remove_pending_marker(archive, &pending.item_id, &pending.change_id);
        return Ok(());
    };
    if manifest.missing.is_empty() {
        remove_pending_marker(archive, &pending.item_id, &pending.change_id);
        return Ok(());
    }
    let objects = archive.join("objects");
    checked_directory(&objects, true)?;
    let mut attachments: BTreeMap<String, AttachmentRef> = manifest
        .attachments
        .iter()
        .cloned()
        .map(|file| (file.path.clone(), file))
        .collect();
    let mut missing: BTreeMap<(String, String), UnavailableObject> = manifest
        .missing
        .iter()
        .cloned()
        .map(|entry| ((entry.path.clone(), entry.sha256.clone()), entry))
        .collect();
    let mut pending_order: Vec<String> = Vec::new();
    let mut classified_order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<AttachmentRef>> = BTreeMap::new();
    for entry in &manifest.missing {
        if !grouped.contains_key(&entry.sha256) {
            if entry.reason == "pending" {
                pending_order.push(entry.sha256.clone());
            } else {
                classified_order.push(entry.sha256.clone());
            }
        }
        grouped
            .entry(entry.sha256.clone())
            .or_default()
            .push(AttachmentRef {
                path: entry.path.clone(),
                sha256: entry.sha256.clone(),
                bytes: entry.bytes,
            });
    }
    // 余额延期且尚未可靠分类的原件优先在下一轮继续；已分类缺失对象随后重试。
    let sha_order: Vec<String> = pending_order.into_iter().chain(classified_order).collect();
    let mut changed = false;
    let mut to_fetch = Vec::new();
    for sha in &sha_order {
        let refs = &grouped[sha];
        let first = &refs[0];
        validate_attachment_path(&first.path)?;
        validate_sha256(&first.sha256)?;
        if verify_existing_object(&objects.join(sha), first)? {
            for reference in refs {
                attachments.insert(reference.path.clone(), reference.clone());
                missing.remove(&(reference.path.clone(), reference.sha256.clone()));
            }
            changed = true;
        } else {
            to_fetch.push(sha.clone());
        }
    }
    for sha in to_fetch {
        let refs = &grouped[&sha];
        let first = &refs[0];
        if budget.max_attachments == 0
            || first.bytes > budget.max_bytes
            || !usage.fits(budget, first.bytes)
        {
            continue;
        }
        let remaining = budget.max_bytes.saturating_sub(usage.bytes);
        let key = format!("{ATTACHMENTS_PREFIX}{sha}");
        let attempt = storage.get_bounded_with_usage(&key, remaining);
        let consumed = attempt.bytes_read.min(remaining);
        let outcome = match attempt.outcome {
            Ok(object) => object,
            Err(error) => {
                usage.record_download(consumed);
                save_retry_manifest(
                    archive,
                    pending,
                    &mut manifest,
                    &attachments,
                    &missing,
                    changed,
                )?;
                return Err(error);
            }
        };
        match outcome {
            BoundedObject::Missing => {
                usage.record_download(consumed);
                for reference in refs {
                    if let Some(entry) = missing.get_mut(&(reference.path.clone(), sha.clone()))
                        && entry.reason != "missing"
                    {
                        entry.reason = "missing".to_string();
                        changed = true;
                    }
                }
            }
            BoundedObject::TooLarge { .. } => {
                usage.record_download(consumed);
                for reference in refs {
                    if let Some(entry) = missing.get_mut(&(reference.path.clone(), sha.clone()))
                        && entry.reason != "invalid"
                    {
                        entry.reason = "invalid".to_string();
                        changed = true;
                    }
                }
            }
            BoundedObject::Deferred { .. } => {
                usage.record_download(consumed);
                break;
            }
            BoundedObject::Found(bytes) => {
                usage.record_download(consumed);
                if bytes.len() as u64 != first.bytes
                    || hex_lower(&Sha256::digest(&bytes)) != first.sha256
                {
                    for reference in refs {
                        if let Some(entry) = missing.get_mut(&(reference.path.clone(), sha.clone()))
                            && entry.reason != "invalid"
                        {
                            entry.reason = "invalid".to_string();
                            changed = true;
                        }
                    }
                } else {
                    atomic_write(&objects.join(&sha), &bytes)?;
                    for reference in refs {
                        attachments.insert(reference.path.clone(), reference.clone());
                        missing.remove(&(reference.path.clone(), sha.clone()));
                    }
                    changed = true;
                }
            }
        }
    }
    save_retry_manifest(
        archive,
        pending,
        &mut manifest,
        &attachments,
        &missing,
        changed,
    )?;
    Ok(())
}

/// 同步开始时记录已有待补任务 ID；本次新产生的待补记录留给下一次正常同步。
/// 明确认证失效或 Retry-After 属于同步级终止错误：在任何下一请求前停止整个同步。
pub(super) fn terminates_sync(error: &CoreError) -> bool {
    error.cloud_sync_auth_failed() || error.cloud_sync_retry_after().is_some()
}

pub(super) fn pending_retry_ids(meta: &Path) -> Result<Vec<(String, String)>> {
    let archive = archive_dir(meta);
    if !checked_directory(&meta.join("sync"), false)? || !checked_directory(&archive, false)? {
        return Ok(Vec::new());
    }
    Ok(pending_retries(&archive)?
        .into_iter()
        .map(|pending| (pending.item_id, pending.change_id))
        .collect())
}

/// 正常同步时处理持久待补记录：与普通增量共用同一次同步的下载预算，
/// 不会为每条待补重置额度，也不会读取超过剩余预算的字节。
pub(super) fn retry_pending(
    meta: &Path,
    storage: &dyn SyncStorage,
    budget: AttachmentBudget,
    ids: &[(String, String)],
    usage: &mut DownloadUsage,
) -> Result<()> {
    let archive = archive_dir(meta);
    if ids.is_empty()
        || !checked_directory(&meta.join("sync"), false)?
        || !checked_directory(&archive, false)?
    {
        return Ok(());
    }
    let mut first_error = None;
    for (item_id, change_id) in ids {
        let path = pending_path(&archive, item_id, change_id);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => return Err(CoreError::Corrupt("同步恢复待补记录不是普通文件".into())),
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        let pending: PendingRetry = serde_json::from_slice(&fs::read(&path)?)
            .map_err(|error| CoreError::Corrupt(format!("同步恢复待补记录损坏：{error}")))?;
        if &pending.item_id != item_id || &pending.change_id != change_id {
            return Err(CoreError::Corrupt("同步恢复待补记录名称不一致".into()));
        }
        if let Err(error) = retry_one(&archive, storage, &pending, budget, usage) {
            let pause = terminates_sync(&error);
            if pause {
                first_error = Some(error);
                break;
            }
            if first_error.is_none() {
                first_error = Some(error);
            }
        }
    }
    if let Some(error) = first_error {
        Err(error)
    } else {
        Ok(())
    }
}
