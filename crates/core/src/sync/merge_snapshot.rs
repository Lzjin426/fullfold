//! 合并源/目标图库只读快照、指纹与等价比较。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::api::{CoreError, ItemKind, Result};
use crate::backend::Fullfold;
use crate::model::{LibraryJson, MAX_ITEM_SCHEMA_VERSION, read_library};
use crate::sync::protocol::{AttachmentRef, SYNCED_FIELDS, validate_item_id};
use crate::sync::state::{collect_attachments, snapshot_item, synced_field_value};
use crate::util::normalize_tags;

use super::merge_common::{safe_join, sha256_hex};

#[derive(Debug, Clone)]
pub(crate) struct ActiveItem {
    pub item: crate::model::ItemJson,
    pub dir: std::path::PathBuf,
    pub attachments: Vec<AttachmentRef>,
}

#[derive(Debug, Clone)]
pub(crate) struct LibrarySnapshot {
    pub library: LibraryJson,
    pub active: Vec<ActiveItem>,
    pub trashed: BTreeMap<String, Option<String>>,
    /// Only populated for IDs that matched source items when scanning destination.
    pub matched_attachments: BTreeMap<String, Vec<AttachmentRef>>,
    pub purged_ids: BTreeSet<String>,
    pub fingerprint: String,
}

pub(crate) fn metadata_library_path(ff: &Fullfold) -> std::path::PathBuf {
    ff.meta_path().join("library.json")
}

fn validate_item_refs(item: &crate::model::ItemJson, dir: &Path, attachments: &[AttachmentRef]) -> Result<()> {
    if item.schema_version > MAX_ITEM_SCHEMA_VERSION {
        return Err(CoreError::Unsupported(format!(
            "条目 {} 的 schema_version 高于本机支持版本",
            item.id
        )));
    }
    validate_item_id(&item.id)?;
    let attachment_paths: BTreeSet<&str> = attachments.iter().map(|a| a.path.as_str()).collect();
    let mut refs: Vec<String> = Vec::new();
    if let Some(path) = item.cover.as_deref() {
        refs.push(path.to_string());
    }
    refs.extend(item.inline_images.iter().map(|image| image.path.clone()));
    if let Some(path) = item.site_icon.as_deref() {
        refs.push(path.to_string());
    }
    if let Some(path) = item.author_avatar.as_deref() {
        refs.push(path.to_string());
    }
    if let Some(path) = item.render.as_deref() {
        refs.push(path.to_string());
    }
    for video in &item.videos {
        if let Some(poster) = video.poster.as_deref() {
            refs.push(poster.to_string());
        }
    }
    if item.kind == ItemKind::Article {
        refs.push("files/content.md".to_string());
    }
    for rel in refs {
        if rel.trim().is_empty() {
            continue;
        }
        let path = safe_join(dir, &rel).map_err(|_| {
            CoreError::Corrupt(format!("条目 {} 引用了非法路径：{rel}", item.id))
        })?;
        if !path.is_file() {
            return Err(CoreError::Corrupt(format!(
                "原图库条目 {} 缺少引用文件：{rel}（请在原图库修复后再合并）",
                item.id
            )));
        }
        if !attachment_paths.contains(rel.as_str())
            && rel != "files/content.md"
            && !rel.to_ascii_lowercase().ends_with(".mp4")
            && !rel.to_ascii_lowercase().ends_with(".mov")
        {
            // 仍允许视频/派生文件不参与同步，但非视频引用若未被收集通常意味着不可读。
            let _ = crate::sync::validate_attachment_path(&rel)?;
        }
    }
    Ok(())
}

pub(crate) fn scan_library(
    ff: &Fullfold,
    matched_ids: Option<&BTreeSet<String>>,
) -> Result<LibrarySnapshot> {
    let library = read_library(&metadata_library_path(ff))?;
    let scanned = crate::index::scan(ff.root());
    if scanned.failed > 0 {
        return Err(CoreError::Corrupt(format!(
            "图库扫描发现 {} 个条目无法读取，请修复后再合并",
            scanned.failed
        )));
    }
    let mut active = Vec::new();
    let mut trashed = BTreeMap::new();
    let mut matched_attachments = BTreeMap::new();
    let mut seen_ids = BTreeSet::new();
    for scanned_item in scanned.items {
        let item = scanned_item.item;
        if !seen_ids.insert(item.id.clone()) {
            return Err(CoreError::Corrupt(format!(
                "图库存在重复条目 ID：{}，请先修复",
                item.id
            )));
        }
        let is_trash = item.deleted_at.is_some() || scanned_item.trashed;
        if is_trash {
            trashed.insert(item.id.clone(), item.deleted_at.clone());
            continue;
        }
        let need_attachments = matched_ids
            .map(|ids| ids.contains(&item.id))
            .unwrap_or(true);
        let attachments = if need_attachments {
            let attachments = collect_attachments(&scanned_item.dir)?;
            validate_item_refs(&item, &scanned_item.dir, &attachments)?;
            matched_attachments.insert(item.id.clone(), attachments.clone());
            attachments
        } else {
            Vec::new()
        };
        active.push(ActiveItem {
            item,
            dir: scanned_item.dir,
            attachments,
        });
    }
    Ok(LibrarySnapshot {
        library,
        active,
        trashed,
        matched_attachments,
        purged_ids: BTreeSet::new(),
        fingerprint: String::new(),
    })
}

pub(crate) fn sync_equiv(item: &crate::model::ItemJson, attachments: &[AttachmentRef]) -> Result<String> {
    let mut fields = serde_json::Map::new();
    for key in SYNCED_FIELDS {
        fields.insert((*key).to_string(), synced_field_value(item, key)?);
    }
    let mut refs = attachments.to_vec();
    refs.sort_by(|a, b| a.path.cmp(&b.path));
    let value = serde_json::json!({
        "title": item.title,
        "tags": normalize_tags(&item.tags),
        "deleted_at": item.deleted_at,
        "fields": serde_json::Value::Object(fields),
        "attachments": refs,
    });
    serde_json::to_string(&value)
        .map_err(|error| CoreError::Corrupt(format!("合并比较快照失败：{error}")))
}

pub(crate) fn snapshot_fingerprint(snapshot: &LibrarySnapshot) -> Result<String> {
    let mut entries = Vec::new();
    for active in &snapshot.active {
        let item = serde_json::to_value(snapshot_item(&active.item)?)
            .map_err(|error| CoreError::Corrupt(format!("条目快照序列化失败：{error}")))?;
        entries.push(serde_json::json!({
            "id": active.item.id,
            "item": item,
            "attachments": active.attachments.iter().map(|a| serde_json::json!({
                "path": a.path, "sha256": a.sha256, "bytes": a.bytes
            })).collect::<Vec<_>>(),
        }));
    }
    entries.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let value = serde_json::json!({
        "library_id": snapshot.library.id,
        "library_name": snapshot.library.name,
        "active": entries,
        "trashed": snapshot.trashed,
        "folders": snapshot.library.folders,
        "clip_tags": normalize_tags(&snapshot.library.clip_tags),
        "gallery_tags": normalize_tags(&snapshot.library.gallery_tags),
        "tag_styles": snapshot.library.tag_styles,
        "purged": snapshot.purged_ids,
    });
    let bytes = serde_json::to_vec(&value)
        .map_err(|error| CoreError::Corrupt(format!("指纹序列化失败：{error}")))?;
    Ok(sha256_hex(&bytes))
}
