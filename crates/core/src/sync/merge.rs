//! 增量同步字段的冲突合并纯函数。

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::api::{CoreError, Result};
use crate::sync::merge_title_conflict;
use crate::sync::state::canonical_synced_field;
use crate::util::hex_lower;

fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(Sha256::digest(bytes).as_slice())
}

pub(crate) fn merge_synced_conflict(
    key: &str,
    local: &serde_json::Value,
    remote: &serde_json::Value,
) -> Result<(serde_json::Value, bool)> {
    if local == remote {
        return Ok((remote.clone(), false));
    }
    let merged = match key {
        "note" => {
            let local_text: String = serde_json::from_value(local.clone())
                .map_err(|error| CoreError::Corrupt(format!("笔记字段损坏：{error}")))?;
            let remote_text: String = serde_json::from_value(remote.clone())
                .map_err(|error| CoreError::Corrupt(format!("笔记字段损坏：{error}")))?;
            serde_json::Value::String(merge_title_conflict(&local_text, &remote_text))
        }
        "rating" => {
            let local_rating: u8 = serde_json::from_value(local.clone())
                .map_err(|error| CoreError::Corrupt(format!("评分字段损坏：{error}")))?;
            let remote_rating: u8 = serde_json::from_value(remote.clone())
                .map_err(|error| CoreError::Corrupt(format!("评分字段损坏：{error}")))?;
            serde_json::Value::from(local_rating.max(remote_rating))
        }
        "read" | "favorite" => {
            let local_flag: bool = serde_json::from_value(local.clone())
                .map_err(|error| CoreError::Corrupt(format!("标记字段损坏：{error}")))?;
            let remote_flag: bool = serde_json::from_value(remote.clone())
                .map_err(|error| CoreError::Corrupt(format!("标记字段损坏：{error}")))?;
            serde_json::Value::Bool(local_flag || remote_flag)
        }
        "read_progress" => {
            let local_progress: f32 = serde_json::from_value(local.clone())
                .map_err(|error| CoreError::Corrupt(format!("阅读进度损坏：{error}")))?;
            let remote_progress: f32 = serde_json::from_value(remote.clone())
                .map_err(|error| CoreError::Corrupt(format!("阅读进度损坏：{error}")))?;
            serde_json::to_value(local_progress.max(remote_progress))
                .map_err(|error| CoreError::Corrupt(format!("阅读进度序列化失败：{error}")))?
        }
        "status" => {
            let rank = |value: &serde_json::Value| -> Result<usize> {
                let status: String = serde_json::from_value(value.clone())
                    .map_err(|error| CoreError::Corrupt(format!("状态字段损坏：{error}")))?;
                match status.as_str() {
                    "inbox" => Ok(0),
                    "filed" => Ok(1),
                    "archived" => Ok(2),
                    _ => Err(CoreError::Corrupt("状态值未知".to_string())),
                }
            };
            let picked = match rank(local)?.max(rank(remote)?) {
                0 => "inbox",
                1 => "filed",
                _ => "archived",
            };
            serde_json::Value::String(picked.to_string())
        }
        "folders" => {
            let local_folders: Vec<String> = serde_json::from_value(local.clone())
                .map_err(|error| CoreError::Corrupt(format!("文件夹归属损坏：{error}")))?;
            let remote_folders: Vec<String> = serde_json::from_value(remote.clone())
                .map_err(|error| CoreError::Corrupt(format!("文件夹归属损坏：{error}")))?;
            let mut folders = local_folders;
            folders.extend(remote_folders);
            folders.sort();
            folders.dedup();
            serde_json::to_value(folders)
                .map_err(|error| CoreError::Corrupt(format!("文件夹归属序列化失败：{error}")))?
        }
        "highlights" | "image_notes" | "video_notes" => merge_id_lists(local, remote)?,
        "inline_images"
        | "cover"
        | "cover_derived"
        | "image_widths"
        | "site_icon"
        | "author_avatar"
        | "bytes"
        | "sha256"
        | "reading_min"
        | "excerpt"
        | "author"
        | "published_at"
        | "source_url"
        | "failed_images"
        | "failed_images_dismissed"
        | "template"
        | "chat"
        | "duration_ms"
        | "platform"
        | "media_url"
        | "expected_bytes"
        | "videos"
        | "is_live_photo" => remote.clone(),
        _ => return Err(CoreError::Corrupt(format!("不支持的同步字段：{key}"))),
    };
    Ok((canonical_synced_field(key, merged)?, true))
}

/// 合并带稳定 `id` 的标注列表：相同 id 内容不同则保留双方，并为副本生成确定性新 id。
fn merge_id_lists(
    local: &serde_json::Value,
    remote: &serde_json::Value,
) -> Result<serde_json::Value> {
    let parse = |value: &serde_json::Value| -> Result<Vec<serde_json::Value>> {
        serde_json::from_value(value.clone())
            .map_err(|error| CoreError::Corrupt(format!("标注列表损坏：{error}")))
    };
    let mut entries = parse(local)?;
    entries.extend(parse(remote)?);
    let mut by_id: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        by_id.entry(id).or_default().push(entry);
    }
    let mut merged = Vec::new();
    for (id, mut group) in by_id {
        group.sort_by_key(|value| serde_json::to_string(value).unwrap_or_default());
        // 同一 id 且内容完全相同的条目是双方共同基线（例如共享高亮），只保留一条。
        group.dedup();
        for (index, mut entry) in group.into_iter().enumerate() {
            if index > 0 {
                let body = serde_json::to_string(&entry).unwrap_or_default();
                let digest = sha256_hex(body.as_bytes());
                let mut new_id = format!("{id}-sync-{}", &digest[..8]);
                let mut suffix = 1usize;
                while merged.iter().any(|existing: &serde_json::Value| {
                    existing.get("id").and_then(|value| value.as_str()) == Some(new_id.as_str())
                }) {
                    new_id = format!("{id}-sync-{}-{suffix}", &digest[..8]);
                    suffix += 1;
                }
                if let Some(object) = entry.as_object_mut() {
                    object.insert("id".to_string(), serde_json::Value::String(new_id));
                }
            }
            merged.push(entry);
        }
    }
    Ok(serde_json::Value::Array(merged))
}
