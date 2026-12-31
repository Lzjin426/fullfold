//! 非空库安全合并（M1）：保留本机原库，新建合并图库；先以干净空库只读加入并下载
//! 云端 A（v2 协议不变），再在本地预览/导入本机 B 内容。下载与本地准备期间不写云端，
//! 本机原库只读不动；导入完成后仍等待用户第二次选择同步方式才走普通 v2 批次上传。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{
    Backend, CloudSyncErrorKind, CloudSyncMergePreview, CloudSyncMergeProgress, CloudSyncMergeResult,
    CoreError, FolderId, ItemKind, Result,
};
use crate::backend::{CanceledStorage, Fullfold};
use crate::icon_style::{merge_tag_styles, TagStyleRecord};
use crate::model::{
    FolderRecord, ItemJson, LibraryJson, MAX_ITEM_SCHEMA_VERSION, canonical_dir, read_item_json,
    read_library, write_item_json,
};
use crate::staging::StagedItem;
use crate::sync::protocol::{
    AttachmentRef, ChangeBody, RemoteLibrary, SYNC_PROTOCOL, SYNCED_FIELDS,
};
use crate::sync::state::{
    collect_attachments, snapshot_item, synced_field_value,
};
use crate::sync::storage::SyncStorage;
use crate::util::{atomic_write, atomic_write_json, hex_lower, new_id, normalize_tags};
use crate::sync::{open_existing_store as open_store, record_created};

const PLAN_KEY: &str = "merge/plan.json";
const READY_KEY: &str = "merge/ready.json";
const IN_PROGRESS_KEY: &str = "merge/in-progress";
const JOURNAL_KEY: &str = "merge/imported.log";
const CLOUD_LIBRARY_BACKUP_KEY: &str = "merge/cloud-library.json";
const CLOUD_STATE_BACKUP_KEY: &str = "merge/cloud-state.db";
const PLAN_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPlan {
    version: u32,
    source_library_id: String,
    source_library_name: String,
    source_fingerprint: String,
    cloud_library_id: String,
    cloud_fingerprint: String,
    dest_name: String,
    dest_created: bool,
    preview: CloudSyncMergePreview,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredReady {
    version: u32,
    result: CloudSyncMergeResult,
}

#[derive(Debug, Clone)]
struct ActiveItem {
    item: ItemJson,
    dir: PathBuf,
    attachments: Vec<AttachmentRef>,
}

#[derive(Debug, Clone)]
struct LibrarySnapshot {
    library: LibraryJson,
    active: Vec<ActiveItem>,
    trashed: Vec<(String, String)>, // (id, deleted_at)
    // Only populated for IDs that matched source items when scanning destination.
    matched_attachments: BTreeMap<String, Vec<AttachmentRef>>,
    purged_ids: BTreeSet<String>,
    fingerprint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    DirectNew,
    ConflictRekey,
    PurgedRekey,
    SkipIdentical,
    SkipTrash,
}

#[derive(Debug, Clone)]
struct ItemPlan {
    action: Action,
    source_active_index: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct FolderPlan {
    map: BTreeMap<FolderId, FolderId>,
    new_folders: Vec<FolderRecord>,
    reused: usize,
    created: usize,
}

#[derive(Debug, Clone)]
struct MergePlan {
    actions: Vec<ItemPlan>,
    preview: CloudSyncMergePreview,
    folder_plan: FolderPlan,
    merged_clip_tags: Vec<String>,
    merged_gallery_tags: Vec<String>,
    merged_tag_styles: BTreeMap<String, TagStyleRecord>,
    library_changed: bool,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(Sha256::digest(bytes).as_slice())
}

fn meta_file(dest: &Fullfold, key: &str) -> PathBuf {
    dest.meta_path().join(key)
}

fn ensure_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        Err(CoreError::Canceled)
    } else {
        Ok(())
    }
}

fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let path = Path::new(rel);
    if path.is_absolute()
        || rel.contains('\\')
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(CoreError::Corrupt(format!("相对路径非法：{rel}")));
    }
    Ok(root.join(path))
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

fn absolute_lexical(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn validate_roots_disjoint(source: &Path, dest: &Path) -> Result<()> {
    let source_abs = absolute_lexical(source);
    let dest_abs = absolute_lexical(dest);
    if path_is_within(&dest_abs, &source_abs) || path_is_within(&source_abs, &dest_abs) {
        return Err(CoreError::Unsupported(
            "合并图库位置不能与原图库相同或互相嵌套，请选择独立位置".to_string(),
        ));
    }
    Ok(())
}

fn validate_preview_dest_empty(dest: &Path) -> Result<()> {
    if dest.exists() {
        let mut entries = fs::read_dir(dest)?;
        if entries.next().is_some() {
            return Err(CoreError::Unsupported(
                "所选合并图库位置不是空文件夹，请选择新的空位置".to_string(),
            ));
        }
    }
    Ok(())
}

fn cleanup_created_dest(dest_root: &Path, dest_created: bool) {
    if dest_created {
        let _ = fs::remove_dir_all(dest_root);
    } else if dest_root.is_dir() {
        if let Ok(entries) = fs::read_dir(dest_root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

fn validate_item_refs(item: &ItemJson, dir: &Path, attachments: &[AttachmentRef]) -> Result<()> {
    if item.schema_version > MAX_ITEM_SCHEMA_VERSION {
        return Err(CoreError::Unsupported(format!(
            "条目 {} 的 schema_version 高于本机支持版本",
            item.id
        )));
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

fn scan_library(
    ff: &Fullfold,
    collect_trash_attachments: bool,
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
    let mut trashed = Vec::new();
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
            trashed.push((
                item.id.clone(),
                item.deleted_at.clone().unwrap_or_default(),
            ));
            if collect_trash_attachments {
                let _ = collect_attachments(&scanned_item.dir)?;
            }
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

fn metadata_library_path(ff: &Fullfold) -> PathBuf {
    ff.meta_path().join("library.json")
}

fn sync_equiv(item: &ItemJson, attachments: &[AttachmentRef]) -> Result<String> {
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

fn snapshot_fingerprint(snapshot: &LibrarySnapshot, include_content: bool) -> Result<String> {
    let mut entries = Vec::new();
    for active in &snapshot.active {
        let item = if include_content {
            serde_json::to_value(snapshot_item(&active.item)?)
                .map_err(|error| CoreError::Corrupt(format!("条目快照序列化失败：{error}")))?
        } else {
            serde_json::json!({ "id": active.item.id, "title": active.item.title })
        };
        entries.push(serde_json::json!({
            "id": active.item.id,
            "item": item,
            "attachments": active.attachments.iter().map(|a| serde_json::json!({
                "path": a.path, "sha256": a.sha256, "bytes": a.bytes
            })).collect::<Vec<_>>(),
        }));
    }
    entries.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let trashed: Vec<_> = snapshot.trashed.iter().cloned().collect();
    let value = serde_json::json!({
        "library_id": snapshot.library.id,
        "active": entries,
        "trashed": trashed,
        "folders": snapshot.library.folders, // FolderRecord is serializable
        "clip_tags": normalize_tags(&snapshot.library.clip_tags),
        "gallery_tags": normalize_tags(&snapshot.library.gallery_tags),
        "tag_styles": snapshot.library.tag_styles,
        "purged": snapshot.purged_ids,
    });
    let bytes = serde_json::to_vec(&value)
        .map_err(|error| CoreError::Corrupt(format!("指纹序列化失败：{error}")))?;
    Ok(sha256_hex(&bytes))
}

fn scope_key(scope: crate::api::ScopeFilter) -> &'static str {
    match scope {
        crate::api::ScopeFilter::Gallery => "gallery",
        crate::api::ScopeFilter::Clips => "clips",
    }
}

fn folder_path_key(
    folder: &FolderRecord,
    by_id: &BTreeMap<String, &FolderRecord>,
) -> Result<String> {
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    let mut current = Some(folder);
    while let Some(found) = current {
        if !seen.insert(found.id.clone()) {
            return Err(corrupt("原图库文件夹结构存在循环，请先修复后再合并"));
        }
        names.push(found.name.clone());
        current = match found.parent.as_deref() {
            Some(parent_id) => {
                let parent = by_id.get(parent_id).ok_or_else(|| {
                    CoreError::Corrupt(format!(
                        "原图库文件夹 {} 的父文件夹 {} 缺失，请先修复",
                        found.id, parent_id
                    ))
                })?;
                Some(*parent)
            }
            None => None,
        };
    }
    names.reverse();
    let port = (scope_key(folder.scope), names);
    serde_json::to_string(&port)
        .map_err(|error| CoreError::Corrupt(format!("文件夹路径序列化失败：{error}")))
}

fn corrupt(message: &str) -> CoreError {
    CoreError::Corrupt(message.to_string())
}

fn plan_folders(
    a_lib: &LibraryJson,
    b_lib: &LibraryJson,
    allocate: bool,
) -> Result<FolderPlan> {
    let a_active: Vec<&FolderRecord> = a_lib
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .collect();
    let a_by_id: BTreeMap<String, &FolderRecord> =
        a_active.iter().map(|f| (f.id.clone(), *f)).collect();
    let mut a_paths: BTreeMap<String, String> = BTreeMap::new();
    for folder in &a_active {
        let key = folder_path_key(folder, &a_by_id)?;
        a_paths.entry(key).or_insert_with(|| folder.id.clone());
    }

    let b_active: Vec<&FolderRecord> = b_lib
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .collect();
    let b_by_id: BTreeMap<String, &FolderRecord> =
        b_active.iter().map(|f| (f.id.clone(), *f)).collect();
    // 先按路径深度排序，保证新建父文件夹在子文件夹之前。
    let mut b_with_key: Vec<(String, usize, &FolderRecord)> = Vec::new();
    for folder in &b_active {
        let key = folder_path_key(folder, &b_by_id)?;
        let depth = key.matches("\u{1f}").count(); // 仅作粗略排序，不影响结果
        let depth = key.chars().filter(|c| *c == ',').count() + depth;
        b_with_key.push((key, depth, folder));
    }
    b_with_key.sort_by(|a, b| (a.1, &a.0, &a.2.id).cmp(&(b.1, &b.0, &b.2.id)));

    let mut used_ids: BTreeSet<String> = a_lib.folders.iter().map(|f| f.id.clone()).collect();
    let mut created_by_path: BTreeMap<String, String> = BTreeMap::new();
    let mut plan = FolderPlan::default();
    let mut preview_counter = 0usize;
    for (key, _, folder) in b_with_key {
        if let Some(existing) = a_paths.get(&key) {
            plan.map.insert(folder.id.clone(), existing.clone());
            plan.reused += 1;
            continue;
        }
        if let Some(existing) = created_by_path.get(&key) {
            plan.map.insert(folder.id.clone(), existing.clone());
            continue;
        }
        let mapped_parent = match folder.parent.as_deref() {
            Some(parent) => Some(plan.map.get(parent).cloned().ok_or_else(|| {
                CoreError::Corrupt(format!(
                    "原图库文件夹 {} 的父文件夹未映射",
                    folder.id
                ))
            })?),
            None => None,
        };
        let new_id_value = if allocate {
            let mut candidate = new_id("fld");
            while used_ids.contains(&candidate) {
                candidate = new_id("fld");
            }
            candidate
        } else {
            preview_counter += 1;
            format!("preview_fld_{preview_counter}")
        };
        used_ids.insert(new_id_value.clone());
        let mut new_folder = (*folder).clone();
        new_folder.id = new_id_value.clone();
        new_folder.parent = mapped_parent;
        new_folder.deleted_at = None;
        plan.map.insert(folder.id.clone(), new_id_value.clone());
        created_by_path.insert(key, new_id_value);
        plan.new_folders.push(new_folder);
        plan.created += 1;
    }
    Ok(plan)
}

fn merged_tags(a: &[String], b: &[String]) -> Result<Vec<String>> {
    let mut combined: Vec<String> = Vec::new();
    combined.extend(a.iter().cloned());
    combined.extend(b.iter().cloned());
    let tags = normalize_tags(combined);
    // normalize_tags 与协议校验使用相同的标签集合规则；这里保持确定性排序。
    Ok(tags)
}

fn estimate_batches(items: &[&ActiveItem], library_changed: bool) -> (u64, usize, usize) {
    let mut unique_bytes: BTreeMap<String, u64> = BTreeMap::new();
    for active in items {
        for attachment in &active.attachments {
            unique_bytes
                .entry(attachment.sha256.clone())
                .or_insert(attachment.bytes);
        }
    }
    let upload_bytes = unique_bytes.values().copied().sum::<u64>();

    let mut batches = 0usize;
    let mut oversized_items = 0usize;
    let mut batch_changes = 0usize;
    let mut batch_attachments: BTreeSet<String> = BTreeSet::new();
    let mut batch_bytes = 0u64;
    for active in items {
        let mut item_shas = BTreeSet::new();
        let mut item_bytes = 0u64;
        for attachment in &active.attachments {
            if item_shas.insert(attachment.sha256.clone()) {
                item_bytes = item_bytes.saturating_add(attachment.bytes);
            }
        }
        let single_oversized = item_shas.len() > 2048 || item_bytes > 256 * 1024 * 1024;
        if single_oversized {
            oversized_items += 1;
        }
        let new_attachments: usize = item_shas
            .iter()
            .filter(|sha| !batch_attachments.contains(*sha))
            .count();
        let new_bytes: u64 = item_shas
            .iter()
            .filter(|sha| !batch_attachments.contains(*sha))
            .filter_map(|sha| {
                active
                    .attachments
                    .iter()
                    .find(|a| a.sha256 == *sha)
                    .map(|a| a.bytes)
            })
            .sum();
        let fits = batch_changes + 1 <= 1000
            && batch_attachments.len() + new_attachments <= 2048
            && batch_bytes.saturating_add(new_bytes) <= 256 * 1024 * 1024;
        if !fits && (batch_changes > 0 || !batch_attachments.is_empty()) && !single_oversized {
            batches += 1;
            batch_changes = 0;
            batch_attachments.clear();
            batch_bytes = 0;
        }
        batch_changes += 1;
        batch_attachments.extend(item_shas);
        batch_bytes = batch_bytes.saturating_add(new_bytes);
        if single_oversized {
            batches += 1;
            batch_changes = 0;
            batch_attachments.clear();
            batch_bytes = 0;
        }
    }
    if library_changed {
        if batch_changes >= 1000 {
            batches += 1;
            batch_changes = 0;
        }
        batch_changes += 1;
    }
    if batch_changes > 0 || !batch_attachments.is_empty() {
        batches += 1;
    }
    (upload_bytes, batches.max(if items.is_empty() && !library_changed { 0 } else { 1 }), oversized_items)
}

fn duplicate_key(item: &ItemJson) -> Option<String> {
    let url = item.source_url.as_deref().map(str::trim).filter(|v| !v.is_empty());
    if let Some(url) = url {
        return Some(format!("url:{}:{url}", match item.kind {
            ItemKind::Article => "article",
            ItemKind::Image => "image",
            ItemKind::Video => "video",
        }));
    }
    if item.kind == ItemKind::Image {
        let sha = item.sha256.trim();
        if !sha.is_empty() {
            return Some(format!("sha:{sha}"));
        }
    }
    item.media_url.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(|url| format!("media:{url}"))
}

fn duplicate_group_count(a_active: &[ActiveItem], b_active: &[ActiveItem]) -> usize {
    let mut groups: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for active in a_active {
        if let Some(key) = duplicate_key(&active.item) {
            groups.entry(key).or_default().0.insert(active.item.id.clone());
        }
    }
    for active in b_active {
        if let Some(key) = duplicate_key(&active.item) {
            groups.entry(key).or_default().1.insert(active.item.id.clone());
        }
    }
    groups
        .values()
        .filter(|(a, b)| {
            a.iter().any(|aid| b.iter().any(|bid| aid != bid))
        })
        .count()
}

fn validate_source_folders_for_items(source: &LibrarySnapshot) -> Result<()> {
    let active_folders: BTreeSet<&str> = source
        .library
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .map(|f| f.id.as_str())
        .collect();
    for item in &source.active {
        for folder in &item.item.folders {
            if !active_folders.contains(folder.as_str()) {
                return Err(CoreError::Corrupt(format!(
                    "原图库条目 {} 引用了不存在的文件夹 {}，请先修复后再合并",
                    item.item.id, folder
                )));
            }
        }
    }
    Ok(())
}

fn build_merge_plan(
    source: &LibrarySnapshot,
    dest: &LibrarySnapshot,
    allocate_folders: bool,
) -> Result<MergePlan> {
    validate_source_folders_for_items(source)?;
    let dest_by_id: BTreeMap<&str, &ActiveItem> = dest
        .active
        .iter()
        .map(|item| (item.item.id.as_str(), item))
        .collect();
    let mut actions = Vec::new();
    let mut direct_new = 0usize;
    let mut same_id_conflict_rekey = 0usize;
    let mut cloud_purged_rekey = 0usize;
    let mut identical_skipped = 0usize;
    let mut upload_indices: Vec<usize> = Vec::new();
    for (index, active) in source.active.iter().enumerate() {
        if let Some(existing) = dest_by_id.get(active.item.id.as_str()) {
            let a_att = dest
                .matched_attachments
                .get(&active.item.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let a_equiv = sync_equiv(&existing.item, a_att)?;
            let b_equiv = sync_equiv(&active.item, &active.attachments)?;
            if a_equiv == b_equiv {
                identical_skipped += 1;
                actions.push(ItemPlan {
                    action: Action::SkipIdentical,
                    source_active_index: Some(index),
                });
            } else {
                same_id_conflict_rekey += 1;
                upload_indices.push(index);
                actions.push(ItemPlan {
                    action: Action::ConflictRekey,
                    source_active_index: Some(index),
                });
            }
        } else if dest.purged_ids.contains(&active.item.id) {
            cloud_purged_rekey += 1;
            upload_indices.push(index);
            actions.push(ItemPlan {
                action: Action::PurgedRekey,
                source_active_index: Some(index),
            });
        } else {
            direct_new += 1;
            upload_indices.push(index);
            actions.push(ItemPlan {
                action: Action::DirectNew,
                source_active_index: Some(index),
            });
        }
    }
    let source_trash_skipped = source.trashed.len();
    let folder_plan = plan_folders(&dest.library, &source.library, allocate_folders)?;
    let merged_clip_tags = merged_tags(&dest.library.clip_tags, &source.library.clip_tags)?;
    let merged_gallery_tags = merged_tags(&dest.library.gallery_tags, &source.library.gallery_tags)?;
    let merged_tag_styles = merge_tag_styles(&dest.library.tag_styles, &source.library.tag_styles);
    let tags_added = {
        let a_clip: BTreeSet<String> = normalize_tags(&dest.library.clip_tags).into_iter().collect();
        let a_gallery: BTreeSet<String> =
            normalize_tags(&dest.library.gallery_tags).into_iter().collect();
        let b_clip: BTreeSet<String> = normalize_tags(&source.library.clip_tags).into_iter().collect();
        let b_gallery: BTreeSet<String> =
            normalize_tags(&source.library.gallery_tags).into_iter().collect();
        b_clip.difference(&a_clip).count() + b_gallery.difference(&a_gallery).count()
    };
    let tag_styles_changed = merged_tag_styles
        .iter()
        .filter(|(key, value)| dest.library.tag_styles.get(*key) != Some(*value))
        .count();
    let library_changed =
        folder_plan.created > 0 || tags_added > 0 || tag_styles_changed > 0;
    let upload_items_refs: Vec<&ActiveItem> = upload_indices
        .iter()
        .map(|idx| &source.active[*idx])
        .collect();
    let (upload_bytes, upload_batches, oversized_items) =
        estimate_batches(&upload_items_refs, library_changed);
    let suspected_duplicate_groups = duplicate_group_count(&dest.active, &source.active);
    let upload_items = upload_indices.len();
    let preview = CloudSyncMergePreview {
        source_library_name: source.library.name.clone(),
        cloud_library_id: dest.library.id.clone(),
        cloud_active_items: dest.active.len(),
        cloud_trashed_items: dest.trashed.len(),
        source_active_items: source.active.len(),
        source_trashed_items: source.trashed.len(),
        direct_new,
        same_id_conflict_rekey,
        cloud_purged_rekey,
        identical_skipped,
        source_trash_skipped,
        suspected_duplicate_groups,
        folders_reused: folder_plan.reused,
        folders_created: folder_plan.created,
        tags_added,
        tag_styles_changed,
        upload_items,
        upload_bytes,
        upload_batches,
        oversized_items,
    };
    Ok(MergePlan {
        actions,
        preview,
        folder_plan,
        merged_clip_tags,
        merged_gallery_tags,
        merged_tag_styles,
        library_changed,
    })
}

fn pull_all_cloud(
    dest: &Fullfold,
    storage: &dyn SyncStorage,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(CloudSyncMergeProgress),
) -> Result<()> {
    let mut total_batches = 0usize;
    let mut total_changes = 0usize;
    let mut last_tail = (usize::MAX, usize::MAX);
    for round in 0..20_000usize {
        ensure_cancel(cancel)?;
        let report = dest.sync_pull(storage)?;
        total_batches = total_batches.saturating_add(report.batches);
        total_changes = total_changes.saturating_add(report.changes);
        progress(CloudSyncMergeProgress::DownloadingCloud {
            batches: total_batches,
            changes: total_changes,
        });
        ensure_cancel(cancel)?;
        if report.remaining_batches == 0 && report.remaining_recovery == 0 {
            return Ok(());
        }
        if report.batches == 0 && (report.remaining_batches, report.remaining_recovery) == last_tail {
            return Err(CoreError::Corrupt(format!(
                "云端图库分批下载未继续推进（剩余 {} 批 / {} 项恢复）",
                report.remaining_batches, report.remaining_recovery
            )));
        }
        last_tail = (report.remaining_batches, report.remaining_recovery);
        if round == 19_999 {
            return Err(CoreError::Corrupt(
                "云端图库分批下载轮次超过安全上限，已停止".to_string(),
            ));
        }
    }
    Ok(())
}

pub(crate) fn merge_preview(
    source: &Fullfold,
    storage: &dyn SyncStorage,
    dest_root: &Path,
    dest_name: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(CloudSyncMergeProgress),
) -> Result<CloudSyncMergePreview> {
    ensure_cancel(cancel)?;
    validate_roots_disjoint(source.root(), dest_root)?;
    validate_preview_dest_empty(dest_root)?;
    let conflicts = source.cloud_sync_conflicts()?;
    if !conflicts.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "原图库还有 {} 个未解决的同步冲突，请先在原图库处理后再合并",
            conflicts.len()
        )));
    }
    let guarded = CanceledStorage {
        inner: storage,
        cancel,
    };
    let dest_created = !dest_root.exists();
    if let Some(parent) = dest_root.parent() {
        fs::create_dir_all(parent)?;
    }
    let dest_name = if dest_name.trim().is_empty() {
        dest_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("合并图库")
            .to_string()
    } else {
        dest_name.trim().to_string()
    };
    let result = (|| -> Result<CloudSyncMergePreview> {
        let dest = Fullfold::open_named(dest_root, Some(&dest_name))?;
        // 只读加入云端 A：干净空库 adopt A 身份、建立状态，不写云端。
        dest.sync_join(&guarded)?;
        progress(CloudSyncMergeProgress::DownloadingCloud {
            batches: 0,
            changes: 0,
        });
        pull_all_cloud(&dest, &guarded, cancel, progress)?;
        ensure_cancel(cancel)?;
        progress(CloudSyncMergeProgress::ReadingLocal);
        let mut source_snapshot = scan_library(source, true, None)?;
        source_snapshot.fingerprint = snapshot_fingerprint(&source_snapshot, true)?;
        let source_ids: BTreeSet<String> = source_snapshot
            .active
            .iter()
            .map(|item| item.item.id.clone())
            .collect();
        let mut dest_snapshot = scan_library(&dest, false, Some(&source_ids))?;
        let library_id = dest.info().id;
        let store = open_store(&dest, &library_id)?;
        dest_snapshot.purged_ids = store.locally_purged_ids()?;
        dest_snapshot.fingerprint = snapshot_fingerprint(&dest_snapshot, false)?;
        let plan = build_merge_plan(&source_snapshot, &dest_snapshot, false)?;
        if plan.preview.cloud_library_id != library_id {
            return Err(CoreError::Corrupt(
                "合并预览的云端图库身份不一致".to_string(),
            ));
        }
        let stored = StoredPlan {
            version: PLAN_VERSION,
            source_library_id: source.info().id,
            source_library_name: source_snapshot.library.name.clone(),
            source_fingerprint: source_snapshot.fingerprint.clone(),
            cloud_library_id: library_id,
            cloud_fingerprint: dest_snapshot.fingerprint.clone(),
            dest_name: dest_name.clone(),
            dest_created,
            preview: plan.preview.clone(),
        };
        let plan_path = meta_file(&dest, PLAN_KEY);
        if let Some(parent) = plan_path.parent() {
            fs::create_dir_all(parent)?;
        }
        atomic_write_json(&plan_path, &stored)?;
        Ok(plan.preview)
    })();
    if result.is_err() {
        cleanup_created_dest(dest_root, dest_created);
    }
    result
}

fn rollback_in_progress(dest: &Fullfold, dest_root: &Path) -> Result<()> {
    let backup_lib = meta_file(dest, CLOUD_LIBRARY_BACKUP_KEY);
    let backup_state = meta_file(dest, CLOUD_STATE_BACKUP_KEY);
    if backup_lib.is_file() {
        let bytes = fs::read(&backup_lib)?;
        fs::write(metadata_library_path(dest), bytes)?;
    }
    if backup_state.is_file() {
        let state_path = dest.meta_path().join("sync").join("state.db");
        if let Some(parent) = state_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&backup_state, &state_path)?;
        let _ = fs::remove_file(state_path.with_extension("db-wal"));
        let _ = fs::remove_file(state_path.with_extension("db-shm"));
    }
    let journal = meta_file(dest, JOURNAL_KEY);
    if let Ok(text) = fs::read_to_string(&journal) {
        for line in text.lines() {
            let rel = line.trim();
            if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.contains('\\') {
                continue;
            }
            let target = dest_root.join(rel);
            if target.is_dir() {
                let _ = fs::remove_dir_all(&target);
            } else if target.is_file() {
                let _ = fs::remove_file(&target);
            }
        }
    }
    for key in [IN_PROGRESS_KEY, JOURNAL_KEY, CLOUD_LIBRARY_BACKUP_KEY, CLOUD_STATE_BACKUP_KEY] {
        let _ = fs::remove_file(meta_file(dest, key));
    }
    let _ = fs::remove_file(dest.meta_path().join("index.db"));
    let _ = fs::remove_file(dest.meta_path().join("index.db-wal"));
    let _ = fs::remove_file(dest.meta_path().join("index.db-shm"));
    Ok(())
}

fn allocate_item_id(used: &mut BTreeSet<String>) -> String {
    let mut candidate = new_id("cap");
    while used.contains(&candidate) {
        candidate = new_id("cap");
    }
    used.insert(candidate.clone());
    candidate
}

fn safe_source_item_dir(source_root: &Path, item_id: &str) -> Result<PathBuf> {
    for entry in crate::index::scan(source_root).items {
        if entry.item.id == item_id {
            return Ok(entry.dir);
        }
    }
    Err(CoreError::Corrupt(format!(
        "原图库条目 {} 在合并准备期间不可读，请重新预览",
        item_id
    )))
}

fn apply_plan(
    source: &Fullfold,
    dest: &Fullfold,
    dest_root: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(CloudSyncMergeProgress),
) -> Result<CloudSyncMergeResult> {
    let plan_path = meta_file(dest, PLAN_KEY);
    let plan_json = fs::read(&plan_path)?;
    let stored: StoredPlan = serde_json::from_slice(&plan_json)
        .map_err(|error| CoreError::Corrupt(format!("合并计划损坏：{error}")))?;
    if stored.version != PLAN_VERSION {
        return Err(CoreError::Corrupt("合并计划版本不受支持".to_string()));
    }
    if stored.source_library_id != source.info().id {
        return Err(CoreError::Unsupported(
            "合并计划的来源图库与当前图库不一致，请重新预览".to_string(),
        ));
    }
    let mut source_snapshot = scan_library(source, true, None)?;
    source_snapshot.fingerprint = snapshot_fingerprint(&source_snapshot, true)?;
    if source_snapshot.fingerprint != stored.source_fingerprint {
        return Err(CoreError::Unsupported(
            "原图库在预览后发生变化，请重新预览合并（原图库与云端均未修改）".to_string(),
        ));
    }
    let source_ids: BTreeSet<String> = source_snapshot
        .active
        .iter()
        .map(|item| item.item.id.clone())
        .collect();
    let mut dest_snapshot = scan_library(dest, false, Some(&source_ids))?;
    let library_id = dest.info().id;
    if library_id != stored.cloud_library_id {
        return Err(CoreError::Corrupt(
            "合并图库身份与预览不一致，请重新预览".to_string(),
        ));
    }
    let store = open_store(dest, &library_id)?;
    dest_snapshot.purged_ids = store.locally_purged_ids()?;
    dest_snapshot.fingerprint = snapshot_fingerprint(&dest_snapshot, false)?;
    if dest_snapshot.fingerprint != stored.cloud_fingerprint {
        return Err(CoreError::Corrupt(
            "云端图库在预览后发生变化，请重新预览合并".to_string(),
        ));
    }
    let plan = build_merge_plan(&source_snapshot, &dest_snapshot, true)?;
    if plan.preview.upload_items != stored.preview.upload_items
        || plan.preview.direct_new != stored.preview.direct_new
        || plan.preview.same_id_conflict_rekey != stored.preview.same_id_conflict_rekey
        || plan.preview.cloud_purged_rekey != stored.preview.cloud_purged_rekey
        || plan.preview.identical_skipped != stored.preview.identical_skipped
        || plan.preview.source_trash_skipped != stored.preview.source_trash_skipped
    {
        return Err(corrupt("合并计划与预览计数不一致，请重新预览"));
    }

    // 备份 A 克隆库的 library.json 与同步状态，供崩溃后下一次重试先回滚。
    let backup_lib = meta_file(dest, CLOUD_LIBRARY_BACKUP_KEY);
    let backup_state = meta_file(dest, CLOUD_STATE_BACKUP_KEY);
    store.checkpoint()?;
    fs::copy(metadata_library_path(dest), &backup_lib)?;
    let state_path = dest.meta_path().join("sync").join("state.db");
    fs::copy(&state_path, &backup_state)?;
    let journal = meta_file(dest, JOURNAL_KEY);
    fs::write(&journal, b"")?;
    fs::write(meta_file(dest, IN_PROGRESS_KEY), b"in-progress")?;

    // 1) 配置文件（文件夹/标签/样式）先落盘，并记录图库级待发变更。
    let merged_folders = {
        let mut folders = dest_snapshot.library.folders.clone();
        folders.extend(plan.folder_plan.new_folders.clone());
        folders
    };
    if plan.library_changed {
        dest.merge_apply_library_config(
            merged_folders.clone(),
            plan.merged_clip_tags.clone(),
            plan.merged_gallery_tags.clone(),
            plan.merged_tag_styles.clone(),
        )?;
    }

    // 2) 导入条目：每条完整正文+附件同版复制，保留 B 版本；冲突/清空 ID 另存新 ID。
    let mut used_ids: BTreeSet<String> = dest_snapshot
        .active
        .iter()
        .map(|i| i.item.id.clone())
        .chain(dest_snapshot.trashed.iter().map(|(id, _)| id.clone()))
        .chain(source_ids.iter().cloned())
        .collect();
    let uploads: Vec<usize> = plan
        .actions
        .iter()
        .filter_map(|item| match item.action {
            Action::DirectNew | Action::ConflictRekey | Action::PurgedRekey => {
                item.source_active_index
            }
            _ => None,
        })
        .collect();
    let total = uploads.len();
    for (done, source_index) in uploads.into_iter().enumerate() {
        ensure_cancel(cancel)?;
        let active = &source_snapshot.active[source_index];
        let action = plan.actions[source_index].action;
        let target_id = match action {
            Action::DirectNew => active.item.id.clone(),
            Action::ConflictRekey | Action::PurgedRekey => allocate_item_id(&mut used_ids),
            _ => continue,
        };
        let mut item = active.item.clone();
        item.id = target_id.clone();
        item.source_path = None;
        item.quiet_doc = None;
        item.video_file = None;
        item.live_photo_video = None;
        for video in &mut item.videos {
            video.file = None;
            video.bytes = 0;
        }
        item.folders = item
            .folders
            .iter()
            .map(|folder| {
                plan.folder_plan.map.get(folder).cloned().ok_or_else(|| {
                    CoreError::Corrupt(format!(
                        "条目 {} 的文件夹 {} 未映射",
                        active.item.id, folder
                    ))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        item.folders.sort();
        item.folders.dedup();
        item.tags = normalize_tags(&item.tags);
        let target = canonical_dir(dest.root(), &item)?;
        if target.exists() {
            return Err(CoreError::Corrupt(format!(
                "合并图库目标条目目录已存在：{}",
                target_id
            )));
        }
        let staged = StagedItem::new(dest.meta_path(), &target_id, "merge-import")?;
        let payload = staged.payload().to_path_buf();
        for attachment in &active.attachments {
            let from = safe_join(&active.dir, &attachment.path)?;
            let bytes = fs::read(&from).map_err(|error| {
                CoreError::Io(std::io::Error::other(format!(
                    "读取原图库附件 {} 失败：{error}（请重试或修复原库）",
                    attachment.path
                )))
            })?;
            if bytes.len() as u64 != attachment.bytes || sha256_hex(&bytes) != attachment.sha256 {
                return Err(CoreError::Unsupported(
                    "原图库内容在合并准备期间发生变化，请重新预览合并".to_string(),
                ));
            }
            let to = safe_join(&payload, &attachment.path)?;
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            atomic_write(&to, &bytes)?;
        }
        write_item_json(&payload, &item)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let rel_target = target
            .strip_prefix(dest_root)
            .map_err(|_| corrupt("合并目标路径越界"))?
            .to_string_lossy()
            .replace('\\', "/");
        {
            let mut file = OpenOptions::new().create(true).append(true).open(&journal)?;
            writeln!(file, "{rel_target}")?;
            file.flush()?;
        }
        staged.publish(&target)?;
        record_created(dest, &target)?;
        let store = open_store(dest, &library_id)?;
        store.set_meta(&format!("merge_import:{target_id}"), "1")?;
        progress(CloudSyncMergeProgress::Importing {
            done: done + 1,
            total,
        });
    }
    dest.merge_rescan()?;
    let result = CloudSyncMergeResult {
        preview: plan.preview.clone(),
        merge_library_id: library_id,
        merge_library_name: stored.dest_name.clone(),
        imported_items: plan.preview.upload_items,
        skipped_identical: plan.preview.identical_skipped,
        same_id_conflict_rekey: plan.preview.same_id_conflict_rekey,
        purged_rekey: plan.preview.cloud_purged_rekey,
        source_trash_skipped: plan.preview.source_trash_skipped,
        source_library_name: source_snapshot.library.name.clone(),
    };
    let ready = StoredReady {
        version: PLAN_VERSION,
        result: result.clone(),
    };
    atomic_write_json(&meta_file(dest, READY_KEY), &ready)?;
    for key in [IN_PROGRESS_KEY, JOURNAL_KEY, CLOUD_LIBRARY_BACKUP_KEY, CLOUD_STATE_BACKUP_KEY] {
        let _ = fs::remove_file(meta_file(dest, key));
    }
    progress(CloudSyncMergeProgress::Prepared);
    Ok(result)
}

pub(crate) fn merge_apply(
    source: &Fullfold,
    dest_root: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(CloudSyncMergeProgress),
) -> Result<CloudSyncMergeResult> {
    ensure_cancel(cancel)?;
    validate_roots_disjoint(source.root(), dest_root)?;
    if !dest_root.is_dir() {
        return Err(CoreError::NotFound(
            "合并图库尚未准备，请先完成合并预览".to_string(),
        ));
    }
    let stored_plan_bytes = {
        let plan_path = crate::meta_dir(dest_root).join(PLAN_KEY);
        fs::read(&plan_path).ok()
    };
    let Some(bytes) = stored_plan_bytes else {
        return Err(CoreError::NotFound(
            "未找到合并预览计划，请重新开始合并".to_string(),
        ));
    };
    let stored: StoredPlan = serde_json::from_slice(&bytes)
        .map_err(|error| CoreError::Corrupt(format!("合并计划损坏：{error}")))?;
    let result = (|| -> Result<CloudSyncMergeResult> {
        let dest = Fullfold::open_named(dest_root, Some(&stored.dest_name))?;
        if meta_file(&dest, IN_PROGRESS_KEY).is_file() {
            rollback_in_progress(&dest, dest_root)?;
            // 重新打开索引被清空后的合并图库，继续重试导入。
            drop(dest);
            let reopened = Fullfold::open_named(dest_root, Some(&stored.dest_name))?;
            return apply_plan(source, &reopened, dest_root, cancel, progress);
        }
        apply_plan(source, &dest, dest_root, cancel, progress)
    })();
    if result.is_err() {
        cleanup_created_dest(dest_root, stored.dest_created);
    }
    result
}

/// 合并图库当前是否仍有未上传的导入条目（用于上传前/批前同样 ID 并发检查）。
pub(crate) fn merge_upload_active(ff: &Fullfold) -> bool {
    ff.meta_path().join(READY_KEY).is_file() && crate::sync::enabled(ff)
}

/// 在合并上传前检查远端新出现的同 ID 变更，并给本机待发导入条目另存新 ID。
/// 返回是否检测到远端新批次（调用方随后应拉取收敛）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn guard_merge_upload_collisions(
    ff: &Fullfold,
    storage: &dyn SyncStorage,
) -> Result<bool> {
    let library_id = ff.info().id;
    if !crate::sync::enabled(ff) {
        return Ok(false);
    }
    let store = open_store(ff, &library_id)?;
    let protocol = store.protocol();
    if protocol != SYNC_PROTOCOL {
        return Err(CoreError::Unsupported(
            "同步协议版本与合并图库不一致".to_string(),
        ));
    }
    // 收集本机当前待发且标记为合并导入的 Create 条目。
    let mut imported_pending: BTreeMap<String, ChangeBody> = BTreeMap::new();
    for (item_id, pending) in store.list_pending(2000)? {
        if store.get_meta(&format!("merge_import:{item_id}"))?.is_none() {
            continue;
        }
        if matches!(pending.body, ChangeBody::Create { .. }) {
            imported_pending.insert(item_id, pending.body);
        }
    }
    if imported_pending.is_empty() {
        return Ok(false);
    }
    let device_id = store.device_id().to_string();
    let cursors = store.cursors()?;
    let header_bytes = storage
        .get("library.json")?
        .ok_or_else(|| CoreError::NotFound("远端没有当前合并图库的库头".to_string()))?;
    let header: RemoteLibrary = serde_json::from_slice(&header_bytes)
        .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
    crate::sync::protocol::validate_remote_library(&header, &library_id, protocol)?;
    let mut remote_changed = false;
    let mut colliding = BTreeSet::new();
    for key in storage.list("devices/")? {
        let Some(device) = key
            .strip_prefix("devices/")
            .and_then(|rest| rest.strip_suffix("/progress.json"))
        else {
            continue;
        };
        if device.is_empty() || device == device_id {
            continue;
        }
        let progress_bytes = storage.get(&key)?.ok_or_else(|| {
            CoreError::Corrupt(format!("远端设备进度缺失：{key}"))
        })?;
        let progress: crate::sync::DeviceProgress = serde_json::from_slice(&progress_bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端设备进度损坏：{error}")))?;
        crate::sync::protocol::validate_device_progress(&progress, device, &library_id, protocol)?;
        let cursor = cursors.get(device).copied().unwrap_or(0);
        if progress.latest_seq <= cursor {
            continue;
        }
        remote_changed = true;
        for seq in cursor.saturating_add(1)..=progress.latest_seq {
            let batch_key = format!("batches/{device}/{seq}.json");
            let batch_bytes = storage.get(&batch_key)?.ok_or_else(|| {
                CoreError::Corrupt(format!("远端缺失批次：{batch_key}"))
            })?;
            let batch: crate::sync::RemoteBatch = serde_json::from_slice(&batch_bytes)
                .map_err(|error| CoreError::Corrupt(format!("批次解析失败：{error}")))?;
            crate::sync::protocol::validate_batch(&batch, device, seq, &library_id, protocol)?;
            for change in &batch.changes {
                match &change.body {
                    ChangeBody::Create { .. } | ChangeBody::Update { .. } => {
                        if imported_pending.contains_key(&change.item_id) {
                            colliding.insert(change.item_id.clone());
                        }
                    }
                    ChangeBody::Purge { item_ids, .. } => {
                        for id in item_ids {
                            if imported_pending.contains_key(id) {
                                colliding.insert(id.clone());
                            }
                        }
                    }
                    ChangeBody::Library { .. } => {}
                }
            }
        }
    }
    if colliding.is_empty() {
        return Ok(remote_changed);
    }
    // 为每个碰撞条目另存新 ID：移动本地条目目录、更新 item.json 与待发 Create。
    let mut used: BTreeSet<String> = BTreeSet::new();
    for active in scan_library(ff, false, None)?.active {
        used.insert(active.item.id);
    }
    for (old_id, body) in imported_pending {
        if !colliding.contains(&old_id) {
            continue;
        }
        let ChangeBody::Create { .. } = &body else {
            return Err(CoreError::Unsupported(format!(
                "合并条目 {old_id} 已不是新建待发状态，无法在云端同 ID 变化后安全重编号，已停止上传"
            )));
        };
        let mut item = scan_library_item(ff, &old_id)?;
        let new_id_value = allocate_item_id(&mut used);
        let old_dir = ff.locate(&old_id)?.dir;
        let new_item_id = new_id_value.clone();
        item.id = new_item_id.clone();
        let new_dir = canonical_dir(ff.root(), &item)?;
        if new_dir.exists() {
            return Err(CoreError::Corrupt(format!(
                "合并重编号目标已存在：{new_item_id}"
            )));
        }
        if let Some(parent) = new_dir.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&old_dir, &new_dir)?;
        let write_result = write_item_json(&new_dir, &item);
        if let Err(error) = write_result {
            let _ = fs::rename(&new_dir, &old_dir);
            return Err(error);
        }
        let pending = store.get_pending(&old_id)?.ok_or_else(|| {
            CoreError::Corrupt(format!("合并导入条目 {old_id} 的待发记录丢失"))
        })?;
        let attachments = collect_attachments(&new_dir)?;
        let snapshot = snapshot_item(&item)?;
        let new_body = ChangeBody::Create {
            item: snapshot,
            attachments,
        };
        store.delete_pending(&old_id)?;
        store.put_pending(&new_item_id, &crate::sync::state::PendingChange {
            stamp: pending.stamp,
            device_version: pending.device_version,
            body: new_body,
        })?;
        store.set_meta(&format!("merge_import:{new_item_id}"), "1")?;
        // 清理旧标记与脏记录（旧 ID 不再存在）。
        let _ = store.delete_meta(&format!("merge_import:{old_id}"));
        store.clear_blocked(&old_id)?;
        store.clear_dirty(&old_id)?;
    }
    ff.merge_rescan()?;
    Ok(remote_changed)
}

#[cfg(not(target_family = "wasm"))]
fn scan_library_item(ff: &Fullfold, item_id: &str) -> Result<ItemJson> {
    let located = ff.locate(item_id)?;
    read_item_json(&located.dir)
}

#[cfg(target_family = "wasm")]
pub(crate) fn guard_merge_upload_collisions(
    _ff: &Fullfold,
    _storage: &dyn SyncStorage,
) -> Result<bool> {
    Ok(false)
}

// 保留给未来只读预览文案使用的错误分类辅助（避免与 API 分类漂移）。
#[allow(dead_code)]
fn _kind_hint(error: &CoreError) -> CloudSyncErrorKind {
    crate::api::classify_cloud_sync_error(error)
}

/// 丢弃尚未完成/已取消的合并预览本地暂存图库；只清理带本模块计划标记的目录。
pub fn discard_merge_staging(dest_root: &Path) -> Result<()> {
    let plan_path = crate::meta_dir(dest_root).join(PLAN_KEY);
    if !plan_path.is_file() {
        return Err(CoreError::NotFound(
            "未找到合并预览暂存目录，无需清理".to_string(),
        ));
    }
    let bytes = fs::read(&plan_path)?;
    let stored: StoredPlan = serde_json::from_slice(&bytes)
        .map_err(|error| CoreError::Corrupt(format!("合并计划损坏：{error}")))?;
    cleanup_created_dest(dest_root, stored.dest_created);
    if dest_root.exists() && !stored.dest_created {
        // 目录本来就是空的，已清掉内部暂存文件，保留空目录。
    }
    Ok(())
}
