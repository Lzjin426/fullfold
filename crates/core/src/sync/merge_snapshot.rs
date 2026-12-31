//! 合并源/目标图库只读快照、指纹与等价比较。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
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

/// 校验图片条目主文件：必须存在、可读、非空，且与 item.json 记录的字节数/SHA-256 一致。
///
/// 图片主文件不记在 cover/inline_images 等显式引用字段里；若只依赖 `collect_attachments`
/// 扫描现存文件，缺失 `files/original.*` 时会静默得到空附件，导致合并导入无原图的坏条目。
fn validate_image_original(
    item: &crate::model::ItemJson,
    dir: &Path,
    attachments: &[AttachmentRef],
) -> Result<()> {
    let files_dir = dir.join("files");
    let ext = item.ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let expected_name = (!ext.is_empty()).then(|| format!("original.{ext}"));
    let mut originals: Vec<String> = Vec::new();
    match fs::read_dir(&files_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|error| {
                    CoreError::Corrupt(format!(
                        "图片条目 {} 读取主文件目录失败：{error}",
                        item.id
                    ))
                })?;
                let file_type = entry.file_type().map_err(|error| {
                    CoreError::Corrupt(format!(
                        "图片条目 {} 读取主文件失败：{error}",
                        item.id
                    ))
                })?;
                if !file_type.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if Path::new(&name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem == "original")
                {
                    originals.push(name);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(CoreError::Corrupt(format!(
                "图片条目 {} 读取主文件目录失败：{error}",
                item.id
            )));
        }
    }
    originals.sort();
    let chosen = expected_name.as_deref().and_then(|expected| {
        originals
            .iter()
            .find(|name| name.eq_ignore_ascii_case(expected))
            .cloned()
    });
    let chosen = match chosen {
        Some(name) => name,
        None if originals.len() == 1 => originals[0].clone(),
        None if originals.is_empty() => {
            let expected = expected_name.as_deref().unwrap_or("original.<ext>");
            return Err(CoreError::Corrupt(format!(
                "图片条目 {} 缺少主文件：files/{expected}（请在原图库修复后再合并）",
                item.id
            )));
        }
        None => {
            return Err(CoreError::Corrupt(format!(
                "图片条目 {} 的主文件不唯一，无法确认 files/{}：{}（请在原图库修复后再合并）",
                item.id,
                expected_name.as_deref().unwrap_or("original.<ext>"),
                originals.join("、")
            )));
        }
    };
    let rel = format!("files/{chosen}");
    let path = safe_join(dir, &rel)
        .map_err(|_| CoreError::Corrupt(format!("图片条目 {} 的主文件路径非法：{rel}", item.id)))?;
    let metadata = fs::symlink_metadata(&path).map_err(|error| {
        CoreError::Corrupt(format!(
            "图片条目 {} 的主文件无法读取：{rel}（{error}）",
            item.id
        ))
    })?;
    if !metadata.file_type().is_file() {
        return Err(CoreError::Corrupt(format!(
            "图片条目 {} 缺少主文件：{rel}（不是普通文件，请在原图库修复后再合并）",
            item.id
        )));
    }
    let bytes = fs::read(&path).map_err(|error| {
        CoreError::Corrupt(format!(
            "图片条目 {} 的主文件无法读取：{rel}（{error}）",
            item.id
        ))
    })?;
    if bytes.is_empty() {
        return Err(CoreError::Corrupt(format!(
            "图片条目 {} 的主文件为空：{rel}（请在原图库修复后再合并）",
            item.id
        )));
    }
    if item.bytes > 0 && bytes.len() as u64 != item.bytes {
        return Err(CoreError::Corrupt(format!(
            "图片条目 {} 的主文件损坏或与记录不一致：{rel}（实际 {} 字节，记录 {} 字节）",
            item.id,
            bytes.len(),
            item.bytes
        )));
    }
    if !item.sha256.trim().is_empty() {
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(item.sha256.trim()) {
            return Err(CoreError::Corrupt(format!(
                "图片条目 {} 的主文件损坏或与记录不一致：{rel}（SHA-256 不匹配）",
                item.id
            )));
        }
    }
    if !attachments.iter().any(|attachment| attachment.path == rel) {
        return Err(CoreError::Corrupt(format!(
            "图片条目 {} 的主文件无法纳入合并附件：{rel}（请检查原图库文件完整性）",
            item.id
        )));
    }
    Ok(())
}

fn validate_item_refs(item: &crate::model::ItemJson, dir: &Path, attachments: &[AttachmentRef]) -> Result<()> {
    if item.schema_version > MAX_ITEM_SCHEMA_VERSION {
        return Err(CoreError::Unsupported(format!(
            "条目 {} 的 schema_version 高于本机支持版本",
            item.id
        )));
    }
    validate_item_id(&item.id)?;
    if item.kind == ItemKind::Image {
        validate_image_original(item, dir, attachments)?;
    }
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
