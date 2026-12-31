//! 合并图库上传守卫：远端窗口期出现同 ID 新内容/清空时，把本机待上传导入条目另存新 ID。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::api::{Backend, CoreError, Result};
use crate::backend::Fullfold;
use crate::model::{canonical_dir, read_item_json, write_item_json};
use crate::sync::open_existing_store as open_store;
use crate::sync::protocol::{
    ChangeBody, DeviceProgress, RemoteBatch, RemoteLibrary, SYNC_PROTOCOL, validate_batch,
    validate_device_progress, validate_remote_library,
};
use crate::sync::state::{PendingChange, collect_attachments, snapshot_item};
use crate::sync::storage::SyncStorage;

use super::merge_common::{READY_KEY, meta_file};
use super::merge_snapshot::scan_library;

/// 合并图库当前是否来自本次合并（ready marker 存在）且已启用同步。
pub(crate) fn merge_upload_active(ff: &Fullfold) -> bool {
    meta_file(ff, READY_KEY).is_file() && crate::sync::enabled(ff)
}

fn allocate_new_item_id(
    used: &mut BTreeSet<String>,
    root: &Path,
    item: &mut crate::model::ItemJson,
) -> Result<PathBuf> {
    for _ in 0..1024 {
        let candidate = crate::util::new_id("cap");
        if !used.insert(candidate.clone()) {
            continue;
        }
        item.id = candidate;
        let dir = canonical_dir(root, item)?;
        if !dir.exists() {
            return Ok(dir);
        }
    }
    Err(CoreError::Corrupt(
        "无法为合并导入条目分配新的空闲 ID".to_string(),
    ))
}

/// 在合并上传前检查远端新出现的同 ID 变更，并给本机待发导入条目另存新 ID。
/// 返回是否检测到远端新批次（调用方随后应拉取收敛）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn guard_merge_upload_collisions(
    ff: &Fullfold,
    storage: &dyn SyncStorage,
) -> Result<bool> {
    if !crate::sync::enabled(ff) || !meta_file(ff, READY_KEY).is_file() {
        return Ok(false);
    }
    let library_id = ff.info().id;
    let store = open_store(ff, &library_id)?;
    let protocol = store.protocol();
    if protocol != SYNC_PROTOCOL {
        return Err(CoreError::Unsupported(
            "同步协议版本与合并图库不一致".to_string(),
        ));
    }
    // 收集本机当前待发且标记为合并导入的 Create 条目（含被隔离项）。
    let mut imported_pending: BTreeMap<String, PendingChange> = BTreeMap::new();
    for item_id in store.pending_item_ids()? {
        if store
            .get_meta(&format!("merge_import:{item_id}"))?
            .is_none()
        {
            continue;
        }
        let Some(pending) = store.get_pending(&item_id)? else {
            continue;
        };
        if matches!(pending.body, ChangeBody::Create { .. }) {
            imported_pending.insert(item_id, pending);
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
    validate_remote_library(&header, &library_id, protocol)?;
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
        let progress_bytes = storage
            .get(&key)?
            .ok_or_else(|| CoreError::Corrupt(format!("远端设备进度缺失：{key}")))?;
        let progress: DeviceProgress = serde_json::from_slice(&progress_bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端设备进度损坏：{error}")))?;
        validate_device_progress(&progress, device, &library_id, protocol)?;
        let cursor = cursors.get(device).copied().unwrap_or(0);
        if progress.latest_seq <= cursor {
            continue;
        }
        remote_changed = true;
        for seq in cursor.saturating_add(1)..=progress.latest_seq {
            let batch_key = format!("batches/{device}/{seq}.json");
            let batch_bytes = storage
                .get(&batch_key)?
                .ok_or_else(|| CoreError::Corrupt(format!("远端缺失批次：{batch_key}")))?;
            let batch: RemoteBatch = serde_json::from_slice(&batch_bytes)
                .map_err(|error| CoreError::Corrupt(format!("批次解析失败：{error}")))?;
            validate_batch(&batch, device, seq, &library_id, protocol)?;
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
    // 为每个碰撞条目另存新 ID：移动本地条目目录、更新 item.json，并在单个事务中改挂待发 Create。
    let empty = BTreeSet::new();
    let snapshot = scan_library(ff, Some(&empty))?;
    let mut used: BTreeSet<String> = snapshot
        .active
        .iter()
        .map(|active| active.item.id.clone())
        .chain(snapshot.trashed.keys().cloned())
        .collect();
    for old_id in colliding {
        let Some(current) = store.get_pending(&old_id)? else {
            return Err(CoreError::Corrupt(format!(
                "合并导入条目 {old_id} 的待发记录丢失"
            )));
        };
        if !matches!(current.body, ChangeBody::Create { .. }) {
            return Err(CoreError::Unsupported(format!(
                "合并条目 {old_id} 已不是新建待发状态，无法在云端同 ID 变化后安全重编号，已停止上传"
            )));
        }
        let located = ff.locate(&old_id)?;
        let old_dir = located.dir.clone();
        let old_bytes = fs::read(old_dir.join("item.json"))?;
        let mut item = read_item_json(&old_dir)?;
        let new_dir = allocate_new_item_id(&mut used, ff.root(), &mut item)?;
        let outcome = (|| -> Result<()> {
            if let Some(parent) = new_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&old_dir, &new_dir)?;
            write_item_json(&new_dir, &item)?;
            let attachments = collect_attachments(&new_dir)?;
            let snapshot = snapshot_item(&item)?;
            let new_pending = PendingChange {
                stamp: current.stamp.clone(),
                device_version: current.device_version,
                body: ChangeBody::Create {
                    item: snapshot,
                    attachments,
                },
            };
            store.rekey_merge_import(&old_id, &item.id, &new_pending)?;
            Ok(())
        })();
        if let Err(error) = outcome {
            // 恢复本地目录与 item.json，保持旧待发仍可继续或被明确处理。
            if new_dir.exists() && !old_dir.exists() {
                let _ = fs::write(new_dir.join("item.json"), &old_bytes);
                let _ = fs::rename(&new_dir, &old_dir);
            }
            return Err(error);
        }
    }
    ff.merge_rescan()?;
    Ok(remote_changed)
}

#[cfg(target_family = "wasm")]
pub(crate) fn guard_merge_upload_collisions(
    _ff: &Fullfold,
    _storage: &dyn SyncStorage,
) -> Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Backend;
    use crate::sync::LocalDirStorage;

    #[test]
    fn merge_upload_guard_requires_ready_marker_and_leaves_ordinary_library_untouched() {
        let root = tempfile::tempdir().unwrap();
        let lib = Fullfold::open(root.path().join("lib")).unwrap();
        lib.sync_enable().unwrap();
        lib.create_folder("普通文件夹", None).unwrap();
        let before = lib.cloud_sync_pending_items(10).unwrap();
        assert_eq!(before.total, 1);
        let ids_before: Vec<_> = before.entries.iter().map(|entry| entry.item_id.clone()).collect();
        let storage = LocalDirStorage::new(root.path().join("remote"));

        // 没有 merge/ready.json 的普通库不属于合并上传，不进入合并碰撞重编号。
        assert!(!merge_upload_active(&lib));
        assert!(!guard_merge_upload_collisions(&lib, &storage).unwrap());
        assert!(!root.path().join("lib").join(".fullfold/merge/ready.json").exists());
        assert!(!root.path().join("remote").exists());

        let after = lib.cloud_sync_pending_items(10).unwrap();
        assert_eq!(after.total, 1);
        let ids_after: Vec<_> = after.entries.iter().map(|entry| entry.item_id.clone()).collect();
        assert_eq!(ids_after, ids_before);
        assert!(lib
            .folders()
            .unwrap()
            .iter()
            .any(|folder| folder.name == "普通文件夹"));
    }
}
