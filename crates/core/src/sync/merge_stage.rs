//! 合并预览（只读下载云端与生成本地暂存库）与暂存清理/回滚。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::api::{
    Backend, CloudSyncMergePreview, CloudSyncMergeProgress, CoreError, Result,
};
use crate::backend::{CanceledStorage, Fullfold};
use crate::model::read_library;
use crate::sync::storage::SyncStorage;
use crate::util::atomic_write_json;

use super::merge_common::{
    CLOUD_LIBRARY_BACKUP_KEY, CLOUD_STATE_BACKUP_KEY, IN_PROGRESS_KEY, JOURNAL_KEY, PLAN_KEY,
    PLAN_VERSION, StoredPlan, cleanup_created_dest, ensure_cancel, meta_file, read_plan,
    safe_join, validate_preview_dest_empty, validate_roots_disjoint,
};
use super::merge_plan::build_merge_plan;
use super::merge_snapshot::{scan_library, snapshot_fingerprint};
use crate::sync::open_existing_store as open_store;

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
    expected_library_id: Option<&str>,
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
    // 先只读校验原图库；缺失/损坏附件、索引扫描失败或源图库结构损坏都必须在预览阶段阻止。
    let mut source_snapshot = scan_library(source, None)?;
    let source_ids: BTreeSet<String> = source_snapshot
        .active
        .iter()
        .map(|item| item.item.id.clone())
        .collect();
    source_snapshot.fingerprint = snapshot_fingerprint(&source_snapshot)?;
    ensure_cancel(cancel)?;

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
            .and_then(|name| name.to_str())
            .unwrap_or("合并图库")
            .to_string()
    } else {
        dest_name.trim().to_string()
    };
    let result = (|| -> Result<CloudSyncMergePreview> {
        let dest = Fullfold::open_named(dest_root, Some(&dest_name))?;
        // 只读加入云端图库：先按确认的图库 ID 校验远端库头，再 adopt 身份并建立同步状态。
        dest.sync_join_expected(&guarded, expected_library_id)?;
        progress(CloudSyncMergeProgress::DownloadingCloud {
            batches: 0,
            changes: 0,
        });
        pull_all_cloud(&dest, &guarded, cancel, progress)?;
        ensure_cancel(cancel)?;
        progress(CloudSyncMergeProgress::ReadingLocal);
        ensure_cancel(cancel)?;
        let library_id = dest.info().id;
        let mut dest_snapshot = scan_library(&dest, Some(&source_ids))?;
        let store = open_store(&dest, &library_id)?;
        dest_snapshot.purged_ids = store.locally_purged_ids()?;
        dest_snapshot.fingerprint = snapshot_fingerprint(&dest_snapshot)?;
        ensure_cancel(cancel)?;
        let plan = build_merge_plan(&source_snapshot, &dest_snapshot, false)?;
        if plan.preview.cloud_library_id != library_id {
            return Err(CoreError::Corrupt(
                "合并预览的云端图库身份不一致".to_string(),
            ));
        }
        ensure_cancel(cancel)?;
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

/// 回滚一次未完成的合并导入：恢复云端克隆图库与同步状态，清理本次导入目录/索引。
/// 调用前不得持有该目录的 Fullfold/SQLite 打开句柄。
pub(crate) fn rollback_in_progress_files(dest_root: &Path) -> Result<()> {
    let meta = crate::meta_dir(dest_root);
    let backup_lib = meta.join(CLOUD_LIBRARY_BACKUP_KEY);
    let backup_state = meta.join(CLOUD_STATE_BACKUP_KEY);
    if !backup_lib.is_file() || !backup_state.is_file() {
        return Err(CoreError::Corrupt(
            "合并回滚备份缺失，无法恢复合并暂存库".to_string(),
        ));
    }
    fs::copy(&backup_lib, meta.join("library.json"))?;
    let state_path = meta.join("sync").join("state.db");
    if let Some(parent) = state_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(&backup_state, &state_path)?;
    let _ = fs::remove_file(state_path.with_extension("db-wal"));
    let _ = fs::remove_file(state_path.with_extension("db-shm"));
    let journal = meta.join(JOURNAL_KEY);
    if let Ok(text) = fs::read_to_string(&journal) {
        for line in text.lines() {
            let rel = line.trim();
            if rel.is_empty() {
                continue;
            }
            let Ok(target) = safe_join(dest_root, rel) else {
                continue;
            };
            if target.is_dir() {
                let _ = fs::remove_dir_all(&target);
            } else if target.is_file() {
                let _ = fs::remove_file(&target);
            }
        }
    }
    for key in [
        IN_PROGRESS_KEY,
        JOURNAL_KEY,
        CLOUD_LIBRARY_BACKUP_KEY,
        CLOUD_STATE_BACKUP_KEY,
    ] {
        let _ = fs::remove_file(meta.join(key));
    }
    let index = meta.join("index.db");
    let _ = fs::remove_file(&index);
    let _ = fs::remove_file(index.with_extension("db-wal"));
    let _ = fs::remove_file(index.with_extension("db-shm"));
    Ok(())
}

/// 丢弃尚未采用/已取消的合并暂存图库；只清理带匹配 merge marker 的目录。
pub fn discard_merge_staging(dest_root: &Path) -> Result<()> {
    let stored = match read_plan(dest_root)? {
        Some(stored) => stored,
        None => {
            return Err(CoreError::NotFound(
                "未找到合并预览暂存目录，无需清理".to_string(),
            ));
        }
    };
    // 校验暂存库身份仍与计划记录一致，避免误删被替换/挪用的其他图库。
    let library = read_library(&metadata_library_path_from_root(dest_root))
        .map_err(|_| CoreError::Corrupt("目录不是对应的合并暂存图库，已拒绝清理".to_string()))?;
    if library.id != stored.cloud_library_id {
        return Err(CoreError::Corrupt(
            "目录不是对应的合并暂存图库，已拒绝清理".to_string(),
        ));
    }
    cleanup_created_dest(dest_root, stored.dest_created);
    Ok(())
}

fn metadata_library_path_from_root(dest_root: &Path) -> std::path::PathBuf {
    crate::meta_dir(dest_root).join("library.json")
}
