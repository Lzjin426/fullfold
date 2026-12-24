//! 冲突视图、无损解决与 10 秒撤销。
//!
//! 冲突记录、已解决记录与撤销快照全部位于库外
//! `<config_dir>/sync/libraries/<library_id>/conflicts/` 下，绝不写进图库目录：
//!
//! - `conflicts/<id>.json`：待处理的开放冲突；
//! - `conflicts/resolved/<id>.json`：已解决（保留全文，供历史核对与撤销恢复）；
//! - `conflicts/undo/<token>.json`：10 秒撤销所需的原始 `item.json`/`content.md` 字节与副本路径。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::sync::engine::SyncEngine;
use crate::sync::merge::{ConflictRecordDraft, WordDiffSegment, word_diff};
use crate::sync::protocol::sha256_hex;
use crate::sync::state::SyncError;
use crate::sync_manifest::{is_excluded_path, normalize_rel_path};
use crate::util::{atomic_write, atomic_write_json, ms_to_rfc3339, new_ulid};

/// 冲突解决后的可撤销时长（毫秒）。
pub const UNDO_WINDOW_MS: i64 = 10_000;

/// 冲突解决时用户的三选一。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictChoice {
    /// 保留本机版本（正文不变，仅推进条目时间戳与修订号）。
    KeepLocal,
    /// 采用对端版本（把对端正文原子写回 `files/content.md`）。
    UseTheirs,
    /// 两份都保留（本机留在 `content.md`，对端写入 `content (2).md` 等不覆盖副本）。
    KeepBoth,
}

/// 一次冲突解决的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictResolution {
    /// 被解决的冲突 ID。
    pub conflict_id: String,
    /// 用户的选择。
    pub choice: ConflictChoice,
    /// 10 秒撤销令牌（`undo_<ULID>`）。
    pub undo_token: String,
    /// 撤销截止时间（Unix 毫秒）；`now_ms > undo_expires_ms` 后不可撤销。
    pub undo_expires_ms: i64,
    /// `KeepBoth` 时新建副本相对库根的路径；其它选择为 `None`。
    pub duplicate_path: Option<String>,
}

/// 冲突详情视图：记录全文、词级差异与是否仍未解决。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictDetail {
    /// 冲突记录全文。
    pub record: ConflictRecordDraft,
    /// 本机全文与对端全文的词级差异（`OursOnly` 红、`TheirsOnly` 绿语义）。
    pub word_diff: Vec<WordDiffSegment>,
    /// 是否仍待处理（`false` 表示已解决）。
    pub open: bool,
}

/// 版本历史条目（由远端提交链与本地历史索引合并而来）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionEntry {
    /// 提交哈希。
    pub commit: String,
    /// 指向的树哈希。
    pub tree: String,
    /// 提交时间（Unix 毫秒）。
    pub time_ms: i64,
    /// 设备 ID。
    pub device: String,
    /// 设备可读名称。
    pub device_name: String,
    /// 提交说明。
    pub message: String,
    /// 面向用户的摘要（优先取本地历史索引，否则回退提交说明）。
    pub summary: String,
    /// 是否为当前远端头部指向的提交。
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UndoRecord {
    v: u32,
    token: String,
    conflict_id: String,
    expires_ms: i64,
    item_path: String,
    item_bytes_hex: String,
    content_path: String,
    #[serde(default)]
    content_bytes_hex: Option<String>,
    #[serde(default)]
    duplicate_path: Option<String>,
    conflict: ConflictRecordDraft,
}

fn hex_encode(bytes: &[u8]) -> String {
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
        return Err(SyncError::Invalid("撤销记录字节编码非法".to_string()));
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let high = (pair[0] as char).to_digit(16);
        let low = (pair[1] as char).to_digit(16);
        let (Some(high), Some(low)) = (high, low) else {
            return Err(SyncError::Invalid("撤销记录字节编码非法".to_string()));
        };
        out.push(((high << 4) | low) as u8);
    }
    Ok(out)
}

fn ensure_safe_rel(rel: &str) -> Result<(), SyncError> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || crate::util::has_windows_drive_prefix(rel)
    {
        return Err(SyncError::Invalid(format!("非法相对路径：{rel}")));
    }
    for segment in rel.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(SyncError::Invalid(format!("非法相对路径：{rel}")));
        }
    }
    if is_excluded_path(rel) {
        return Err(SyncError::Invalid(format!("路径受保护不可写：{rel}")));
    }
    Ok(())
}

fn valid_undo_token(token: &str) -> bool {
    token.starts_with("undo_")
        && token.len() > 5
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 在库内按 `item_id` 定位条目目录，返回 `(相对库根的目录, 绝对路径)`。
///
/// 跳过 `.fullfold/`、缓存、暂存与锁文件；若回收站与主目录同时命中，优先主目录。
pub(crate) fn find_item_dir(
    root: &Path,
    item_id: &str,
) -> Result<Option<(String, PathBuf)>, SyncError> {
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    let walker = WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                return false;
            };
            let rel = normalize_rel_path(&rel.to_string_lossy());
            !is_excluded_path(&rel)
        });
    for entry in walker {
        let entry = entry.map_err(|error| SyncError::Io(error.to_string()))?;
        if !entry.file_type().is_file() || entry.file_name() != "item.json" {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = normalize_rel_path(&rel.to_string_lossy());
        let Some(dir_rel) = rel.strip_suffix("/item.json") else {
            continue;
        };
        if dir_rel.is_empty() {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if value.get("id").and_then(|v| v.as_str()) != Some(item_id) {
            continue;
        }
        let Some(parent) = entry.path().parent() else {
            continue;
        };
        candidates.push((dir_rel.to_string(), parent.to_path_buf()));
    }
    candidates.sort_by(|a, b| {
        let a_trash = a.0.starts_with("trash/");
        let b_trash = b.0.starts_with("trash/");
        a_trash.cmp(&b_trash).then_with(|| a.0.cmp(&b.0))
    });
    Ok(candidates.into_iter().next())
}

/// 生成同目录下不覆盖已有文件的副本路径：`files/content (2).md`、`(3)`…
fn next_duplicate_rel(root: &Path, dir_rel: &str) -> String {
    let mut n = 2u32;
    loop {
        let candidate = format!("{dir_rel}/files/content ({n}).md");
        if !root.join(&candidate).exists() {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

fn read_open_record(
    paths: &crate::sync::state::SyncPaths,
    id: &str,
) -> Result<Option<ConflictRecordDraft>, SyncError> {
    let path = paths.conflict_path(id);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn read_resolved_record(
    paths: &crate::sync::state::SyncPaths,
    id: &str,
) -> Result<Option<ConflictRecordDraft>, SyncError> {
    let path = paths.resolved_conflict_path(id);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn is_markdown_primary(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    obj.get("kind").and_then(|v| v.as_str()) == Some("article")
        || obj.get("original_filename").and_then(|v| v.as_str()) == Some("content.md")
}

impl SyncEngine {
    /// 列出仍未解决的冲突记录（按创建时间、ID 升序；已解决记录不返回）。
    pub fn list_conflicts(&self) -> Result<Vec<ConflictRecordDraft>, SyncError> {
        let paths = self.paths();
        let files = paths.list_conflicts()?;
        let mut out = Vec::new();
        for file in files {
            let bytes = fs::read(&file)?;
            let record: ConflictRecordDraft = serde_json::from_slice(&bytes)?;
            out.push(record);
        }
        out.sort_by(|a, b| {
            a.created_ms
                .cmp(&b.created_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    }

    /// 读取一条冲突详情（开放或已解决均可），并计算全文词级差异。
    pub fn read_conflict(&self, id: &str) -> Result<Option<ConflictDetail>, SyncError> {
        let paths = self.paths();
        let (record, open) = if let Some(record) = read_open_record(paths, id)? {
            (record, true)
        } else if let Some(record) = read_resolved_record(paths, id)? {
            (record, false)
        } else {
            return Ok(None);
        };
        let word_diff = word_diff(&record.ours_text, &record.theirs_text);
        Ok(Some(ConflictDetail {
            record,
            word_diff,
            open,
        }))
    }

    /// 无损解决一条开放冲突（三选一），并返回 10 秒撤销令牌。
    ///
    /// 只写本地图库与库外配置目录，不触发任何网络请求；下一次同步会自动推送并收敛。
    pub fn resolve_conflict(
        &self,
        id: &str,
        choice: ConflictChoice,
        now_ms: i64,
    ) -> Result<ConflictResolution, SyncError> {
        let paths = self.paths();
        let root = self.root();
        let open_path = paths.conflict_path(id);
        let open_bytes = match fs::read(&open_path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SyncError::Invalid(format!("冲突不存在或已解决：{id}")));
            }
            Err(error) => return Err(error.into()),
        };
        let record: ConflictRecordDraft = serde_json::from_slice(&open_bytes)?;
        let (dir_rel, dir_path) = find_item_dir(root, &record.item_id)?.ok_or_else(|| {
            SyncError::Invalid(format!("找不到冲突对应的本地条目：{}", record.item_id))
        })?;
        let item_abs = dir_path.join("item.json");
        let item_bytes = fs::read(&item_abs)?;
        let content_abs = dir_path.join("files").join("content.md");
        let content_original = match fs::read(&content_abs) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let item_path = format!("{dir_rel}/item.json");
        let content_path = format!("{dir_rel}/files/content.md");
        ensure_safe_rel(&item_path)?;
        ensure_safe_rel(&content_path)?;

        let ours_bytes = record.ours_text.as_bytes().to_vec();
        let theirs_bytes = record.theirs_text.as_bytes().to_vec();

        let duplicate_path = match choice {
            ConflictChoice::KeepBoth => {
                let rel = next_duplicate_rel(root, &dir_rel);
                ensure_safe_rel(&rel)?;
                Some(rel)
            }
            _ => None,
        };

        let mut item_value: serde_json::Value = serde_json::from_slice(&item_bytes)?;
        let item_obj = item_value
            .as_object_mut()
            .ok_or_else(|| SyncError::Invalid("条目 item.json 不是 JSON 对象".to_string()))?;
        let old_rev = item_obj.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
        item_obj.insert(
            "updated_at".to_string(),
            serde_json::Value::String(ms_to_rfc3339(now_ms)),
        );
        item_obj.insert(
            "rev".to_string(),
            serde_json::Value::from(old_rev.saturating_add(1)),
        );
        if choice == ConflictChoice::UseTheirs && is_markdown_primary(item_obj) {
            item_obj.insert(
                "sha256".to_string(),
                serde_json::Value::String(sha256_hex(&theirs_bytes)),
            );
            item_obj.insert(
                "bytes".to_string(),
                serde_json::Value::from(theirs_bytes.len() as u64),
            );
        }
        let new_item_bytes = serde_json::to_vec(&item_value)?;

        let undo_expires_ms = now_ms.saturating_add(UNDO_WINDOW_MS);
        let undo_token = format!("undo_{}", new_ulid());
        let undo = UndoRecord {
            v: 1,
            token: undo_token.clone(),
            conflict_id: record.id.clone(),
            expires_ms: undo_expires_ms,
            item_path,
            item_bytes_hex: hex_encode(&item_bytes),
            content_path,
            content_bytes_hex: content_original.as_ref().map(|bytes| hex_encode(bytes)),
            duplicate_path: duplicate_path.clone(),
            conflict: record.clone(),
        };
        fs::create_dir_all(paths.undo_dir())?;
        let undo_path = paths.undo_path(&undo_token);
        atomic_write_json(&undo_path, &undo)?;

        let resolved_path = paths.resolved_conflict_path(&record.id);
        let apply_result = (|| -> Result<(), SyncError> {
            if let Some(dup_rel) = &duplicate_path {
                atomic_write(&root.join(dup_rel), &theirs_bytes)?;
            }
            match choice {
                ConflictChoice::KeepLocal => {}
                ConflictChoice::UseTheirs => {
                    atomic_write(&content_abs, &theirs_bytes)?;
                }
                ConflictChoice::KeepBoth => {
                    if content_original.as_deref() != Some(ours_bytes.as_slice()) {
                        atomic_write(&content_abs, &ours_bytes)?;
                    }
                }
            }
            atomic_write(&item_abs, &new_item_bytes)?;
            fs::create_dir_all(paths.resolved_conflicts_dir())?;
            if resolved_path.exists() {
                let _ = fs::remove_file(&resolved_path);
            }
            if fs::rename(&open_path, &resolved_path).is_err() {
                atomic_write(&resolved_path, &open_bytes)?;
                if open_path.exists() {
                    fs::remove_file(&open_path)?;
                }
            }
            Ok(())
        })();

        if let Err(error) = apply_result {
            // 尽力回滚已写入的本地文件，保持原状并保留开放冲突与撤销清理。
            let _ = atomic_write(&item_abs, &item_bytes);
            match &content_original {
                Some(bytes) => {
                    let _ = atomic_write(&content_abs, bytes);
                }
                None => {
                    let _ = fs::remove_file(&content_abs);
                }
            }
            if let Some(dup_rel) = &duplicate_path {
                let _ = fs::remove_file(root.join(dup_rel));
            }
            if open_path.exists() {
                if resolved_path.exists() {
                    let _ = fs::remove_file(&resolved_path);
                }
            } else if resolved_path.exists() {
                let _ = fs::rename(&resolved_path, &open_path);
            }
            let _ = fs::remove_file(&undo_path);
            return Err(error);
        }

        Ok(ConflictResolution {
            conflict_id: record.id,
            choice,
            undo_token,
            undo_expires_ms,
            duplicate_path,
        })
    }

    /// 撤销 10 秒内的冲突解决：恢复原 `item.json`/`content.md`，删除 `KeepBoth` 副本，
    /// 冲突重新变为开放。
    ///
    /// 过期（`now_ms > undo_expires_ms`）、未知或已用过的令牌返回 `Ok(false)`；
    /// 过期令牌会顺手清理撤销记录。
    pub fn undo_conflict_resolution(&self, token: &str, now_ms: i64) -> Result<bool, SyncError> {
        if !valid_undo_token(token) {
            return Ok(false);
        }
        let paths = self.paths();
        let root = self.root();
        let undo_path = paths.undo_path(token);
        let bytes = match fs::read(&undo_path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let undo: UndoRecord = match serde_json::from_slice(&bytes) {
            Ok(undo) => undo,
            Err(_) => return Ok(false),
        };
        if undo.token != token {
            return Ok(false);
        }
        if now_ms > undo.expires_ms {
            let _ = fs::remove_file(&undo_path);
            return Ok(false);
        }
        ensure_safe_rel(&undo.item_path)?;
        ensure_safe_rel(&undo.content_path)?;
        if let Some(dup) = &undo.duplicate_path {
            ensure_safe_rel(dup)?;
        }
        let item_original = hex_decode(&undo.item_bytes_hex)?;
        let content_original = match &undo.content_bytes_hex {
            Some(encoded) => Some(hex_decode(encoded)?),
            None => None,
        };

        atomic_write(&root.join(&undo.item_path), &item_original)?;
        let content_abs = root.join(&undo.content_path);
        match content_original {
            Some(original) => atomic_write(&content_abs, &original)?,
            None => match fs::remove_file(&content_abs) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            },
        }
        if let Some(dup_rel) = &undo.duplicate_path {
            match fs::remove_file(root.join(dup_rel)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        paths.write_conflict_json(&undo.conflict_id, &undo.conflict)?;
        let resolved_path = paths.resolved_conflict_path(&undo.conflict_id);
        if resolved_path.exists() {
            let _ = fs::remove_file(&resolved_path);
        }
        match fs::remove_file(&undo_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}
