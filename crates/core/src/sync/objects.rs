//! 同步引擎的对象层：内容对象上传/下载、远端快照重建与基线缓存。
//!
//! 大文件一律经 [`scan_file`] / [`read_chunk_bytes`] 流式处理，下载先写图库内
//! 元数据目录的 `staging/sync-*` 临时文件并校验整文件哈希，再原子改名落盘。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::sync::protocol::{
    chunk_plan, read_chunk_bytes, scan_file, sha256_hex, verify_object, ChunkSpec, Commit,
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
                let bytes = download_entry_bytes(remote, entry, stats)?;
                let item = parse_shared_item(entry, bytes)?;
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
                    let bytes = download_entry_bytes(remote, entry, stats)?;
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
        content_files,
    };
    // 用同一套重建规则反校验：路径集合、条目哈希与元数据必须与远端树完全一致。
    let mut check = snapshot.clone();
    check.rebuild_tree()?;
    if check.tree_sha != tree_sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: tree_sha,
            actual: check.tree_sha,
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

fn upload_small_asset(
    remote: &dyn SyncRemote,
    root: &Path,
    snapshot: &Snapshot,
    entry: &TreeEntry,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    let key = ObjectKey::Blob(entry.sha.clone());
    if exists(remote, &key)? {
        return Ok(());
    }
    let Some(bytes) = verify_local_small(root, snapshot, entry) else {
        return Ok(());
    };
    verify_object(&bytes, &entry.sha)?;
    put_tracked(remote, &key, &bytes, stats)
}

fn upload_file_index(
    remote: &dyn SyncRemote,
    entry: &TreeEntry,
    sha256: String,
    size: u64,
    chunks: Vec<ChunkSpec>,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    if sha256 != entry.sha || size != entry.size {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: entry.sha.clone(),
            actual: sha256,
        }));
    }
    let index = FileIndex::new(sha256, size, chunks)?;
    let bytes = index.canonical_bytes();
    let key = ObjectKey::FileIndex(entry.sha.clone());
    if exists(remote, &key)? {
        return Ok(());
    }
    put_tracked(remote, &key, &bytes, stats)
}

fn upload_chunked_asset(
    remote: &dyn SyncRemote,
    root: &Path,
    snapshot: &Snapshot,
    entry: &TreeEntry,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    let local_path = root.join(&entry.path);
    let local_matches = fs::metadata(&local_path)
        .map(|meta| meta.is_file() && meta.len() == entry.size)
        .unwrap_or(false);
    if local_matches {
        let scanned = scan_file(&local_path)?;
        if scanned.size == entry.size && scanned.sha256 == entry.sha && scanned.plan.chunked {
            for (index, spec) in scanned.chunks.iter().enumerate() {
                let key = ObjectKey::Chunk(spec.sha.clone());
                if exists(remote, &key)? {
                    continue;
                }
                let bytes = read_chunk_bytes(&local_path, &scanned.plan, index)?;
                if bytes.len() as u64 != spec.size || sha256_hex(&bytes) != spec.sha {
                    return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                        expected: spec.sha.clone(),
                        actual: sha256_hex(&bytes),
                    }));
                }
                put_tracked(remote, &key, &bytes, stats)?;
            }
            return upload_file_index(
                remote,
                entry,
                scanned.sha256,
                scanned.size,
                scanned.chunks,
                stats,
            );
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
        let key = ObjectKey::Chunk(sha);
        if !exists(remote, &key)? {
            put_tracked(remote, &key, slice, stats)?;
        }
        offset = end;
    }
    upload_file_index(remote, entry, entry.sha.clone(), entry.size, chunks, stats)
}

/// 上传目标快照树引用的全部缺失内容对象（Blob / Chunk / FileIndex）；已存在对象跳过。
pub(crate) fn upload_snapshot_objects(
    remote: &dyn SyncRemote,
    root: &Path,
    snapshot: &Snapshot,
    stats: &mut TransferStats,
) -> Result<(), SyncError> {
    let items_by_path: BTreeMap<&str, &SharedItem> = snapshot
        .items
        .values()
        .map(|item| (item.path.as_str(), item))
        .collect();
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
                let key = ObjectKey::Blob(entry.sha.clone());
                if !exists(remote, &key)? {
                    verify_object(bytes, &entry.sha)?;
                    put_tracked(remote, &key, bytes, stats)?;
                }
            }
            TOMBSTONES_META_PATH => {
                let bytes = snapshot.tombstones_bytes()?;
                if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha {
                    return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                        expected: entry.sha.clone(),
                        actual: sha256_hex(&bytes),
                    }));
                }
                let key = ObjectKey::Blob(entry.sha.clone());
                if !exists(remote, &key)? {
                    verify_object(&bytes, &entry.sha)?;
                    put_tracked(remote, &key, &bytes, stats)?;
                }
            }
            path if path.ends_with("/item.json") => {
                let item = items_by_path.get(path).ok_or_else(|| {
                    SyncError::Invalid(format!("快照缺少条目对象：{path}"))
                })?;
                let bytes = &item.json_bytes;
                if bytes.len() as u64 != entry.size || sha256_hex(bytes) != entry.sha {
                    return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                        expected: entry.sha.clone(),
                        actual: sha256_hex(bytes),
                    }));
                }
                let key = ObjectKey::Blob(entry.sha.clone());
                if !exists(remote, &key)? {
                    verify_object(bytes, &entry.sha)?;
                    put_tracked(remote, &key, bytes, stats)?;
                }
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
                    upload_chunked_asset(remote, root, snapshot, entry, stats)?;
                } else {
                    upload_small_asset(remote, root, snapshot, entry, stats)?;
                }
            }
        }
    }
    Ok(())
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
