//! 合并计划：同 ID/历史 Purge 判定、文件夹路径映射、标签并集与上传预算估算。

use std::collections::{BTreeMap, BTreeSet};

use crate::api::{
    CloudSyncMergePreview, CoreError, FolderId, ItemKind, Result, ScopeFilter,
};
use crate::icon_style::{merge_tag_styles, TagStyleRecord};
use crate::model::{FolderRecord, LibraryJson};
use crate::sync::protocol::{
    MAX_ATTACHMENT_BYTES_PER_BATCH, MAX_ATTACHMENTS_PER_BATCH,
    MAX_ATTACHMENTS_PER_ITEM, MAX_CHANGES_PER_BATCH,
};
use crate::util::{new_id, normalize_tags};

use super::merge_snapshot::{ActiveItem, LibrarySnapshot, sync_equiv};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    DirectNew,
    ConflictRekey,
    PurgedRekey,
    SkipIdentical,
}

#[derive(Debug, Clone)]
pub(crate) struct ItemPlan {
    pub action: Action,
    pub source_active_index: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FolderPlan {
    pub map: BTreeMap<FolderId, FolderId>,
    pub new_folders: Vec<FolderRecord>,
    pub reused: usize,
    pub created: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct MergePlan {
    pub actions: Vec<ItemPlan>,
    pub preview: CloudSyncMergePreview,
    pub folder_plan: FolderPlan,
    pub merged_clip_tags: Vec<String>,
    pub merged_gallery_tags: Vec<String>,
    pub merged_tag_styles: BTreeMap<String, TagStyleRecord>,
    pub library_changed: bool,
}

fn corrupt(message: &str) -> CoreError {
    CoreError::Corrupt(message.to_string())
}

fn scope_key(scope: ScopeFilter) -> &'static str {
    match scope {
        ScopeFilter::Gallery => "gallery",
        ScopeFilter::Clips => "clips",
    }
}

fn validate_folder_names(library: &LibraryJson, label: &str) -> Result<()> {
    let mut seen_ids = BTreeSet::new();
    for folder in library.folders.iter().filter(|f| f.deleted_at.is_none()) {
        if !seen_ids.insert(folder.id.clone()) {
            return Err(CoreError::Corrupt(format!(
                "{label}存在重复文件夹 ID：{}",
                folder.id
            )));
        }
        if folder.name.trim().is_empty() {
            return Err(CoreError::Corrupt(format!(
                "{label}文件夹 {} 名称为空，请先修复",
                folder.id
            )));
        }
    }
    Ok(())
}

/// 返回（作用域 + 完整父路径名的稳定键，深度）。深度按真实父链计算，避免名称含逗号影响排序。
fn folder_path_key(
    folder: &FolderRecord,
    by_id: &BTreeMap<String, &FolderRecord>,
) -> Result<(String, usize)> {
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
    let depth = names.len();
    names.reverse();
    let port = (scope_key(folder.scope), names);
    let key = serde_json::to_string(&port)
        .map_err(|error| CoreError::Corrupt(format!("文件夹路径序列化失败：{error}")))?;
    Ok((key, depth))
}

fn plan_folders(
    a_lib: &LibraryJson,
    b_lib: &LibraryJson,
    allocate: bool,
) -> Result<FolderPlan> {
    validate_folder_names(a_lib, "云端目标图库")?;
    validate_folder_names(b_lib, "原图库")?;
    let a_active: Vec<&FolderRecord> = a_lib
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .collect();
    let a_by_id: BTreeMap<String, &FolderRecord> =
        a_active.iter().map(|f| (f.id.clone(), *f)).collect();
    let mut a_paths: BTreeMap<String, String> = BTreeMap::new();
    for folder in &a_active {
        let (key, _) = folder_path_key(folder, &a_by_id)?;
        a_paths.entry(key).or_insert_with(|| folder.id.clone());
    }

    let b_active: Vec<&FolderRecord> = b_lib
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .collect();
    let b_by_id: BTreeMap<String, &FolderRecord> =
        b_active.iter().map(|f| (f.id.clone(), *f)).collect();
    let mut b_with_key: Vec<(String, usize, &FolderRecord)> = Vec::new();
    for folder in &b_active {
        let (key, depth) = folder_path_key(folder, &b_by_id)?;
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
    Ok(normalize_tags(combined))
}

/// 预计上传字节、批次数与需要隔离的超单批预算条目数。
///
/// 预算全程使用 `protocol.rs` 的 `MAX_*` 常量；被隔离条目不会形成批次，
/// 因此不计入预计批次数（其余正常条目仍按 1000 条 / 2048 去重附件 / 256 MiB 组批）。
pub(crate) fn estimate_batches(
    items: &[&ActiveItem],
    library_changed: bool,
) -> (u64, usize, usize) {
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
        let mut item_shas: BTreeSet<String> = BTreeSet::new();
        let mut item_bytes = 0u64;
        for attachment in &active.attachments {
            if item_shas.insert(attachment.sha256.clone()) {
                item_bytes = item_bytes.saturating_add(attachment.bytes);
            }
        }
        let single_oversized = active.attachments.len() > MAX_ATTACHMENTS_PER_ITEM
            || item_shas.len() > MAX_ATTACHMENTS_PER_BATCH
            || item_bytes > MAX_ATTACHMENT_BYTES_PER_BATCH;
        if single_oversized {
            oversized_items += 1;
            continue;
        }
        let new_shas: Vec<&String> = item_shas
            .iter()
            .filter(|sha| !batch_attachments.contains(*sha))
            .collect();
        let new_count = new_shas.len();
        let new_bytes = new_shas
            .iter()
            .filter_map(|sha| active.attachments.iter().find(|a| &a.sha256 == *sha))
            .map(|attachment| attachment.bytes)
            .sum::<u64>();
        let fits = batch_changes + 1 <= MAX_CHANGES_PER_BATCH
            && batch_attachments.len() + new_count <= MAX_ATTACHMENTS_PER_BATCH
            && batch_bytes.saturating_add(new_bytes) <= MAX_ATTACHMENT_BYTES_PER_BATCH;
        if !fits && batch_changes > 0 {
            batches += 1;
            batch_changes = 0;
            batch_attachments.clear();
            batch_bytes = 0;
        }
        batch_changes += 1;
        batch_attachments.extend(item_shas);
        batch_bytes = batch_bytes.saturating_add(new_bytes);
    }
    if library_changed {
        if batch_changes >= MAX_CHANGES_PER_BATCH {
            batches += 1;
            batch_changes = 0;
        }
        batch_changes += 1;
    }
    if batch_changes > 0 {
        batches += 1;
    }
    (upload_bytes, batches, oversized_items)
}

fn duplicate_keys(item: &crate::model::ItemJson) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(url) = item
        .source_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let kind = match item.kind {
            ItemKind::Article => "article",
            ItemKind::Image => "image",
            ItemKind::Video => "video",
        };
        keys.push(format!("url:{kind}:{url}"));
    }
    if item.kind == ItemKind::Image {
        let sha = item.sha256.trim();
        if !sha.is_empty() {
            keys.push(format!("sha:{sha}"));
        }
    }
    if let Some(url) = item
        .media_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        keys.push(format!("media:{url}"));
    }
    keys
}

fn duplicate_group_count(a_active: &[ActiveItem], b_active: &[ActiveItem]) -> usize {
    // 并查集把同一内容的所有键/条目连接成组，避免同 URL+同 SHA 被重复计为多组。
    let mut ids: Vec<(bool, String)> = Vec::new();
    let mut index: BTreeMap<(bool, String), usize> = BTreeMap::new();
    let mut keys: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut add = |side: bool, item: &crate::model::ItemJson| {
        let key = (side, item.id.clone());
        let entry = *index.entry(key.clone()).or_insert_with(|| {
            ids.push(key);
            ids.len() - 1
        });
        for key_name in duplicate_keys(item) {
            keys.entry(key_name).or_default().push(entry);
        }
    };
    for active in a_active {
        add(false, &active.item);
    }
    for active in b_active {
        add(true, &active.item);
    }
    let mut parent: Vec<usize> = (0..ids.len()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for members in keys.values() {
        if members.len() < 2 {
            continue;
        }
        let first = find(&mut parent, members[0]);
        for member in &members[1..] {
            let root = find(&mut parent, *member);
            if root != first {
                parent[root] = first;
            }
        }
    }
    let mut groups: BTreeMap<usize, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for (idx, (side, id)) in ids.iter().enumerate() {
        let root = find(&mut parent, idx);
        let entry = groups.entry(root).or_default();
        if *side {
            entry.1.insert(id.clone());
        } else {
            entry.0.insert(id.clone());
        }
    }
    groups
        .values()
        .filter(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && a.iter().any(|aid| b.iter().any(|bid| aid != bid))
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

pub(crate) fn build_merge_plan(
    source: &LibrarySnapshot,
    dest: &LibrarySnapshot,
    allocate_folders: bool,
) -> Result<MergePlan> {
    validate_source_folders_for_items(source)?;
    let folder_plan = plan_folders(&dest.library, &source.library, allocate_folders)?;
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
            // 文件夹按路径/范围映射后再比较，避免同一路径因本机文件夹 ID 不同而误判为分叉。
            let mut mapped_item = active.item.clone();
            mapped_item.folders = active
                .item
                .folders
                .iter()
                .map(|folder| {
                    folder_plan.map.get(folder).cloned().ok_or_else(|| {
                        CoreError::Corrupt(format!(
                            "条目 {} 的文件夹 {} 未映射",
                            active.item.id, folder
                        ))
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            mapped_item.folders.sort();
            mapped_item.folders.dedup();
            let a_equiv = sync_equiv(&existing.item, a_att)?;
            let b_equiv = sync_equiv(&mapped_item, &active.attachments)?;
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
        } else if dest.trashed.contains_key(&active.item.id) {
            // 云端回收站同 ID 原条目不动，本机活跃版本另存新 ID。
            same_id_conflict_rekey += 1;
            upload_indices.push(index);
            actions.push(ItemPlan {
                action: Action::ConflictRekey,
                source_active_index: Some(index),
            });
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
    let library_changed = folder_plan.created > 0 || tags_added > 0 || tag_styles_changed > 0;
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
