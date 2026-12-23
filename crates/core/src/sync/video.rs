//! 视频原文件识别与保护：合并前剥离视频资产、合并后还原、应用前按开关过滤。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::sync::snapshot::{resolve_item_relative, Snapshot};
use crate::sync::state::SyncError;

/// 视频原文件的常见扩展名（用于远端快照的路径启发式识别）。
const VIDEO_EXTENSIONS: &[&str] = &[
    ".mp4", ".mov", ".m4v", ".webm", ".mkv", ".avi", ".flv", ".wmv", ".mpg", ".mpeg", ".3gp",
    ".ogv", ".m2ts", ".ts",
];

pub(crate) fn extract_item_video_refs(
    json: &serde_json::Value,
    item_dir: &str,
    out: &mut BTreeSet<String>,
) {
    if let Some(file) = json.get("video_file").and_then(|value| value.as_str()) {
        if let Some(rel) = resolve_item_relative(item_dir, file) {
            out.insert(rel);
        }
    }
    if let Some(videos) = json.get("videos").and_then(|value| value.as_array()) {
        for video in videos {
            if let Some(file) = video.get("file").and_then(|value| value.as_str()) {
                if let Some(rel) = resolve_item_relative(item_dir, file) {
                    out.insert(rel);
                }
            }
        }
    }
}

pub(crate) fn is_video_asset_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(name) = lower.rsplit('/').next() else {
        return false;
    };
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let ext = &name[dot..];
    if !VIDEO_EXTENSIONS.contains(&ext) {
        return false;
    }
    lower.contains("/files/videos/")
        || lower.starts_with("files/videos/")
        || lower.contains("/files/original.")
        || lower.starts_with("files/original.")
}

pub(crate) fn collect_video_paths(snapshot: &Snapshot, root: Option<&Path>) -> BTreeSet<String> {
    let mut out = snapshot.excluded_video_paths.clone();
    for item in snapshot.items.values() {
        let dir = item
            .path
            .strip_suffix("/item.json")
            .unwrap_or(item.path.as_str());
        extract_item_video_refs(&item.json, dir, &mut out);
        if let Some(root) = root {
            if let Ok(bytes) = fs::read(root.join(&item.path)) {
                if let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    extract_item_video_refs(&raw, dir, &mut out);
                }
            }
        }
    }
    for path in snapshot.assets.keys() {
        if is_video_asset_path(path) {
            out.insert(path.clone());
        }
    }
    out
}

pub(crate) fn strip_video_assets(
    snapshot: &Snapshot,
    video_paths: &BTreeSet<String>,
) -> Result<Snapshot, SyncError> {
    let mut out = snapshot.clone();
    let mut changed = false;
    for path in video_paths {
        if out.assets.remove(path).is_some() {
            out.content_files.remove(path);
            changed = true;
        }
    }
    if changed {
        out.rebuild_tree()?;
    }
    Ok(out)
}

pub(crate) fn build_apply_target(
    merged: &Snapshot,
    local: &Snapshot,
    video_paths: &BTreeSet<String>,
    sync_videos: bool,
    root: &Path,
) -> Result<Snapshot, SyncError> {
    let mut target = merged.clone();
    if !sync_videos {
        let missing: Vec<String> = target
            .assets
            .keys()
            .filter(|path| video_paths.contains(*path) && !root.join(path).is_file())
            .cloned()
            .collect();
        if !missing.is_empty() {
            for path in &missing {
                target.assets.remove(path);
                target.content_files.remove(path);
            }
            target.rebuild_tree()?;
        }
    }
    for path in &local.excluded_video_paths {
        target.excluded_video_paths.insert(path.clone());
    }
    Ok(target)
}

// ---------------------------------------------------------------- 按需下载视频

use std::io::Write as IoWrite;

use sha2::{Digest, Sha256};

use crate::sync::conflict::find_item_dir;
use crate::sync::engine::SyncEngine;
use crate::sync::objects;
use crate::sync::protocol::{
    is_valid_sha256_hex, verify_object, FileIndex, ObjectKey, ProtocolError,
};
use crate::sync::remote::SyncRemote;
use crate::util::{atomic_write, new_ulid};

fn digest_hex(hasher: Sha256) -> String {
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sanitize_video_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "v0".to_string()
    } else {
        cleaned
    }
}

fn fetch_video_to_file(
    remote: &dyn SyncRemote,
    sha: &str,
    expected_size: Option<u64>,
    dest: &Path,
    staging: &Path,
) -> Result<bool, SyncError> {
    let blob_key = ObjectKey::Blob(sha.to_string());
    if let Some(bytes) = remote.get_object(&blob_key)? {
        if let Some(size) = expected_size {
            if bytes.len() as u64 != size {
                return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                    "视频对象 {} 大小 {} 与条目元数据 {size} 不一致",
                    blob_key.relative_path(),
                    bytes.len()
                ))));
            }
        }
        verify_object(&bytes, sha)?;
        fs::create_dir_all(staging)?;
        let temp = staging.join(format!("{}.part", new_ulid()));
        let result = (|| -> Result<(), SyncError> {
            fs::write(&temp, &bytes)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            objects::install_temp(&temp, dest)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        return Ok(true);
    }

    let index_key = ObjectKey::FileIndex(sha.to_string());
    let Some(index_bytes) = remote.get_object(&index_key)? else {
        return Ok(false);
    };
    let index = FileIndex::parse(&index_bytes)?;
    if index.sha256 != sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: sha.to_string(),
            actual: index.sha256,
        }));
    }
    if let Some(size) = expected_size {
        if index.size != size {
            return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                "视频清单 {} 大小 {} 与条目元数据 {size} 不一致",
                index_key.relative_path(),
                index.size
            ))));
        }
    }
    fs::create_dir_all(staging)?;
    let temp = staging.join(format!("{}.part", new_ulid()));
    let result = (|| -> Result<bool, SyncError> {
        let mut file = fs::File::create(&temp)?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        for chunk in &index.chunks {
            let chunk_key = ObjectKey::Chunk(chunk.sha.clone());
            let Some(bytes) = remote.get_object(&chunk_key)? else {
                return Ok(false);
            };
            if bytes.len() as u64 != chunk.size {
                return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                    "视频分块 {} 大小 {} 与清单 {} 不一致",
                    chunk_key.relative_path(),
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
        if total != index.size {
            return Err(SyncError::Protocol(ProtocolError::InvalidField(format!(
                "视频总大小 {total} 与清单 {} 不一致",
                index.size
            ))));
        }
        let actual = digest_hex(hasher);
        if actual != sha {
            return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                expected: sha.to_string(),
                actual,
            }));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        objects::install_temp(&temp, dest)?;
        Ok(true)
    })();
    if !matches!(result, Ok(true)) {
        let _ = fs::remove_file(&temp);
    }
    result
}

impl SyncEngine {
    /// 按需从云端下载指定条目的视频原文件（不依赖「同步视频」开关）。
    ///
    /// - 本地目标文件已存在且哈希匹配时直接返回其路径；
    /// - 否则先试 `o/<sha>` Blob，缺失再试 `i/<sha>` 分块清单并逐块 `c/<sha>` 下载校验；
    /// - 远端没有该内容对象时返回 `Ok(None)`，不报错也不写文件；
    /// - 成功后只更新 `item.json` 的设备本地槽位（`videos[].file`、`video_file`），
    ///   不推进 `rev`/`updated_at`，不改 `content_sha256`/`content_bytes`。
    pub fn download_video_on_demand(
        &self,
        remote: &dyn SyncRemote,
        item_id: &str,
        _now_ms: i64,
    ) -> Result<Option<std::path::PathBuf>, SyncError> {
        let root = self.root();
        let Some((dir_rel, dir_path)) = find_item_dir(root, item_id)? else {
            return Ok(None);
        };
        let item_path = dir_path.join("item.json");
        let item_bytes = fs::read(&item_path)?;
        let mut value: serde_json::Value = serde_json::from_slice(&item_bytes)?;
        let Some(obj) = value.as_object() else {
            return Ok(None);
        };

        let videos = obj.get("videos").and_then(|v| v.as_array());
        let mut selected: Option<(usize, String, Option<u64>, Option<String>)> = None;
        if let Some(array) = videos {
            for (index, video) in array.iter().enumerate() {
                let Some(sha) = video.get("content_sha256").and_then(|v| v.as_str()) else {
                    continue;
                };
                if !is_valid_sha256_hex(sha) {
                    continue;
                }
                let size = video.get("content_bytes").and_then(|v| v.as_u64());
                let file = video
                    .get("file")
                    .and_then(|v| v.as_str())
                    .filter(|file| !file.trim().is_empty())
                    .map(str::to_string);
                selected = Some((index, sha.to_string(), size, file));
                break;
            }
        }
        let kind_is_video = obj.get("kind").and_then(|v| v.as_str()) == Some("video");
        let candidate = match selected {
            Some((index, sha, size, file)) => {
                let vid = videos
                    .and_then(|array| array.get(index))
                    .and_then(|video| video.get("id"))
                    .and_then(|v| v.as_str())
                    .map(sanitize_video_id)
                    .unwrap_or_else(|| "v0".to_string());
                (Some(index), sha, size, file, vid)
            }
            None => {
                let no_content_sha_in_videos = videos.map_or(true, |array| {
                    array.is_empty()
                });
                let has_legacy_video_slot = obj
                    .get("video_file")
                    .and_then(|v| v.as_str())
                    .is_some_and(|file| !file.trim().is_empty());
                if !kind_is_video && !has_legacy_video_slot {
                    return Ok(None);
                }
                if !no_content_sha_in_videos
                    && videos.is_some_and(|array| {
                        array.iter().any(|v| v.get("content_sha256").is_some())
                    })
                {
                    return Ok(None);
                }
                let Some(sha) = obj
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .filter(|sha| is_valid_sha256_hex(sha))
                else {
                    return Ok(None);
                };
                let size = obj
                    .get("bytes")
                    .and_then(|v| v.as_u64())
                    .filter(|bytes| *bytes > 0);
                let index = videos
                    .filter(|array| !array.is_empty())
                    .map(|_| 0usize);
                let vid = index
                    .and_then(|i| videos.and_then(|array| array.get(i)))
                    .and_then(|video| video.get("id"))
                    .and_then(|v| v.as_str())
                    .map(sanitize_video_id)
                    .unwrap_or_else(|| "v0".to_string());
                let file = index
                    .and_then(|i| videos.and_then(|array| array.get(i)))
                    .and_then(|video| video.get("file"))
                    .and_then(|v| v.as_str())
                    .filter(|file| !file.trim().is_empty())
                    .map(str::to_string);
                (index, sha.to_string(), size, file, vid)
            }
        };
        let (video_index, sha, expected_size, video_file_slot, vid) = candidate;
        let slot_raw = video_file_slot
            .or_else(|| {
                obj.get("video_file")
                    .and_then(|v| v.as_str())
                    .filter(|file| !file.trim().is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| format!("files/videos/{vid}.mp4"));
        let Some(full_rel) = resolve_item_relative(&dir_rel, &slot_raw) else {
            return Err(SyncError::Invalid(format!("视频路径非法：{slot_raw}")));
        };
        let prefix = format!("{dir_rel}/");
        let slot_rel = full_rel
            .strip_prefix(&prefix)
            .unwrap_or(&slot_raw)
            .to_string();
        let dest = root.join(&full_rel);

        if dest.is_file() {
            let (_, actual) = crate::sync_manifest::sha256_file_streaming(&dest, 0)
                .map_err(|error| SyncError::Io(error.to_string()))?;
            if actual == sha {
                return Ok(Some(dest));
            }
        }

        let staging = objects::staging_path(root, &new_ulid());
        let fetched = fetch_video_to_file(remote, &sha, expected_size, &dest, &staging);
        objects::cleanup_staging(&staging);
        if !fetched? {
            return Ok(None);
        }

        // 只更新设备本地槽位，不推进 rev/updated_at，不动内容身份字段。
        let mut changed = false;
        if let Some(object) = value.as_object_mut() {
            if let Some(index) = video_index {
                if let Some(video) = object
                    .get_mut("videos")
                    .and_then(|v| v.as_array_mut())
                    .and_then(|array| array.get_mut(index))
                    .and_then(|v| v.as_object_mut())
                {
                    if video.get("file").and_then(|v| v.as_str()) != Some(slot_rel.as_str()) {
                        video.insert(
                            "file".to_string(),
                            serde_json::Value::String(slot_rel.clone()),
                        );
                        changed = true;
                    }
                }
            }
            if object.get("video_file").and_then(|v| v.as_str()) != Some(slot_rel.as_str()) {
                object.insert(
                    "video_file".to_string(),
                    serde_json::Value::String(slot_rel.clone()),
                );
                changed = true;
            }
        }
        if changed {
            let bytes = serde_json::to_vec_pretty(&value)?;
            atomic_write(&item_path, &bytes)?;
        }
        Ok(Some(dest))
    }
}
