//! 合并本地导入：备份/日志/回滚、条目与附件同版复制、ready 结果落盘。

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::api::{
    Backend, CloudSyncMergeResult, CloudSyncMergeProgress, CoreError, Result,
};
use crate::backend::Fullfold;
use crate::model::{canonical_dir, write_item_json};
use crate::staging::StagedItem;
use crate::sync::open_existing_store as open_store;
use crate::sync::record_created;
use crate::util::atomic_write;
use crate::util::atomic_write_json;
use crate::util::normalize_tags;

use super::merge_common::{
    CLOUD_LIBRARY_BACKUP_KEY, CLOUD_STATE_BACKUP_KEY, IN_PROGRESS_KEY, JOURNAL_KEY, PLAN_VERSION,
    READY_KEY, StoredPlan, StoredReady, cleanup_created_dest, ensure_cancel, item_dir_rel,
    meta_file, read_plan, read_ready, safe_join, sha256_hex, validate_roots_disjoint,
};
use super::merge_plan::{Action, MergePlan, build_merge_plan};
use super::merge_snapshot::{ActiveItem, metadata_library_path, scan_library, snapshot_fingerprint};
use super::merge_stage::rollback_in_progress_files;

fn prepare_item(
    active: &ActiveItem,
    plan: &MergePlan,
    target_id: &str,
) -> Result<crate::model::ItemJson> {
    let mut item = active.item.clone();
    item.id = target_id.to_string();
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
    Ok(item)
}

fn allocate_item_id(used: &mut BTreeSet<String>) -> String {
    let mut candidate = crate::util::new_id("cap");
    while used.contains(&candidate) {
        candidate = crate::util::new_id("cap");
    }
    used.insert(candidate.clone());
    candidate
}

fn apply_plan(
    source: &Fullfold,
    dest_root: &Path,
    stored: &StoredPlan,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(CloudSyncMergeProgress),
) -> Result<CloudSyncMergeResult> {
    let dest = Fullfold::open_named(dest_root, Some(&stored.dest_name))?;
    let library_id = dest.info().id;
    if library_id != stored.cloud_library_id {
        return Err(CoreError::Corrupt(
            "合并图库身份与预览不一致，请重新预览".to_string(),
        ));
    }
    let mut source_snapshot = scan_library(source, None)?;
    source_snapshot.fingerprint = snapshot_fingerprint(&source_snapshot)?;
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
    let mut dest_snapshot = scan_library(&dest, Some(&source_ids))?;
    let store = open_store(&dest, &library_id)?;
    dest_snapshot.purged_ids = store.locally_purged_ids()?;
    dest_snapshot.fingerprint = snapshot_fingerprint(&dest_snapshot)?;
    if dest_snapshot.fingerprint != stored.cloud_fingerprint {
        return Err(CoreError::Unsupported(
            "云端图库在预览后发生变化，请重新预览合并".to_string(),
        ));
    }
    let plan = build_merge_plan(&source_snapshot, &dest_snapshot, true)?;
    if plan.preview != stored.preview {
        return Err(CoreError::Corrupt(
            "合并计划与预览计数不一致，请重新预览".to_string(),
        ));
    }

    // 备份云端克隆库的 library.json 与同步状态，供导入失败/崩溃时回滚。
    let backup_lib = meta_file(&dest, CLOUD_LIBRARY_BACKUP_KEY);
    let backup_state = meta_file(&dest, CLOUD_STATE_BACKUP_KEY);
    if let Some(parent) = backup_lib.parent() {
        fs::create_dir_all(parent)?;
    }
    store.checkpoint()?;
    fs::copy(metadata_library_path(&dest), &backup_lib)?;
    let state_path = dest.meta_path().join("sync").join("state.db");
    fs::copy(&state_path, &backup_state)?;
    let journal = meta_file(&dest, JOURNAL_KEY);
    fs::write(&journal, b"")?;
    fs::write(meta_file(&dest, IN_PROGRESS_KEY), b"in-progress")?;
    ensure_cancel(cancel)?;

    // 1) 配置文件（文件夹/标签/样式）先落盘，并记录图库级待发变更。
    if plan.library_changed {
        let mut merged_folders = dest_snapshot.library.folders.clone();
        merged_folders.extend(plan.folder_plan.new_folders.clone());
        dest.merge_apply_library_config(
            merged_folders,
            plan.merged_clip_tags.clone(),
            plan.merged_gallery_tags.clone(),
            plan.merged_tag_styles.clone(),
        )?;
    }

    // 2) 导入条目：每条完整正文+附件同版复制，保留 B 版本；冲突/清空/回收站同 ID 另存新 ID。
    let mut used_ids: BTreeSet<String> = dest_snapshot
        .active
        .iter()
        .map(|item| item.item.id.clone())
        .chain(dest_snapshot.trashed.keys().cloned())
        .chain(dest_snapshot.purged_ids.iter().cloned())
        .chain(source_snapshot.active.iter().map(|item| item.item.id.clone()))
        .chain(source_snapshot.trashed.keys().cloned())
        .collect();
    let uploads: Vec<(usize, Action)> = plan
        .actions
        .iter()
        .filter_map(|item| match item.action {
            Action::DirectNew | Action::ConflictRekey | Action::PurgedRekey => {
                item.source_active_index.map(|index| (index, item.action))
            }
            Action::SkipIdentical => None,
        })
        .collect();
    let total = uploads.len();
    if total != plan.preview.upload_items {
        return Err(CoreError::Corrupt(
            "合并导入条目数与预览计划不一致".to_string(),
        ));
    }
    let mut imported = 0usize;
    for (source_index, action) in uploads {
        ensure_cancel(cancel)?;
        let active = source_snapshot
            .active
            .get(source_index)
            .ok_or_else(|| CoreError::Corrupt("合并计划引用了不存在的原图库条目".to_string()))?;
        let target_id = match action {
            Action::DirectNew => active.item.id.clone(),
            Action::ConflictRekey | Action::PurgedRekey => allocate_item_id(&mut used_ids),
            Action::SkipIdentical => continue,
        };
        let item = prepare_item(active, &plan, &target_id)?;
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
        let rel_target = item_dir_rel(dest.root(), &target)?;
        {
            let mut file = OpenOptions::new().create(true).append(true).open(&journal)?;
            writeln!(file, "{rel_target}")?;
            file.flush()?;
        }
        staged.publish(&target)?;
        record_created(&dest, &target)?;
        let store = open_store(&dest, &library_id)?;
        store.set_meta(&format!("merge_import:{target_id}"), "1")?;
        imported += 1;
        progress(CloudSyncMergeProgress::Importing {
            done: imported,
            total,
        });
    }
    if imported != plan.preview.upload_items {
        return Err(CoreError::Corrupt(
            "合并导入未完成全部计划条目".to_string(),
        ));
    }
    ensure_cancel(cancel)?;
    dest.merge_rescan()?;
    ensure_cancel(cancel)?;
    let result = CloudSyncMergeResult {
        preview: plan.preview.clone(),
        merge_library_id: library_id,
        merge_library_name: stored.dest_name.clone(),
        imported_items: imported,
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
    atomic_write_json(&meta_file(&dest, READY_KEY), &ready)?;
    // 完成标记落盘后再移除进行中/日志；保留云端导入前的 library/state 快照与 ready。
    for key in [IN_PROGRESS_KEY, JOURNAL_KEY] {
        let _ = fs::remove_file(meta_file(&dest, key));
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
    validate_roots_disjoint(source.root(), dest_root)?;
    if !dest_root.is_dir() {
        return Err(CoreError::NotFound(
            "合并图库尚未准备，请先完成合并预览".to_string(),
        ));
    }
    let Some(stored) = read_plan(dest_root)? else {
        return Err(CoreError::NotFound(
            "未找到合并预览计划，请重新开始合并".to_string(),
        ));
    };
    if stored.source_library_id != source.info().id {
        return Err(CoreError::Unsupported(
            "合并计划的来源图库与当前图库不一致，请重新预览".to_string(),
        ));
    }
    if read_ready(dest_root)?.is_some() {
        return Err(CoreError::Unsupported(
            "合并图库已完成准备，不能重复导入；请直接选择同步方式或重新开始合并".to_string(),
        ));
    }
    if ensure_cancel(cancel).is_err() {
        cleanup_created_dest(dest_root, stored.dest_created);
        return Err(CoreError::Canceled);
    }
    if crate::meta_dir(dest_root).join(IN_PROGRESS_KEY).is_file() {
        // 上次进程在导入中途崩溃：先回滚本次创建的目录/索引与配置，再继续同一合并。
        rollback_in_progress_files(dest_root)?;
    }
    let result = apply_plan(source, dest_root, &stored, cancel, progress);
    match result {
        Ok(result) => Ok(result),
        Err(error) => {
            if crate::meta_dir(dest_root).join(IN_PROGRESS_KEY).is_file() {
                let _ = rollback_in_progress_files(dest_root);
            }
            if read_ready(dest_root).ok().flatten().is_none() {
                cleanup_created_dest(dest_root, stored.dest_created);
            }
            Err(error)
        }
    }
}
