//! 基线快照缓存（`cache/baseline.json`）：可删可重建，缺失或损坏时回退远端重建。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use serde::{Deserialize, Serialize};

use crate::sync::protocol::{sha256_hex, Tree, TreeEntry};
use crate::sync::snapshot::{
    canonicalize_tombstones, ItemTombstone, SharedItem, SharedLibrary, Snapshot,
};
use crate::sync::state::{SyncError, SyncPaths};
use crate::util::rfc3339_to_ms;

/// 基线缓存 schema 版本。
const BASELINE_CACHE_VERSION: u32 = 1;
/// 基线缓存文件名。
const BASELINE_CACHE_FILE: &str = "baseline.json";

// ---------------------------------------------------------------- 基线缓存

#[derive(Serialize, Deserialize)]
struct BaselineItemCache {
    id: String,
    path: String,
    json: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
struct BaselineCache {
    v: u32,
    commit: String,
    tree_sha: String,
    assets: BTreeMap<String, TreeEntry>,
    items: Vec<BaselineItemCache>,
    library: serde_json::Value,
    tombstones: Vec<ItemTombstone>,
    content_files: BTreeMap<String, String>,
}

/// 仅借用快照字段的序列化视图：写出基线缓存时不深拷贝条目 JSON DOM、资产表与正文。
#[derive(Serialize)]
struct BorrowedBaselineItem<'a> {
    id: &'a str,
    path: &'a str,
    json: &'a serde_json::Value,
}

#[derive(Serialize)]
struct BorrowedBaselineCache<'a> {
    v: u32,
    commit: &'a str,
    tree_sha: &'a str,
    assets: &'a BTreeMap<String, TreeEntry>,
    items: Vec<BorrowedBaselineItem<'a>>,
    library: &'a serde_json::Value,
    tombstones: Vec<&'a ItemTombstone>,
    content_files: BTreeMap<&'a str, String>,
}

fn hex_encode(bytes: &[u8]) -> String {
    hex_lower(bytes)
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

fn hex_decode(value: &str) -> Result<Vec<u8>, SyncError> {
    if value.len() % 2 != 0 {
        return Err(SyncError::Invalid("基线缓存正文编码非法".to_string()));
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let high = (pair[0] as char).to_digit(16);
        let low = (pair[1] as char).to_digit(16);
        let (Some(high), Some(low)) = (high, low) else {
            return Err(SyncError::Invalid("基线缓存正文编码非法".to_string()));
        };
        out.push(((high << 4) | low) as u8);
    }
    Ok(out)
}

/// 原子写入基线缓存；失败由调用方决定是否忽略。
pub(crate) fn write_baseline_cache(
    paths: &SyncPaths,
    commit: &str,
    snapshot: &Snapshot,
) -> Result<(), SyncError> {
    let cache = BorrowedBaselineCache {
        v: BASELINE_CACHE_VERSION,
        commit,
        tree_sha: &snapshot.tree_sha,
        assets: &snapshot.assets,
        items: snapshot
            .items
            .values()
            .map(|item| BorrowedBaselineItem {
                id: &item.id,
                path: &item.path,
                json: &item.json,
            })
            .collect(),
        library: &snapshot.library.json,
        tombstones: snapshot.tombstones.values().collect(),
        content_files: snapshot
            .content_files
            .iter()
            .map(|(path, bytes)| (path.as_str(), hex_encode(bytes)))
            .collect(),
    };
    fs::create_dir_all(paths.cache_dir())?;
    crate::util::atomic_write_json(&paths.cache_dir().join(BASELINE_CACHE_FILE), &cache)?;
    Ok(())
}

/// 读取并校验基线缓存；缺失、损坏或哈希不匹配返回 `None`（由调用方回退远端重建）。
pub(crate) fn load_baseline_cache(
    paths: &SyncPaths,
    expected_commit: &str,
    expected_tree: Option<&str>,
) -> Option<Snapshot> {
    try_load_baseline_cache(paths, expected_commit, expected_tree).ok()
}

fn try_load_baseline_cache(
    paths: &SyncPaths,
    expected_commit: &str,
    expected_tree: Option<&str>,
) -> Result<Snapshot, SyncError> {
    let path = paths.cache_dir().join(BASELINE_CACHE_FILE);
    let bytes = fs::read(&path)?;
    let cache: BaselineCache = serde_json::from_slice(&bytes)?;
    // 原始 JSON 文本可能达数十 MB；解析后立即释放，避免与快照 DOM 同时在内存驻留。
    drop(bytes);
    if cache.v != BASELINE_CACHE_VERSION || cache.commit != expected_commit {
        return Err(SyncError::Invalid("基线缓存版本或提交不匹配".to_string()));
    }
    if let Some(expected) = expected_tree {
        if cache.tree_sha != expected {
            return Err(SyncError::Invalid("基线缓存树哈希不匹配".to_string()));
        }
    }
    let mut items: BTreeMap<String, SharedItem> = BTreeMap::new();
    for cached in cache.items {
        if cached.id.trim().is_empty() || cached.path.trim().is_empty() {
            return Err(SyncError::Invalid("基线缓存条目非法".to_string()));
        }
        let json = cached.json;
        let json_bytes = serde_json::to_vec(&json)?;
        let json_sha = sha256_hex(&json_bytes);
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
        if items.contains_key(&cached.id) {
            return Err(SyncError::Invalid("基线缓存条目重复".to_string()));
        }
        items.insert(
            cached.id.clone(),
            SharedItem {
                id: cached.id,
                path: cached.path,
                updated_at_ms,
                rev,
                deleted,
                json,
                json_sha,
                json_bytes,
            },
        );
    }
    if !cache.library.get("library").is_some_and(|v| v.is_object()) {
        return Err(SyncError::Invalid("基线缓存库元数据非法".to_string()));
    }
    let library_bytes = serde_json::to_vec(&cache.library)?;
    let library_sha = sha256_hex(&library_bytes);
    let library = SharedLibrary {
        json: cache.library,
        sha: library_sha,
        bytes: library_bytes,
    };
    let tombstones = canonicalize_tombstones(cache.tombstones);
    let mut content_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (path, encoded) in &cache.content_files {
        let bytes = hex_decode(encoded)?;
        if let Some(entry) = cache.assets.get(path) {
            if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha {
                return Err(SyncError::Invalid("基线缓存正文哈希不匹配".to_string()));
            }
            content_files.insert(path.clone(), bytes);
        }
    }
    let mut snapshot = Snapshot {
        assets: cache.assets,
        items,
        library,
        tombstones,
        tree: Tree::new(Vec::new())?,
        tree_sha: String::new(),
        excluded_video_paths: BTreeSet::new(),
        excluded_item_ids: BTreeSet::new(),
        excluded_item_dirs: BTreeSet::new(),
        excluded_scope_paths: BTreeSet::new(),
        content_files,
        skipped_oversize: Vec::new(),
    };
    snapshot.rebuild_tree()?;
    if snapshot.tree_sha != cache.tree_sha {
        return Err(SyncError::Invalid("基线缓存树哈希不匹配".to_string()));
    }
    Ok(snapshot)
}
