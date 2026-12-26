//! 同步引擎的对象层：内容对象上传/下载、远端快照重建与基线缓存。
//!
//! 大文件一律经 [`scan_file`] / [`read_chunk_bytes`] 流式处理，下载先写图库内
//! 元数据目录的 `staging/sync-*` 临时文件并校验整文件哈希，再原子改名落盘。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::sync::progress::{
    ProgressTracker, SyncControl, MAX_UPLOAD_CONCURRENCY,
};
use crate::sync::protocol::{
    chunk_plan, read_chunk_bytes, scan_file, sha256_hex, verify_object, ChunkPlan, ChunkSpec, Commit,
    FileIndex, ObjectKey, ProtocolError, Tree, TreeEntry, OBJECT_VERSION,
};
use crate::sync::remote::{RemoteError, SyncRemote};
use crate::sync::snapshot::{
    canonicalize_tombstones, ItemTombstone, SharedItem, SharedLibrary, Snapshot,
    LIBRARY_META_PATH, TOMBSTONES_META_PATH,
};
use crate::sync::state::SyncError;
use crate::util::{new_ulid, rfc3339_to_ms};

/// 一次同步的远端对象传输统计（含树/提交 JSON 对象）。
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct TransferStats {
    /// 上传对象数。
    pub uploaded_objects: usize,
    /// 下载对象数。
    pub downloaded_objects: usize,
    /// 上传原始字节数。
    pub uploaded_bytes: u64,
    /// 下载原始字节数。
    pub downloaded_bytes: u64,
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

fn missing_object(key: &ObjectKey) -> SyncError {
    SyncError::Remote(RemoteError::protocol(format!(
        "云端缺少对象 {}",
        key.relative_path()
    )))
}

/// 读取对象并按传输统计记账。
pub(crate) fn get_tracked(
    remote: &dyn SyncRemote,
    key: &ObjectKey,
    stats: &mut TransferStats,
) -> Result<Option<Vec<u8>>, SyncError> {
    if remote.is_paused() {
        return Err(SyncError::Paused);
    }
    let bytes = remote.get_object(key)?;
    if let Some(bytes) = &bytes {
        stats.downloaded_objects += 1;
        stats.downloaded_bytes = stats.downloaded_bytes.saturating_add(bytes.len() as u64);
    }
    Ok(bytes)
}

/// 读取对象但不计入内容传输统计（仅用于头部提交/树对象定位）。
pub(crate) fn get_untracked(
    remote: &dyn SyncRemote,
    key: &ObjectKey,
) -> Result<Option<Vec<u8>>, SyncError> {
    Ok(remote.get_object(key)?)
}

/// 上传对象并按传输统计记账。
pub(crate) fn put_tracked(
    remote: &dyn SyncRemote,
    key: &ObjectKey,
    bytes: &[u8],
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    remote.put_object(key, bytes)?;
    stats.uploaded_objects += 1;
    stats.uploaded_bytes = stats.uploaded_bytes.saturating_add(bytes.len() as u64);
    Ok(())
}

fn exists(remote: &dyn SyncRemote, key: &ObjectKey) -> Result<bool, SyncError> {
    Ok(remote.object_exists(key)?)
}

fn verify_file_index_matches(entry: &TreeEntry, index: &FileIndex) -> Result<(), SyncError> {
    if index.sha256 != entry.sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: entry.sha.clone(),
            actual: index.sha256.clone(),
        }));
    }
    if index.size != entry.size {
        return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
            "FileIndex 大小 {} 与树条目 {} 不一致",
            index.size, entry.size
        ))));
    }
    let plan = chunk_plan(entry.size)?;
    if plan.chunk_sizes.len() != index.chunks.len()
        || plan
            .chunk_sizes
            .iter()
            .zip(&index.chunks)
            .any(|(expected, chunk)| *expected != chunk.size)
    {
        return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
            "FileIndex 分块布局与文件 {} 的大小不一致",
            entry.path
        ))));
    }
    Ok(())
}

fn load_file_index(
    remote: &dyn SyncRemote,
    entry: &TreeEntry,
    stats: &mut TransferStats,
) -> Result<FileIndex, SyncError> {
    let key = ObjectKey::FileIndex(entry.sha.clone());
    let bytes = get_tracked(remote, &key, stats)?.ok_or_else(|| missing_object(&key))?;
    let index = FileIndex::parse(&bytes)?;
    verify_file_index_matches(entry, &index)?;
    Ok(index)
}

/// 读取树条目对应的完整字节（用于条目 `item.json`、库元数据、墓碑与正文）。
///
/// 超过分块阈值时按 `FileIndex` 逐块读取并校验整文件哈希。
pub(crate) fn download_entry_bytes(
    remote: &dyn SyncRemote,
    entry: &TreeEntry,
    stats: &mut TransferStats,
) -> Result<Vec<u8>, SyncError> {
    if !entry.chunked {
        let key = ObjectKey::Blob(entry.sha.clone());
        let bytes = get_tracked(remote, &key, stats)?.ok_or_else(|| missing_object(&key))?;
        if bytes.len() as u64 != entry.size {
            return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                "对象 {} 大小 {} 与树条目 {} 不一致",
                key.relative_path(),
                bytes.len(),
                entry.size
            ))));
        }
        verify_object(&bytes, &entry.sha)?;
        return Ok(bytes);
    }
    let index = load_file_index(remote, entry, stats)?;
    let mut out: Vec<u8> = Vec::with_capacity(
        usize::try_from(entry.size.min(64 * 1024 * 1024)).unwrap_or(0),
    );
    for chunk in &index.chunks {
        let key = ObjectKey::Chunk(chunk.sha.clone());
        let bytes = get_tracked(remote, &key, stats)?.ok_or_else(|| missing_object(&key))?;
        if bytes.len() as u64 != chunk.size {
            return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                "分块 {} 大小 {} 与 FileIndex {} 不一致",
                key.relative_path(),
                bytes.len(),
                chunk.size
            ))));
        }
        verify_object(&bytes, &chunk.sha)?;
        out.extend_from_slice(&bytes);
    }
    if out.len() as u64 != entry.size {
        return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
            "文件 {} 总大小 {} 与树条目 {} 不一致",
            entry.path,
            out.len(),
            entry.size
        ))));
    }
    verify_object(&out, &entry.sha)?;
    Ok(out)
}

pub(crate) fn install_temp(temp: &Path, dest: &Path) -> Result<(), SyncError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::rename(temp, dest) {
        Ok(()) => Ok(()),
        Err(first) => {
            if dest.exists() {
                let _ = fs::remove_file(dest);
                if fs::rename(temp, dest).is_ok() {
                    return Ok(());
                }
            }
            let _ = fs::remove_file(temp);
            Err(SyncError::Io(format!(
                "写入 {} 失败：{first}",
                dest.file_name().and_then(|name| name.to_str()).unwrap_or("文件")
            )))
        }
    }
}

/// 通过 `staging` 临时文件把内存字节原子写入 `dest`。
pub(crate) fn install_bytes(
    dest: &Path,
    bytes: &[u8],
    staging: &Path,
) -> Result<(), SyncError> {
    fs::create_dir_all(staging)?;
    let temp = staging.join(format!("{}.part", new_ulid()));
    let result = (|| -> Result<(), SyncError> {
        fs::write(&temp, bytes)?;
        install_temp(&temp, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 清理本次同步的临时目录（并尝试移除空的 `staging/` 父目录）。
pub(crate) fn cleanup_staging(staging: &Path) {
    let _ = fs::remove_dir_all(staging);
    if let Some(parent) = staging.parent() {
        let _ = fs::remove_dir(parent);
    }
}

/// 流式下载树条目到 `dest`：先写 `staging` 临时文件并校验整文件哈希，再原子改名。
pub(crate) fn download_entry_to_file(
    remote: &dyn SyncRemote,
    entry: &TreeEntry,
    dest: &Path,
    staging: &Path,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    fs::create_dir_all(staging)?;
    let temp = staging.join(format!("{}.part", new_ulid()));
    let result = (|| -> Result<(), SyncError> {
        if !entry.chunked {
            let key = ObjectKey::Blob(entry.sha.clone());
            let bytes = get_tracked(remote, &key, stats)?.ok_or_else(|| missing_object(&key))?;
            if bytes.len() as u64 != entry.size {
                return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                    "对象 {} 大小 {} 与树条目 {} 不一致",
                    key.relative_path(),
                    bytes.len(),
                    entry.size
                ))));
            }
            verify_object(&bytes, &entry.sha)?;
            fs::write(&temp, &bytes)?;
            return install_temp(&temp, dest);
        }
        let index = load_file_index(remote, entry, stats)?;
        let mut file = File::create(&temp)?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        for chunk in &index.chunks {
            let key = ObjectKey::Chunk(chunk.sha.clone());
            let bytes = get_tracked(remote, &key, stats)?.ok_or_else(|| missing_object(&key))?;
            if bytes.len() as u64 != chunk.size {
                return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                    "分块 {} 大小 {} 与 FileIndex {} 不一致",
                    key.relative_path(),
                    bytes.len(),
                    chunk.size
                ))));
            }
            verify_object(&bytes, &chunk.sha)?;
            hasher.update(&bytes);
            total = total.saturating_add(bytes.len() as u64);
            file.write_all(&bytes)?;
        }
        file.sync_all()?;
        drop(file);
        if total != entry.size {
            return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                "文件 {} 总大小 {} 与树条目 {} 不一致",
                entry.path, total, entry.size
            ))));
        }
        let actual = hex_lower(&hasher.finalize());
        if actual != entry.sha {
            return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                expected: entry.sha.clone(),
                actual,
            }));
        }
        install_temp(&temp, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[derive(Deserialize)]
struct TombstonesDoc {
    v: u32,
    #[serde(default)]
    items: Vec<ItemTombstone>,
}

fn parse_shared_item(entry: &TreeEntry, bytes: Vec<u8>) -> Result<SharedItem, SyncError> {
    let json: serde_json::Value = serde_json::from_slice(&bytes)?;
    let id = json
        .get("id")
        .and_then(|value| value.as_str())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            SyncError::Protocol(ProtocolError::InvalidField(format!(
                "条目 {} 缺少 id",
                entry.path
            )))
        })?
        .to_string();
    let updated_at_ms = json
        .get("updated_at")
        .and_then(|value| value.as_str())
        .and_then(rfc3339_to_ms)
        .unwrap_or(0);
    let rev = json.get("rev").and_then(|value| value.as_u64()).unwrap_or(0);
    let deleted = json
        .get("deleted_at")
        .and_then(|value| value.as_str())
        .is_some_and(|value| !value.trim().is_empty());
    Ok(SharedItem {
        id,
        path: entry.path.clone(),
        updated_at_ms,
        rev,
        deleted,
        json,
        json_sha: entry.sha.clone(),
        json_bytes: bytes,
    })
}

/// 由远端树与对象重建完整快照（条目、库元数据、墓碑、正文与资产表）。
pub(crate) fn build_remote_snapshot(
    remote: &dyn SyncRemote,
    tree: &Tree,
    expected_tree_sha: &str,
    stats: &mut TransferStats,
) -> Result<Snapshot, SyncError> {
    build_remote_snapshot_with_base(remote, tree, expected_tree_sha, stats, None)
}

/// 由远端树重建快照，可复用可信基线中与当前树条目同哈希的条目/正文对象，避免全量回读。
///
/// 仅当条目路径、`sha256`、字节长度与基线完全一致且本地复核哈希通过时才复用；
/// 新条目、变更条目与基线缺失/损坏时的回退路径仍逐对象 GET（远端缺失即报错）。
/// 复用不会跳过树哈希复算：最终合成树哈希必须等于 `expected_tree_sha`。
pub(crate) fn build_remote_snapshot_with_base(
    remote: &dyn SyncRemote,
    tree: &Tree,
    expected_tree_sha: &str,
    stats: &mut TransferStats,
    base: Option<&Snapshot>,
) -> Result<Snapshot, SyncError> {
    let tree_sha = tree.sha();
    if tree_sha != expected_tree_sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: expected_tree_sha.to_string(),
            actual: tree_sha,
        }));
    }
    let mut assets: BTreeMap<String, TreeEntry> = BTreeMap::new();
    let mut items: BTreeMap<String, SharedItem> = BTreeMap::new();
    let mut content_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut library: Option<SharedLibrary> = None;
    let mut tombstones: Option<BTreeMap<String, ItemTombstone>> = None;
    let base_items_by_path: BTreeMap<&str, &SharedItem> = base
        .map(|snapshot| {
            snapshot
                .items
                .values()
                .map(|item| (item.path.as_str(), item))
                .collect()
        })
        .unwrap_or_default();

    for entry in &tree.entries {
        match entry.path.as_str() {
            LIBRARY_META_PATH => {
                let bytes = download_entry_bytes(remote, entry, stats)?;
                let json: serde_json::Value = serde_json::from_slice(&bytes)?;
                if !json.get("library").is_some_and(|value| value.is_object()) {
                    return Err(SyncError::Protocol(ProtocolError::InvalidField(
                        "共享库元数据缺少 library 对象".to_string(),
                    )));
                }
                library = Some(SharedLibrary {
                    json,
                    sha: entry.sha.clone(),
                    bytes,
                });
            }
            TOMBSTONES_META_PATH => {
                let bytes = download_entry_bytes(remote, entry, stats)?;
                let doc: TombstonesDoc = serde_json::from_slice(&bytes).map_err(|error| {
                    SyncError::Protocol(ProtocolError::InvalidJson(error.to_string()))
                })?;
                if doc.v != OBJECT_VERSION {
                    return Err(SyncError::Protocol(ProtocolError::UnsupportedVersion {
                        field: "v",
                        found: doc.v,
                        expected: OBJECT_VERSION,
                    }));
                }
                tombstones = Some(canonicalize_tombstones(doc.items));
            }
            path if path.ends_with("/item.json") => {
                let reused = base_items_by_path.get(&path).and_then(|item| {
                    (item.json_sha == entry.sha
                        && item.json_bytes.len() as u64 == entry.size
                        && sha256_hex(&item.json_bytes) == entry.sha)
                        .then(|| (*item).clone())
                });
                let item = match reused {
                    Some(item) => item,
                    None => {
                        let bytes = download_entry_bytes(remote, entry, stats)?;
                        parse_shared_item(entry, bytes)?
                    }
                };
                if items.contains_key(&item.id) {
                    return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                        "远端条目标识重复：{}",
                        item.id
                    ))));
                }
                items.insert(item.id.clone(), item);
            }
            path => {
                if path.ends_with("/files/content.md") {
                    let reused = base.and_then(|snapshot| {
                        let asset = snapshot.assets.get(path)?;
                        if asset.sha != entry.sha
                            || asset.size != entry.size
                            || asset.chunked != entry.chunked
                        {
                            return None;
                        }
                        snapshot
                            .content_files
                            .get(path)
                            .filter(|bytes| {
                                bytes.len() as u64 == entry.size
                                    && sha256_hex(bytes) == entry.sha
                            })
                            .cloned()
                    });
                    let bytes = match reused {
                        Some(bytes) => bytes,
                        None => download_entry_bytes(remote, entry, stats)?,
                    };
                    content_files.insert(path.to_string(), bytes);
                }
                assets.insert(path.to_string(), entry.clone());
            }
        }
    }

    let library = library.ok_or_else(|| {
        SyncError::Protocol(ProtocolError::InvalidField(
            "远端树缺少 meta/library.json".to_string(),
        ))
    })?;
    let tombstones = tombstones.ok_or_else(|| {
        SyncError::Protocol(ProtocolError::InvalidField(
            "远端树缺少 meta/tombstones.json".to_string(),
        ))
    })?;
    let snapshot = Snapshot {
        assets,
        items,
        library,
        tombstones,
        tree: tree.clone(),
        tree_sha: tree_sha.clone(),
        excluded_video_paths: BTreeSet::new(),
        excluded_item_ids: BTreeSet::new(),
        excluded_item_dirs: BTreeSet::new(),
        excluded_scope_paths: BTreeSet::new(),
        content_files,
        skipped_oversize: Vec::new(),
    };
    // 用同一套重建规则反校验：路径集合、条目哈希与元数据必须与远端树完全一致。
    let check_tree = snapshot.compose_tree()?;
    let checked_sha = check_tree.sha();
    if checked_sha != tree_sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: tree_sha,
            actual: checked_sha,
        }));
    }
    Ok(snapshot)
}

/// 从远端按提交哈希重建基线快照（缓存缺失/损坏时的回退）。
pub(crate) fn rebuild_baseline_from_remote(
    remote: &dyn SyncRemote,
    commit_sha: &str,
    stats: &mut TransferStats,
) -> Result<Snapshot, SyncError> {
    let commit_key = ObjectKey::Commit(commit_sha.to_string());
    let commit_bytes =
        get_untracked(remote, &commit_key)?.ok_or_else(|| missing_object(&commit_key))?;
    let commit = Commit::parse(&commit_bytes)?;
    if commit.sha() != commit_sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: commit_sha.to_string(),
            actual: commit.sha(),
        }));
    }
    let tree_key = ObjectKey::Tree(commit.tree.clone());
    let tree_bytes = get_untracked(remote, &tree_key)?.ok_or_else(|| missing_object(&tree_key))?;
    let tree = Tree::parse(&tree_bytes)?;
    if tree.sha() != commit.tree {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: commit.tree,
            actual: tree.sha(),
        }));
    }
    build_remote_snapshot(remote, &tree, &tree.sha(), stats)
}

// ---------------------------------------------------------------- 对象上传

/// 上传批次结果：即使中途暂停或失败，也返回已成功上传对象的统计。
pub(crate) struct UploadBatch {
    /// 实际新上传的对象数。
    pub uploaded_objects: usize,
    /// 实际新上传的原始字节数。
    pub uploaded_bytes: u64,
    /// 批次结果（暂停返回 [`SyncError::Paused`]，不是失败）。
    pub result: Result<(), SyncError>,
}

enum TaskPayload<'a> {
    RefBytes(&'a [u8]),
    OwnedBytes(Vec<u8>),
    SmallAsset(&'a TreeEntry),
    ChunkFile {
        path: PathBuf,
        plan: Arc<ChunkPlan>,
        index: usize,
        spec: ChunkSpec,
    },
    ChunkMemory {
        bytes: &'a [u8],
        offset: usize,
        len: usize,
        sha: String,
    },
}

struct UploadTask<'a> {
    key: ObjectKey,
    size: u64,
    payload: TaskPayload<'a>,
}

fn verify_local_small(root: &Path, snapshot: &Snapshot, entry: &TreeEntry) -> Option<Vec<u8>> {
    let path = root.join(&entry.path);
    if let Ok(meta) = fs::metadata(&path) {
        if meta.is_file() && meta.len() == entry.size {
            if let Ok(bytes) = fs::read(&path) {
                if bytes.len() as u64 == entry.size && sha256_hex(&bytes) == entry.sha {
                    return Some(bytes);
                }
            }
        }
    }
    snapshot
        .content_files
        .get(&entry.path)
        .filter(|bytes| bytes.len() as u64 == entry.size && sha256_hex(bytes) == entry.sha)
        .cloned()
}

fn plan_chunked_asset<'a>(
    root: &Path,
    snapshot: &'a Snapshot,
    entry: &'a TreeEntry,
    tasks: &mut Vec<UploadTask<'a>>,
) -> Result<(), SyncError> {
    let local_path = root.join(&entry.path);
    let local_matches = fs::metadata(&local_path)
        .map(|meta| meta.is_file() && meta.len() == entry.size)
        .unwrap_or(false);
    if local_matches {
        let scanned = match scan_file(&local_path) {
            Ok(scanned) => scanned,
            Err(ProtocolError::TooLarge { size, .. }) => {
                return Err(SyncError::TooLarge {
                    path: entry.path.clone(),
                    size,
                })
            }
            Err(other) => return Err(SyncError::Protocol(other)),
        };
        if scanned.size == entry.size && scanned.sha256 == entry.sha && scanned.plan.chunked {
            let plan = Arc::new(scanned.plan.clone());
            for (index, spec) in scanned.chunks.iter().enumerate() {
                tasks.push(UploadTask {
                    key: ObjectKey::Chunk(spec.sha.clone()),
                    size: spec.size,
                    payload: TaskPayload::ChunkFile {
                        path: local_path.clone(),
                        plan: plan.clone(),
                        index,
                        spec: spec.clone(),
                    },
                });
            }
            let index = FileIndex::new(scanned.sha256, scanned.size, scanned.chunks)?;
            let bytes = index.canonical_bytes();
            tasks.push(UploadTask {
                key: ObjectKey::FileIndex(entry.sha.clone()),
                size: bytes.len() as u64,
                payload: TaskPayload::OwnedBytes(bytes),
            });
            return Ok(());
        }
    }
    let Some(bytes) = snapshot.content_files.get(&entry.path) else {
        return Ok(());
    };
    if bytes.len() as u64 != entry.size || sha256_hex(bytes) != entry.sha {
        return Ok(());
    }
    let plan = chunk_plan(entry.size)?;
    let mut chunks = Vec::with_capacity(plan.chunk_sizes.len());
    let mut offset = 0usize;
    for size in &plan.chunk_sizes {
        let end = offset + *size as usize;
        let slice = &bytes[offset..end];
        let sha = sha256_hex(slice);
        chunks.push(ChunkSpec {
            sha: sha.clone(),
            size: *size,
        });
        tasks.push(UploadTask {
            key: ObjectKey::Chunk(sha.clone()),
            size: *size,
            payload: TaskPayload::ChunkMemory {
                bytes,
                offset,
                len: *size as usize,
                sha,
            },
        });
        offset = end;
    }
    let index = FileIndex::new(entry.sha.clone(), entry.size, chunks)?;
    let index_bytes = index.canonical_bytes();
    tasks.push(UploadTask {
        key: ObjectKey::FileIndex(entry.sha.clone()),
        size: index_bytes.len() as u64,
        payload: TaskPayload::OwnedBytes(index_bytes),
    });
    Ok(())
}

fn plan_upload_tasks<'a>(
    root: &Path,
    snapshot: &'a Snapshot,
) -> Result<Vec<UploadTask<'a>>, SyncError> {
    let items_by_path: BTreeMap<&str, &SharedItem> = snapshot
        .items
        .values()
        .map(|item| (item.path.as_str(), item))
        .collect();
    let mut tasks: Vec<UploadTask<'a>> = Vec::new();
    for entry in &snapshot.tree.entries {
        match entry.path.as_str() {
            LIBRARY_META_PATH => {
                let bytes = &snapshot.library.bytes;
                if bytes.len() as u64 != entry.size || sha256_hex(bytes) != entry.sha {
                    return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                        expected: entry.sha.clone(),
                        actual: sha256_hex(bytes),
                    }));
                }
                tasks.push(UploadTask {
                    key: ObjectKey::Blob(entry.sha.clone()),
                    size: entry.size,
                    payload: TaskPayload::RefBytes(bytes),
                });
            }
            TOMBSTONES_META_PATH => {
                let bytes = snapshot.tombstones_bytes()?;
                if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha {
                    return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                        expected: entry.sha.clone(),
                        actual: sha256_hex(&bytes),
                    }));
                }
                tasks.push(UploadTask {
                    key: ObjectKey::Blob(entry.sha.clone()),
                    size: entry.size,
                    payload: TaskPayload::OwnedBytes(bytes),
                });
            }
            path if path.ends_with("/item.json") => {
                let item = items_by_path
                    .get(path)
                    .ok_or_else(|| SyncError::Invalid(format!("快照缺少条目对象：{path}")))?;
                let bytes = &item.json_bytes;
                if bytes.len() as u64 != entry.size || sha256_hex(bytes) != entry.sha {
                    return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                        expected: entry.sha.clone(),
                        actual: sha256_hex(bytes),
                    }));
                }
                tasks.push(UploadTask {
                    key: ObjectKey::Blob(entry.sha.clone()),
                    size: entry.size,
                    payload: TaskPayload::RefBytes(bytes),
                });
            }
            _ => {
                let asset = snapshot.assets.get(&entry.path).ok_or_else(|| {
                    SyncError::Invalid(format!("快照缺少资产对象：{}", entry.path))
                })?;
                if asset.sha != entry.sha || asset.size != entry.size || asset.chunked != entry.chunked
                {
                    return Err(SyncError::Invalid(format!(
                        "树条目与资产表不一致：{}",
                        entry.path
                    )));
                }
                if entry.chunked {
                    plan_chunked_asset(root, snapshot, entry, &mut tasks)?;
                } else {
                    tasks.push(UploadTask {
                        key: ObjectKey::Blob(entry.sha.clone()),
                        size: entry.size,
                        payload: TaskPayload::SmallAsset(entry),
                    });
                }
            }
        }
    }
    // 内容寻址对象去重：相同键只上传一次（小文件保留全部任务以兼容本地校验失败的兜底语义）。
    let mut seen: BTreeSet<String> = BTreeSet::new();
    tasks.retain(|task| match &task.payload {
        TaskPayload::SmallAsset(_) => true,
        _ => seen.insert(task.key.relative_path()),
    });
    Ok(tasks)
}

struct MemoryBudget {
    cap: u64,
    used: Mutex<u64>,
    cv: Condvar,
}

struct BudgetPermit<'a> {
    budget: &'a MemoryBudget,
    bytes: u64,
}

impl MemoryBudget {
    fn new(cap: u64) -> Self {
        Self {
            cap: cap.max(1),
            used: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn acquire(&self, bytes: u64) -> BudgetPermit<'_> {
        let want = bytes.min(self.cap);
        let mut used = self
            .used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *used > 0 && *used + want > self.cap {
            used = self
                .cv
                .wait(used)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *used += want;
        BudgetPermit {
            budget: self,
            bytes: want,
        }
    }
}

impl Drop for BudgetPermit<'_> {
    fn drop(&mut self) {
        let mut used = self
            .budget
            .used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *used = used.saturating_sub(self.bytes);
        self.budget.cv.notify_all();
    }
}

fn execute_upload_task(
    remote: &dyn SyncRemote,
    root: &Path,
    snapshot: &Snapshot,
    control: &dyn SyncControl,
    tracker: &ProgressTracker<'_>,
    budget: &MemoryBudget,
    task: &UploadTask<'_>,
) -> Result<(bool, u64), SyncError> {
    if control.is_paused() || remote.is_paused() {
        return Err(SyncError::Paused);
    }
    let rel = task.key.relative_path();
    if tracker.is_completed(&rel) {
        tracker.record_object_done(Some(&rel), 0);
        return Ok((false, 0));
    }
    if exists(remote, &task.key)? {
        tracker.record_object_done(Some(&rel), 0);
        return Ok((false, 0));
    }
    if control.is_paused() || remote.is_paused() {
        return Err(SyncError::Paused);
    }
    match &task.payload {
        TaskPayload::RefBytes(bytes) => {
            remote.put_object(&task.key, bytes)?;
            tracker.record_object_done(Some(&rel), bytes.len() as u64);
            Ok((true, bytes.len() as u64))
        }
        TaskPayload::OwnedBytes(bytes) => {
            remote.put_object(&task.key, bytes)?;
            tracker.record_object_done(Some(&rel), bytes.len() as u64);
            Ok((true, bytes.len() as u64))
        }
        TaskPayload::SmallAsset(entry) => {
            let _permit = budget.acquire(task.size);
            let Some(bytes) = verify_local_small(root, snapshot, entry) else {
                // 本地文件缺失或已变化：保持既有语义跳过，不假报完成。
                tracker.record_object_done(None, 0);
                return Ok((false, 0));
            };
            verify_object(&bytes, &entry.sha)?;
            remote.put_object(&task.key, &bytes)?;
            tracker.record_object_done(Some(&rel), bytes.len() as u64);
            Ok((true, bytes.len() as u64))
        }
        TaskPayload::ChunkFile {
            path,
            plan,
            index,
            spec,
        } => {
            let _permit = budget.acquire(task.size);
            let bytes = read_chunk_bytes(path, plan, *index)?;
            if bytes.len() as u64 != spec.size || sha256_hex(&bytes) != spec.sha {
                return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                    expected: spec.sha.clone(),
                    actual: sha256_hex(&bytes),
                }));
            }
            remote.put_object(&task.key, &bytes)?;
            tracker.record_object_done(Some(&rel), bytes.len() as u64);
            Ok((true, bytes.len() as u64))
        }
        TaskPayload::ChunkMemory {
            bytes,
            offset,
            len,
            sha,
        } => {
            let slice = &bytes[*offset..*offset + *len];
            if slice.len() != *len || sha256_hex(slice) != *sha {
                return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                    expected: sha.clone(),
                    actual: sha256_hex(slice),
                }));
            }
            remote.put_object(&task.key, slice)?;
            tracker.record_object_done(Some(&rel), slice.len() as u64);
            Ok((true, slice.len() as u64))
        }
    }
}

/// 上传目标快照树引用的全部缺失内容对象（Blob / Chunk / FileIndex）。
///
/// - 已有断点进度中的对象键直接跳过；其余对象保留远端存在性校验；
/// - 有界并发（默认 3，可经 [`SyncControl::upload_concurrency`] 调整），
///   并发驻留缓冲受 [`SyncControl::max_upload_buffer_bytes`] 约束；
/// - 暂停在对象/分块边界生效并返回 [`SyncError::Paused`]，不记为失败。
pub(crate) fn upload_snapshot_objects(
    remote: &dyn SyncRemote,
    root: &Path,
    snapshot: &Snapshot,
    tracker: &ProgressTracker<'_>,
    control: &dyn SyncControl,
) -> UploadBatch {
    let tasks = match plan_upload_tasks(root, snapshot) {
        Ok(tasks) => tasks,
        Err(error) => {
            return UploadBatch {
                uploaded_objects: 0,
                uploaded_bytes: 0,
                result: Err(error),
            }
        }
    };
    let total_bytes: u64 = tasks.iter().map(|task| task.size).sum();
    let snapshot_bytes: u64 = snapshot.assets.values().map(|entry| entry.size).sum();
    let completed_keys = tracker.completed_keys();
    let bytes_completed_before: u64 = tasks
        .iter()
        .filter(|task| completed_keys.contains(&task.key.relative_path()))
        .map(|task| task.size)
        .sum();
    tracker.begin_upload(
        snapshot.items.len(),
        snapshot.assets.len(),
        snapshot_bytes,
        tasks.len(),
        total_bytes,
        bytes_completed_before,
        &snapshot.skipped_oversize,
    );
    if tasks.is_empty() {
        return UploadBatch {
            uploaded_objects: 0,
            uploaded_bytes: 0,
            result: Ok(()),
        };
    }
    if control.is_paused() || remote.is_paused() {
        return UploadBatch {
            uploaded_objects: 0,
            uploaded_bytes: 0,
            result: Err(SyncError::Paused),
        };
    }
    let concurrency = control
        .upload_concurrency()
        .clamp(1, MAX_UPLOAD_CONCURRENCY)
        .min(tasks.len());
    let max_payload = tasks.iter().map(|task| task.size).max().unwrap_or(0);
    let cap = control.max_upload_buffer_bytes().max(max_payload).max(1);
    let budget = MemoryBudget::new(cap);
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let results: Vec<Mutex<Option<Result<(bool, u64), SyncError>>>> = (0..tasks.len())
        .map(|_| Mutex::new(None))
        .collect();
    std::thread::scope(|scope| {
        for _ in 0..concurrency {
            scope.spawn(|| loop {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let index = next.fetch_add(1, Ordering::SeqCst);
                if index >= tasks.len() {
                    break;
                }
                let outcome = execute_upload_task(
                    remote,
                    root,
                    snapshot,
                    control,
                    tracker,
                    &budget,
                    &tasks[index],
                );
                let failed = outcome.is_err();
                if failed {
                    stop.store(true, Ordering::SeqCst);
                }
                *results[index]
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(outcome);
                if failed {
                    break;
                }
            });
        }
    });
    let mut uploaded_objects = 0usize;
    let mut uploaded_bytes = 0u64;
    let mut first_error: Option<SyncError> = None;
    let mut paused_error = false;
    for slot in results {
        let value = slot
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match value {
            Some(Ok((uploaded, bytes))) => {
                if uploaded {
                    uploaded_objects += 1;
                    uploaded_bytes = uploaded_bytes.saturating_add(bytes);
                }
            }
            Some(Err(error)) => {
                if matches!(error, SyncError::Paused) {
                    paused_error = true;
                } else if first_error.is_none() {
                    first_error = Some(error);
                }
            }
            None => {}
        }
    }
    let result = if let Some(error) = first_error {
        Err(error)
    } else if paused_error || control.is_paused() || remote.is_paused() {
        Err(SyncError::Paused)
    } else {
        Ok(())
    };
    UploadBatch {
        uploaded_objects,
        uploaded_bytes,
        result,
    }
}

/// 上传树对象 `t/<sha>`；已存在则跳过。
pub(crate) fn upload_tree_object(
    remote: &dyn SyncRemote,
    tree: &Tree,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    let bytes = tree.canonical_bytes();
    let sha = sha256_hex(&bytes);
    let key = ObjectKey::Tree(sha);
    if exists(remote, &key)? {
        return Ok(());
    }
    verify_object(&bytes, key.sha())?;
    put_tracked(remote, &key, &bytes, stats)
}

/// 上传提交对象 `m/<sha>`；已存在则跳过。
pub(crate) fn upload_commit_object(
    remote: &dyn SyncRemote,
    commit: &Commit,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    let bytes = commit.canonical_bytes();
    let sha = commit.sha();
    let key = ObjectKey::Commit(sha);
    if exists(remote, &key)? {
        return Ok(());
    }
    verify_object(&bytes, key.sha())?;
    put_tracked(remote, &key, &bytes, stats)
}

/// 供引擎清理临时文件用的路径辅助（保留 `staging` 父目录以便移除空目录）。
pub(crate) fn staging_path(root: &Path, nonce: &str) -> PathBuf {
    crate::meta_dir(root)
        .join("staging")
        .join(format!("sync-{nonce}"))
}
