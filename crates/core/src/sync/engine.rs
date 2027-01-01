//! 同步引擎：显式启用、按设备批次推送、按设备进度拉取、依赖延后与冲突合并。

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::api::{Backend, CloudSyncPushPhase, CoreError, Result};
use crate::backend::{Fullfold, Located, WriteTxn};
use crate::model::{
    ItemJson, MAX_ITEM_SCHEMA_VERSION, canonical_dir, read_item_json, write_item_json,
};
use crate::staging::StagedItem;
use crate::sync::hooks::recover_dirty;
use crate::sync::install::{open_existing_store, resolve_install_id};
use crate::sync::merge::merge_synced_conflict;
use crate::sync::purged;
use crate::sync::push_progress::PushObserver;
use crate::sync::protocol::{
    AttachmentBudget, AttachmentBudgetAcc, AttachmentRef, ChangeBase, ChangeBody, ChangeFields,
    DeviceProgress, FieldChange, LIBRARY_ITEM_ID, LibraryConfig, MAX_CHANGES_PER_BATCH,
    PURGE_ITEM_ID, RemoteBatch, RemoteLibrary, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST,
    SYNCED_FIELDS, SyncChange, TitleValue,
    merge_deleted_conflict, merge_tags_conflict, merge_title_values, protocol_supported,
    validate_attachment_path, validate_batch, validate_device_id, validate_device_progress,
    validate_remote_library, validate_sha256,
};
use crate::sync::state::{
    BaselineItem, LIBRARY_CONFIG_BASE, PendingChange, PurgedRecoveryHead, SyncStore, apply_synced_field,
    canonical_synced_field, collect_attachments, merge_baseline_attachments,
    pending_update_against_baseline,
    recompute_pending, recompute_pending_after_remote, snapshot_item, synced_field_value,
};
use crate::sync::storage::{BoundedObject, ConditionalPut, SyncStorage};
use crate::util::{atomic_write, hex_lower, new_id, normalize_tags};

const LIBRARY_KEY: &str = "library.json";
pub(super) const ATTACHMENTS_PREFIX: &str = "attachments/";
const BATCHES_PREFIX: &str = "batches/";
const DEVICES_PREFIX: &str = "devices/";
const PROGRESS_FILE: &str = "progress.json";

/// 同步状态快照（只读查询，不会修改图库或远端）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncStatus {
    /// 是否已显式启用同步。
    pub enabled: bool,
    /// 绑定的图库 ID。
    pub library_id: Option<String>,
    /// 本设备 ID。
    pub device_id: Option<String>,
    /// 待发变更条目数（仅 pending 表，含被隔离的超预算条目；inflight 由 `inflight_seq` 表示）。
    pub pending_changes: usize,
    /// 被隔离等待单独重试的超预算条目数。
    pub blocked_changes: usize,
    /// 进行中批次的序号（若有）。
    pub inflight_seq: Option<u64>,
    /// 下一个待分配批次序号。
    pub next_batch_seq: u64,
    /// 各远端设备已应用的批次游标。
    pub cursors: BTreeMap<String, u64>,
}

/// 推送结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushReport {
    /// 本次发布（或续传完成）的批次序号；没有待发变更时为 `None`。
    pub seq: Option<u64>,
    /// 本批包含的变更条数。
    pub changes: usize,
    /// 本批引用的去重附件数。
    pub attachments_total: usize,
    /// 本次调用实际写入远端的附件数（标题/标签编辑应为 0）。
    pub attachments_uploaded: usize,
    /// 是否续传了上次中断的批次。
    pub resumed: bool,
    /// 本次推送完成后是否仍有普通待发变更（需要继续调用 `sync_push`）；
    /// 被隔离的超预算条目不阻塞普通队列，单独计入 `blocked_changes`。
    pub has_more_pending: bool,
    /// 当前被隔离等待单独重试的超预算条目数。
    pub blocked_changes: usize,
}

/// 拉取结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullReport {
    /// 实际应用完成的批次数。
    pub batches: usize,
    /// 应用的变更条数。
    pub changes: usize,
    /// 新建到本机的条目数。
    pub items_created: usize,
    /// 更新到本机的条目数。
    pub items_updated: usize,
    /// 发生的同字段/删改冲突次数。
    pub conflicts: usize,
    /// 本轮预算结束后仍未拉取的远端批次数（下一次同步继续）。
    pub remaining_batches: usize,
    /// 仍等待补取原件的清空恢复任务数（下一次同步继续）。
    pub remaining_recovery: usize,
}

#[derive(Debug, Default)]
struct BatchApplyReport {
    changes: usize,
    items_created: usize,
    items_updated: usize,
    conflicts: usize,
}

#[derive(Debug)]
pub(super) enum AttachmentPreflightFailure {
    Missing,
    Invalid(String),
}

#[derive(Default)]
pub(super) struct PreflightAttachments {
    pub(super) bytes: BTreeMap<String, Vec<u8>>,
    pub(super) failed: BTreeMap<String, AttachmentPreflightFailure>,
    /// 属于本机已清空条目的增量附件因诊断余额不足延期，交由恢复待补续取。
    pub(super) deferred: BTreeSet<String>,
}

enum PreflightOutcome {
    Ready(PreflightAttachments),
    Paused,
}

impl PreflightAttachments {
    fn get_or_error(&self, attachment: &AttachmentRef) -> Result<&[u8]> {
        if let Some(bytes) = self.bytes.get(&attachment.sha256) {
            return Ok(bytes);
        }
        match self.failed.get(&attachment.sha256) {
            Some(AttachmentPreflightFailure::Missing) => Err(CoreError::Corrupt(format!(
                "远端缺失附件：{}",
                attachment.sha256
            ))),
            Some(AttachmentPreflightFailure::Invalid(path)) => Err(CoreError::Corrupt(format!(
                "远端附件损坏：{path}"
            ))),
            None => Err(CoreError::Corrupt(format!(
                "缺少已校验附件：{}",
                attachment.path
            ))),
        }
    }
}

struct DeferredBatch {
    device: String,
    seq: u64,
    batch: RemoteBatch,
    preflight: PreflightAttachments,
}

struct PreparedPush {
    library_id: String,
    device_id: String,
    seq: u64,
    batch: RemoteBatch,
    resumed: bool,
    attachments: Vec<AttachmentRef>,
    attachment_bytes: BTreeMap<String, Option<Vec<u8>>>,
}

impl Fullfold {
    /// 显式启用同步：只在本图库 `.fullfold/sync/` 写入设备状态，不改设置或其他图库。
    ///
    /// 首次启用会把图库中已有条目纳入待发创建；重复调用是幂等的，不重扫也不重传。
    pub fn sync_enable(&self) -> Result<SyncStatus> {
        self.sync_enable_for_library(None, SYNC_PROTOCOL)
    }

    /// 显式创建云端图库时，先条件发布 v2 库头，再启用本地同步。
    /// 即使当前图库为空，对端也可以用该库头加入。
    pub(crate) fn sync_enable_with_remote(
        &self,
        storage: &dyn SyncStorage,
        library_id: &str,
    ) -> Result<SyncStatus> {
        ensure_remote_library(storage, library_id, true, SYNC_PROTOCOL)?;
        self.sync_enable_for_library(Some(library_id), SYNC_PROTOCOL)
    }

    fn sync_enable_for_library(
        &self,
        expected_id: Option<&str>,
        protocol: u32,
    ) -> Result<SyncStatus> {
        if !protocol_supported(protocol) {
            return Err(CoreError::Unsupported(format!(
                "不支持的同步协议版本：{protocol}（本机仅支持 {SYNC_PROTOCOL}）"
            )));
        }
        let _guard = self.write_guard()?;
        let library_id = self.info().id;
        if expected_id.is_some_and(|expected| expected != library_id) {
            return Err(CoreError::Locked("创建期间图库身份发生变化，已中止启用同步".to_string()));
        }
        if SyncStore::exists(self.meta_path()) {
            let store = open_existing_store(self, &library_id)?;
            return store.status();
        }
        let initial = self.collect_initial_pending()?;
        let device_id = new_id("dev");
        let install_id = resolve_install_id(self, true)?;
        let store = SyncStore::create_initialized(
            self.meta_path(),
            &library_id,
            &device_id,
            &install_id,
            protocol,
            initial,
        )?;
        crate::sync::record_library_change(self)?;
        store.status()
    }

    /// 空图库加入已有远端图库：采用远端图库身份并建立本设备同步状态，不写远端。
    ///
    /// 非空图库、远端库头协议/身份非法时明确拒绝；已启用图库再次加入同一远端按幂等重连返回原状态。
    pub fn sync_join(&self, storage: &dyn SyncStorage) -> Result<SyncStatus> {
        self.sync_join_expected(storage, None)
    }

    /// 与 [`Fullfold::sync_join`] 相同；传入 `expected_library_id` 时在读取远端库头后、
    /// 采用远端身份或准备本机同步状态前校验，确认后被换库会明确拒绝。
    pub(crate) fn sync_join_expected(
        &self,
        storage: &dyn SyncStorage,
        expected_library_id: Option<&str>,
    ) -> Result<SyncStatus> {
        let verify_local_empty = || -> Result<String> {
            let scanned = crate::index::scan(self.root());
            if scanned.failed > 0 {
                return Err(CoreError::Corrupt(format!(
                    "加入前扫描发现 {} 个条目无法读取，已拒绝加入",
                    scanned.failed
                )));
            }
            let disk_library =
                crate::model::read_library(&self.meta_path().join("library.json"))?;
            let disk_config_empty = disk_library.folders.is_empty()
                && disk_library.clip_tags.is_empty()
                && disk_library.gallery_tags.is_empty()
                && disk_library.tag_styles.is_empty();
            if !scanned.items.is_empty()
                || !self.trash_snapshot()?.is_empty()
                || !self.library_config_is_empty()?
                || !disk_config_empty
            {
                return Err(CoreError::Unsupported(
                    "只有空图库可以加入已有远端图库".to_string(),
                ));
            }
            Ok(disk_library.id)
        };

        // 1) 本地预检：仅短持写锁，不等待远端。已启用图库再次加入按幂等重连处理。
        let initial_library_id = {
            let _guard = self.write_guard()?;
            if SyncStore::exists(self.meta_path()) {
                let library_id = self.info().id;
                let store = open_existing_store(self, &library_id)?;
                (None, store.status()?, store.protocol())
            } else {
                let disk_id = verify_local_empty()?;
                if self.info().id != disk_id {
                    return Err(CoreError::Locked(
                        "图库磁盘身份与已打开状态不一致，请重新打开图库".to_string(),
                    ));
                }
                (Some(disk_id), SyncStatus::default(), 0)
            }
        };
        let (initial_library_id, existing_status, existing_protocol) = initial_library_id;

        // 2) 只读库头 GET 在写锁外等待；期间本机剪藏/改名可正常完成。
        let header_bytes = storage
            .get(LIBRARY_KEY)?
            .ok_or_else(|| CoreError::NotFound("未找到云端图库（远端图库不存在），第一台请创建或检查目录/账号".to_string()))?;
        let header: RemoteLibrary = serde_json::from_slice(&header_bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
        if header.protocol > SYNC_PROTOCOL_LATEST {
            return Err(CoreError::Unsupported(format!(
                "远端协议版本过高：{}（本机支持 {}..={}）",
                header.protocol, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST
            )));
        }
        if !protocol_supported(header.protocol) {
            return Err(CoreError::Unsupported(format!(
                "不支持的远端协议版本：{}",
                header.protocol
            )));
        }
        crate::sync::protocol::validate_library_id(&header.library_id)?;
        if let Some(expected) = expected_library_id {
            crate::sync::protocol::validate_library_id(expected)?;
            if header.library_id != expected {
                return Err(CoreError::Unsupported(format!(
                    "云端图库已变化：确认的图库 ID 为 {expected}，远端实际为 {}，已拒绝继续",
                    header.library_id
                )));
            }
        }

        // 安装标识解析/创建失败时不得改写本地图库 ID。
        let install_id = resolve_install_id(self, true)?;
        let device_id = new_id("dev");

        if existing_protocol != 0 {
            // 已启用图库：读到远端库头后核对同一图库身份与协议版本，再幂等返回原状态。
            validate_remote_library(&header, &self.info().id, existing_protocol)?;
            return Ok(existing_status);
        }
        let Some(initial_library_id) = initial_library_id else {
            return Err(CoreError::Unsupported(
                "本图库已启用同步，不能重复加入".to_string(),
            ));
        };

        // 3) 真正修改前重新持写锁核对：仍未启用、仍为空、身份未变化。
        let guard = self.write_guard()?;
        if SyncStore::exists(self.meta_path()) {
            return Err(CoreError::Unsupported(
                "本图库已启用同步，不能重复加入".to_string(),
            ));
        }
        let disk_id = verify_local_empty()?;
        if disk_id != initial_library_id || self.info().id != initial_library_id {
            return Err(CoreError::Corrupt(
                "加入期间图库身份发生变化，已中止加入".to_string(),
            ));
        }
        self.adopt_sync_library_id(&guard, &header.library_id)?;
        let store = SyncStore::create_initialized(
            self.meta_path(),
            &header.library_id,
            &device_id,
            &install_id,
            header.protocol,
            Vec::new(),
        )?;
        crate::sync::record_library_change(self)?;
        store.status()
    }

    /// 查询同步状态；未启用时返回 `enabled = false` 且不创建任何文件。
    pub fn sync_status(&self) -> Result<SyncStatus> {
        let library_id = self.info().id;
        if !SyncStore::exists(self.meta_path()) {
            return Ok(SyncStatus::default());
        }
        let store = open_existing_store(self, &library_id)?;
        store.status()
    }

    /// 推送最多 [`MAX_CHANGES_PER_BATCH`] 条待发变更到远端。
    ///
    /// 每次调用只处理一个设备批次：先完整上传该批附件，再发布批次，最后发布设备进度；
    /// 返回的 [`PushReport::has_more_pending`] 表示是否还有待发变更需要继续调用本方法。
    /// 中断后重开会先续传同一序号批次。没有待发变更时返回默认值且不写远端。
    pub fn sync_push(&self, storage: &dyn SyncStorage) -> Result<PushReport> {
        self.push_impl(
            storage,
            MAX_CHANGES_PER_BATCH,
            AttachmentBudget::protocol(),
            false,
            None,
        )
    }

    pub(crate) fn sync_push_observed(
        &self,
        storage: &dyn SyncStorage,
        retry_blocked: bool,
        progress: &mut PushObserver<'_>,
    ) -> Result<PushReport> {
        self.push_impl(
            storage,
            MAX_CHANGES_PER_BATCH,
            AttachmentBudget::protocol(),
            retry_blocked,
            Some(progress),
        )
    }

    /// 显式重试被隔离的超预算条目；单条仍超预算时保持隔离并返回明确错误。
    pub fn sync_retry_blocked(&self, storage: &dyn SyncStorage) -> Result<PushReport> {
        self.push_impl(
            storage,
            MAX_CHANGES_PER_BATCH,
            AttachmentBudget::protocol(),
            true,
            None,
        )
    }

    #[cfg(test)]
    fn push_with_limit(&self, storage: &dyn SyncStorage, max_changes: usize) -> Result<PushReport> {
        self.push_with_budget(storage, max_changes, AttachmentBudget::protocol())
    }

    #[cfg(test)]
    fn push_with_budget(
        &self,
        storage: &dyn SyncStorage,
        max_changes: usize,
        budget: AttachmentBudget,
    ) -> Result<PushReport> {
        self.push_impl(storage, max_changes, budget, false, None)
    }

    #[cfg(test)]
    fn retry_blocked_with_budget(
        &self,
        storage: &dyn SyncStorage,
        budget: AttachmentBudget,
    ) -> Result<PushReport> {
        self.push_impl(storage, MAX_CHANGES_PER_BATCH, budget, true, None)
    }

    /// 发送任何清空批次前，按持久队列与本地文件/索引对账：
    /// 只有索引、回收站目录、原规范目录都已离开可见位置（旧路径已清空，或已原子
    /// 改名进隔离残料目录）的条目才允许留在待发清空集合；仍存在或文件与索引不一致
    /// 的条目一律从集合剔除并保留，避免误删对端未清空内容。
    pub(crate) fn reconcile_pending_purge(&self, store: &SyncStore) -> Result<()> {
        let Some(pending) = store.get_pending(PURGE_ITEM_ID)? else {
            return Ok(());
        };
        let ChangeBody::Purge { item_ids, .. } = pending.body else {
            return Err(CoreError::Corrupt(
                "清空保留 ID 上的待发变更不是 Purge".to_string(),
            ));
        };
        if item_ids.is_empty() {
            return Ok(());
        }
        let mut added_ats = BTreeMap::new();
        let mut fallback_ids = BTreeSet::new();
        for id in &item_ids {
            if id == LIBRARY_ITEM_ID || id == PURGE_ITEM_ID {
                continue;
            }
            let added_at = store.local_purge_added_at(id)?;
            if added_at.is_none() {
                fallback_ids.insert(id.clone());
            }
            added_ats.insert(id.clone(), added_at);
        }
        let fallback_residue = if fallback_ids.is_empty() {
            HashSet::new()
        } else {
            canonical_residue_ids(self.root(), &fallback_ids)?
        };
        let trash_root = self.meta_path().join("trash");
        let residue_root = self.purge_residue_dir();
        let db = self.db()?;
        let mut cleared = Vec::new();
        let mut rejected = Vec::new();
        for id in item_ids {
            if id == LIBRARY_ITEM_ID || id == PURGE_ITEM_ID {
                rejected.push(id);
                continue;
            }
            let added_at = added_ats.get(&id).copied().flatten();
            let canonical_exists = match added_at {
                Some(added_at) => {
                    let canonical = crate::util::item_dir(self.root(), added_at, &id);
                    path_exists_strict(&canonical)?
                }
                None => fallback_residue.contains(&id),
            };
            let trash_exists = path_exists_strict(&trash_root.join(&id))?;
            let residue_exists = path_exists_strict(&residue_root.join(&id))?;
            if residue_exists {
                if trash_exists || canonical_exists {
                    rejected.push(id);
                    continue;
                }
                // 原子改名已提交但还没完成索引/待发清理：补齐本地清理后仍按成功清空发送。
                if db.row(&id)?.is_some() {
                    db.delete(&id)?;
                }
                cleared.push(id);
                continue;
            }
            if db.row(&id)?.is_some() || trash_exists || canonical_exists {
                rejected.push(id);
                continue;
            }
            cleared.push(id);
        }
        drop(db);
        for id in &cleared {
            store.delete_pending(id)?;
            store.clear_blocked(id)?;
            store.clear_dirty(id)?;
        }
        if !rejected.is_empty() {
            store.remove_purge_ids_from_pending(&rejected)?;
        }
        self.cleanup_purge_residues();
        Ok(())
    }

    /// 清理已经成功离开可见位置的隔离残料；只遍历专用隔离目录，不扫描旧回收站
    /// 残缺目录；仍在索引/回收站/规范目录可见或状态未定的条目一律保留。
    pub(crate) fn cleanup_purge_residues(&self) {
        let root = self.purge_residue_dir();
        let Ok(entries) = fs::read_dir(&root) else {
            return;
        };
        let mut residues = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            residues.push((id, entry.path()));
        }
        if residues.is_empty() {
            return;
        }
        let store = if crate::sync::enabled(self) {
            open_existing_store(self, &self.info().id).ok()
        } else {
            None
        };
        let Ok(db) = self.db() else {
            return;
        };
        let mut fallback_ids = BTreeSet::new();
        let mut candidates = Vec::new();
        for (id, path) in residues {
            let added_at = match &store {
                Some(store) => match store.local_purge_added_at(&id) {
                    Ok(added_at) => added_at,
                    Err(_) => continue,
                },
                None => None,
            };
            if added_at.is_none() {
                fallback_ids.insert(id.clone());
            }
            candidates.push((id, path, added_at));
        }
        let fallback = if fallback_ids.is_empty() {
            HashSet::new()
        } else {
            match canonical_residue_ids(self.root(), &fallback_ids) {
                Ok(found) => found,
                Err(_) => return,
            }
        };
        let trash_root = self.meta_path().join("trash");
        let mut removable = Vec::new();
        for (id, path, added_at) in candidates {
            if db.row(&id).ok().flatten().is_some() {
                continue;
            }
            if path_exists_strict(&trash_root.join(&id)).ok() != Some(false) {
                continue;
            }
            match added_at {
                Some(added_at) => {
                    let canonical = crate::util::item_dir(self.root(), added_at, &id);
                    if path_exists_strict(&canonical).ok() != Some(false) {
                        continue;
                    }
                }
                None => {
                    if fallback.contains(&id) {
                        continue;
                    }
                }
            }
            removable.push(path);
        }
        drop(db);
        for path in removable {
            let _ = fs::remove_dir_all(path);
        }
    }

    fn push_impl(
        &self,
        storage: &dyn SyncStorage,
        max_changes: usize,
        budget: AttachmentBudget,
        retry_blocked: bool,
        mut observer: Option<&mut PushObserver<'_>>,
    ) -> Result<PushReport> {
        if let Some(observer) = observer.as_deref_mut() {
            observer.preparing();
        }
        let limit = max_changes.clamp(1, MAX_CHANGES_PER_BATCH);
        let _sync = crate::sync::lock::acquire_library_sync(self, "推送")?;

        // 1) 仅本地：校验启用状态、恢复脏项、处理隔离重试并决定是否允许建远端库头。
        let (library_id, allow_create, protocol) = {
            let _guard = self.write_guard()?;
            let library_id = self.info().id;
            if !SyncStore::exists(self.meta_path()) {
                return Err(CoreError::Unsupported(
                    "同步未显式启用：请先调用 sync_enable".to_string(),
                ));
            }
            recover_dirty(self)?;
            let store = open_existing_store(self, &library_id)?;
            self.reconcile_pending_purge(&store)?;
            if retry_blocked {
                let blocked = store.blocked_entries()?;
                if blocked.is_empty() {
                    return Ok(PushReport::default());
                }
                let mut any_cleared = false;
                let mut first_over: Option<(String, String)> = None;
                for (item_id, _reason) in blocked {
                    let Some(pending) = store.get_pending(&item_id)? else {
                        store.clear_blocked(&item_id)?;
                        continue;
                    };
                    let change = prepare_pending_change(&store, &item_id, pending)?;
                    let mut acc = AttachmentBudgetAcc::new(budget);
                    if let Err(exceeded) = acc.try_add(&change) {
                        store.block_pending(&item_id, &exceeded.detail())?;
                        first_over.get_or_insert((item_id, exceeded.detail()));
                        continue;
                    }
                    store.clear_blocked(&item_id)?;
                    any_cleared = true;
                }
                if !any_cleared {
                    if let Some((item_id, detail)) = first_over {
                        return Err(CoreError::Unsupported(format!(
                            "单条待发变更 {item_id} 的{detail}，仍超出单批预算，保持隔离"
                        )));
                    }
                    return Ok(PushReport::default());
                }
            }
            let unblocked_count = store.unblocked_pending_count()?;
            let existing_inflight = store.get_inflight()?;
            let protocol = store.protocol();
            (
                library_id,
                existing_inflight.is_some() || unblocked_count > 0,
                protocol,
            )
        };

        // 2) 远端库头校验/初始化：不持图库写锁，等待期间本机剪藏/改名可正常落盘。
        ensure_remote_library(storage, &library_id, allow_create, protocol)?;

        // 3) 重读本地状态，选择/续传批次并在锁内快照附件字节；随后释放写锁上传。
        let mut allow_create = allow_create;
        let mut prepared_slot: Option<PreparedPush> = None;
        while prepared_slot.is_none() {
            let mut need_create_header = false;
            {
                let _guard = self.write_guard()?;
                let current_id = self.info().id;
                if current_id != library_id {
                    return Err(CoreError::Corrupt(
                        "同步期间图库身份发生变化，已中止本次推送".to_string(),
                    ));
                }
                if !SyncStore::exists(self.meta_path()) {
                    return Err(CoreError::Unsupported(
                        "同步未显式启用：请先调用 sync_enable".to_string(),
                    ));
                }
                recover_dirty(self)?;
                let store = open_existing_store(self, &current_id)?;
                self.reconcile_pending_purge(&store)?;
                let existing_inflight = store.get_inflight()?;
                let pending_count = store.pending_count()?;
                let unblocked_count = store.unblocked_pending_count()?;
                if existing_inflight.is_none() && unblocked_count == 0 {
                    return Ok(PushReport {
                        blocked_changes: store.blocked_count()?,
                        ..PushReport::default()
                    });
                }
                if !allow_create {
                    need_create_header = true;
                } else {
                    let mut resumed = false;
                    let (seq, batch) = match existing_inflight {
                        Some(restored) => {
                            resumed = true;
                            (restored.seq, restored.batch)
                        }
                        None => {
                            if pending_count == 0 {
                                return Ok(PushReport::default());
                            }
                            let seq = store.next_batch_seq()?;
                            let pending = store.list_pending(limit)?;
                            if pending.is_empty() {
                                return Ok(PushReport {
                                    blocked_changes: store.blocked_count()?,
                                    ..PushReport::default()
                                });
                            }
                            let mut budget_acc = AttachmentBudgetAcc::new(budget);
                            let mut changes = Vec::with_capacity(pending.len());
                            let mut blocked_this_call: Option<(String, String)> = None;
                            for (item_id, pending) in pending {
                                let change = prepare_pending_change(&store, &item_id, pending)?;
                                if let Err(exceeded) = budget_acc.try_add(&change) {
                                    if changes.is_empty() {
                                        store.block_pending(&item_id, &exceeded.detail())?;
                                        blocked_this_call
                                            .get_or_insert((item_id, exceeded.detail()));
                                        continue;
                                    }
                                    break;
                                }
                                changes.push(change);
                            }
                            if changes.is_empty() {
                                if let Some((item_id, detail)) = blocked_this_call {
                                    return Err(CoreError::Unsupported(format!(
                                        "单条待发变更 {item_id} 的{detail}，已隔离待单独重试"
                                    )));
                                }
                                return Ok(PushReport {
                                    blocked_changes: store.blocked_count()?,
                                    ..PushReport::default()
                                });
                            }
                            let batch = RemoteBatch {
                                protocol,
                                library_id: current_id.clone(),
                                device_id: store.device_id().to_string(),
                                seq,
                                changes,
                            };
                            validate_batch(&batch, store.device_id(), seq, &current_id, protocol)?;
                            (seq, batch)
                        }
                    };
                    validate_batch(&batch, store.device_id(), seq, &current_id, protocol)?;
                    let device_id = store.device_id().to_string();
                    let attachments = collect_batch_attachments(&batch);
                    let mut attachment_bytes: BTreeMap<String, Option<Vec<u8>>> =
                        BTreeMap::new();
                    let mut new_snapshot_keys = Vec::new();
                    for attachment in &attachments {
                        let saved = if resumed {
                            store.inflight_attachment(&attachment.sha256)?
                        } else {
                            None
                        };
                        let bytes = if let Some(bytes) = saved {
                            if !attachment_matches(&bytes, attachment) {
                                return Err(CoreError::Corrupt("本地同步附件快照损坏".into()));
                            }
                            Some(bytes)
                        } else {
                            let bytes = attachment_local_bytes(self, &batch, attachment)?;
                            if bytes.is_some() {
                                new_snapshot_keys.push(attachment.sha256.as_str());
                            }
                            bytes
                        };
                        attachment_bytes.insert(attachment.sha256.clone(), bytes);
                    }
                    let snapshots: Vec<_> = new_snapshot_keys
                        .into_iter()
                        .map(|key| {
                            (key, attachment_bytes[key].as_deref().expect("已取得附件字节"))
                        })
                        .collect();
                    // 先将快照与进行中批次一起持久化，再释放写锁。旧批次有可读
                    // 字节时也补入快照，缺失字节时仍允许从已上传的远端对象恢复。
                    if resumed {
                        store.remember_inflight_attachments(&snapshots)?;
                    } else {
                        store.create_inflight(seq, &batch, &snapshots)?;
                    }
                    prepared_slot = Some(PreparedPush {
                        library_id: current_id,
                        device_id,
                        seq,
                        batch,
                        resumed,
                        attachments,
                        attachment_bytes,
                    });
                }
            }
            if need_create_header {
                ensure_remote_library(storage, &library_id, true, protocol)?;
                allow_create = true;
            }
        }
        let prepared = prepared_slot.expect("已准备批次");
        let seq = prepared.seq;
        let batch = prepared.batch.clone();
        let mut progress = observer
            .as_ref()
            .map(|observer| observer.start(&prepared.batch, &prepared.attachments));
        if let Some((observer, progress)) = observer.as_deref_mut().zip(progress.as_ref()) {
            observer.publish(progress, CloudSyncPushPhase::Attachments);
        }

        // 4) 上传阶段：全部网络调用不持图库写锁；本地进度只做短事务。
        let mut uploaded_this_call = 0usize;
        for attachment in &prepared.attachments {
            let key = format!("{ATTACHMENTS_PREFIX}{}", attachment.sha256);
            let needs_upload = !storage
                .get(&key)?
                .is_some_and(|existing| attachment_matches(&existing, attachment));
            if needs_upload {
                let bytes = match prepared.attachment_bytes.get(&attachment.sha256) {
                    Some(Some(bytes)) => bytes,
                    _ => {
                        let (_, rel_path) = find_attachment_source(&batch, &attachment.sha256)
                            .ok_or_else(|| {
                                CoreError::Corrupt(format!(
                                    "批次引用的附件缺少来源：{}",
                                    attachment.sha256
                                ))
                            })?;
                        return Err(CoreError::Corrupt(format!(
                            "进行中批次的附件快照不可用，远端也没有匹配的字节：{rel_path}（已保留原批次与本机编辑）"
                        )));
                    }
                };
                storage.put(&key, bytes)?;
                uploaded_this_call += 1;
            }
            record_inflight_upload(
                self,
                &prepared.library_id,
                seq,
                &prepared.batch,
                &attachment.sha256,
            )?;
            if let Some((observer, progress)) = observer.as_deref_mut().zip(progress.as_mut()) {
                progress.confirm_attachment(attachment, needs_upload);
                observer.publish(progress, CloudSyncPushPhase::Attachments);
            }
        }

        if let Some((observer, progress)) = observer.as_deref_mut().zip(progress.as_ref()) {
            observer.publish(progress, CloudSyncPushPhase::PublishingBatch);
        }
        let batch_key = batch_key(&prepared.device_id, seq);
        let batch_bytes = serde_json::to_vec_pretty(&batch)
            .map_err(|error| CoreError::Corrupt(format!("批次序列化失败：{error}")))?;
        let stored_batch = match storage.get(&batch_key)? {
            Some(existing) => existing,
            None => {
                storage.put(&batch_key, &batch_bytes)?;
                storage.get(&batch_key)?.ok_or_else(|| {
                    CoreError::Io(std::io::Error::other("远端写入后未能读回完整同步批次"))
                })?
            }
        };
        verify_published_batch(&batch_key, &stored_batch, &batch)?;
        publish_progress(
            storage,
            &prepared.library_id,
            &prepared.device_id,
            seq,
            protocol,
        )?;
        // 批次与进度已提交后再增量更新共享轻量目录；目录内部按一致快照读取本地，
        // 网络写入阶段不持图库写锁，且跳过未提交草稿。
        if let Some((observer, progress)) = observer.as_deref_mut().zip(progress.as_ref()) {
            observer.publish(progress, CloudSyncPushPhase::PublishingCatalog(None));
        }
        crate::sync::catalog_write::publish_catalog_after_batch(
            self,
            storage,
            &batch,
            &mut |catalog| {
                if let Some((observer, progress)) = observer.as_deref_mut().zip(progress.as_ref()) {
                    observer.publish(progress, CloudSyncPushPhase::PublishingCatalog(Some(catalog)));
                }
            },
        )?;

        // 5) 远端成功后重新拿写锁：重读库身份/待发/基线，原子归档并保留传输期间的本地编辑。
        if let Some((observer, progress)) = observer.as_deref_mut().zip(progress.as_ref()) {
            observer.publish(progress, CloudSyncPushPhase::Archiving);
        }
        let guard = self.write_guard()?;
        let store = self.open_matching_inflight(&guard, &batch)?;

        let mut baselines: Vec<(String, BaselineItem)> = Vec::new();
        let mut pending_updates: Vec<(String, Option<PendingChange>)> = Vec::new();
        let mut meta_updates: Vec<(String, String)> = Vec::new();
        for change in &batch.changes {
            if let ChangeBody::Library { config } = &change.body {
                let (json, pending) =
                    self.library_push_archive(&store, &change.change_id, config)?;
                meta_updates.push((LIBRARY_CONFIG_BASE.to_string(), json));
                pending_updates.push((LIBRARY_ITEM_ID.to_string(), pending));
                continue;
            }
            if matches!(change.body, ChangeBody::Purge { .. }) {
                // 清空已在本地入队时生效；传输期间新产生的清空操作必须保留。
                let pending = match store.get_pending(&change.item_id)? {
                    Some(existing) if existing.stamp != change.change_id => Some(existing),
                    _ => None,
                };
                pending_updates.push((change.item_id.clone(), pending));
                continue;
            }
            let new_baseline = match &change.body {
                ChangeBody::Create { item, attachments } => {
                    let parsed: ItemJson =
                        serde_json::from_value(item.clone()).map_err(|error| {
                            CoreError::Corrupt(format!("条目快照无法解析：{error}"))
                        })?;
                    BaselineItem::from_item_full(&parsed, &change.change_id, attachments.clone())?
                }
                ChangeBody::Update {
                    fields, attachments, ..
                } => {
                    let mut base = store.get_baseline(&change.item_id)?.unwrap_or_default();
                    if let Some(title) = &fields.title {
                        base.title = title.value.text.clone();
                        base.title_conflict = title.value.conflict.clone();
                        base.title_version = Some(change.change_id.clone());
                        base.create_stamp
                            .get_or_insert_with(|| change.change_id.clone());
                    }
                    if let Some(tags) = &fields.tags {
                        base.tags = normalize_tags(&tags.value);
                        base.tags_version = Some(change.change_id.clone());
                    }
                    if let Some(deleted) = &fields.deleted_at {
                        base.deleted_at = deleted.value.clone();
                        base.deleted_version = Some(change.change_id.clone());
                    }
                    for (key, field_change) in &fields.extra {
                        base.fields.insert(key.clone(), field_change.value.clone());
                        base.field_versions
                            .insert(key.clone(), change.change_id.clone());
                    }
                    merge_baseline_attachments(&mut base.attachments, attachments);
                    base
                }
                ChangeBody::Library { .. } | ChangeBody::Purge { .. } => {
                    unreachable!("已在前分支处理")
                }
            };
            let pending = match self.locate(&change.item_id) {
                Ok(located) => {
                    let item = read_item_json(&located.dir)?;
                    let existing = store.get_pending(&change.item_id)?;
                    if existing.is_some() {
                        let scanned = collect_attachments(&located.dir)?;
                        pending_update_against_baseline(
                            &store,
                            &item,
                            &new_baseline,
                            Some(scanned),
                        )?
                    } else {
                        pending_after_baseline(&store, &item, &new_baseline)?
                    }
                }
                Err(CoreError::NotFound(_)) => None,
                Err(error) => return Err(error),
            };
            baselines.push((change.item_id.clone(), new_baseline));
            pending_updates.push((change.item_id.clone(), pending));
        }
        let meta_refs: Vec<(&str, &str)> = meta_updates
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        store.finish_push(seq, &baselines, &pending_updates, &meta_refs)?;
        let report = PushReport {
            seq: Some(seq),
            changes: batch.changes.len(),
            attachments_total: prepared.attachments.len(),
            attachments_uploaded: uploaded_this_call,
            resumed: prepared.resumed,
            has_more_pending: store.unblocked_pending_count()? > 0,
            blocked_changes: store.blocked_count()?,
        };
        drop(store);
        drop(guard);
        if let Some((observer, progress)) = observer.zip(progress.as_ref()) {
            observer.publish(progress, CloudSyncPushPhase::Complete);
        }
        Ok(report)
    }

    fn open_matching_inflight(&self, _guard: &WriteTxn<'_>, batch: &RemoteBatch) -> Result<SyncStore> {
        if self.info().id != batch.library_id {
            return Err(CoreError::Corrupt(
                "同步期间图库身份发生变化，不能归档批次".into(),
            ));
        }
        if !SyncStore::exists(self.meta_path()) {
            return Err(CoreError::Unsupported(
                "同步未显式启用：请先调用 sync_enable".into(),
            ));
        }
        recover_dirty(self)?;
        let store = open_existing_store(self, &batch.library_id)?;
        if let Some(restored) = store.get_inflight()?
            && store.device_id() == batch.device_id
            && restored.seq == batch.seq
            && restored.batch == *batch
        {
            return Ok(store);
        }
        Err(CoreError::Locked(
            "同步进行中批次在传输期间发生变化".into(),
        ))
    }

    fn library_push_archive(
        &self,
        store: &SyncStore,
        stamp: &str,
        config: &LibraryConfig,
    ) -> Result<(String, Option<PendingChange>)> {
        let previous = store.library_config_baseline()?.unwrap_or_default();
        let mut clean = if store.inflight_library_archived(stamp)? {
            // 后续远端配置已可能基于该批次改变，不能重新套用旧快照。
            previous
        } else {
            config.accepted_config(&previous)?
        };
        clean.deleted_folders.clear();
        let json = serde_json::to_string(&clean)
            .map_err(|error| CoreError::Corrupt(format!("图库配置序列化失败：{error}")))?;
        let pending = pending_library_change(store, &self.current_library_config()?, &clean)?;
        Ok((json, pending))
    }

    fn recover_published_library_batch(
        &self,
        storage: &dyn SyncStorage,
        batch: &RemoteBatch,
    ) -> Result<()> {
        let key = batch_key(&batch.device_id, batch.seq);
        let bytes = storage
            .get(&key)?
            .ok_or_else(|| CoreError::Corrupt(format!("本机远端进度指向缺失批次：{key}")))?;
        verify_published_batch(&key, &bytes, batch)?;

        let guard = self.write_guard()?;
        let store = self.open_matching_inflight(&guard, batch)?;
        let (stamp, config) = batch
            .changes
            .iter()
            .find_map(|change| match &change.body {
                ChangeBody::Library { config } => Some((change.change_id.as_str(), config)),
                _ => None,
            })
            .ok_or_else(|| CoreError::Corrupt("待恢复批次缺少图库配置变更".into()))?;
        if store.inflight_library_archived(stamp)? {
            return Ok(());
        }
        let (json, pending) = self.library_push_archive(&store, stamp, config)?;
        if batch.changes.len() == 1 {
            // 只有配置的批次没有条目目录待发布，可以完整归档。
            store.finish_push(
                batch.seq,
                &[],
                &[(LIBRARY_ITEM_ID.to_string(), pending)],
                &[(LIBRARY_CONFIG_BASE, &json)],
            )?;
        } else {
            // 混合批次先确认配置。目录发布仍交由原续传流程，避免重建在未拉齐时阻塞。
            store.archive_inflight_library(stamp, &json, pending.as_ref())?;
        }
        Ok(())
    }

    /// 只比较其他设备的远端进度与本地游标；实际拉取重新校验远端状态。
    pub(crate) fn sync_has_remote_changes(&self, storage: &dyn SyncStorage) -> Result<bool> {
        let library_id = self.info().id;
        if !SyncStore::exists(self.meta_path()) {
            return Ok(false);
        }
        let (self_device, cursors, protocol) = {
            let store = open_existing_store(self, &library_id)?;
            (
                store.device_id().to_string(),
                store.cursors()?,
                store.protocol(),
            )
        };
        let bytes = storage
            .get(LIBRARY_KEY)?
            .ok_or_else(|| CoreError::NotFound("远端没有当前同步图库的库头".into()))?;
        let header: RemoteLibrary = serde_json::from_slice(&bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
        validate_remote_library(&header, &library_id, protocol)?;
        for key in storage.list(DEVICES_PREFIX)? {
            let device = progress_device_id(&key)?;
            if device == self_device {
                continue;
            }
            let progress = read_device_progress(storage, &key, device, &library_id, protocol)?
                .ok_or_else(|| CoreError::Corrupt(format!("远端设备进度缺失：{key}")))?;
            if progress.latest_seq > cursors.get(device).copied().unwrap_or(0) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 拉取并应用远端设备进度指向的新批次；校验协议、库身份、路径与附件完整性。
    ///
    /// 网络等待不持图库写锁，本机剪藏/改名可并行完成；每批应用前重新取得写锁并
    /// 重读库身份、状态库、待发与基线，传输期间的本机草稿由合并逻辑保留。
    pub fn sync_pull(&self, storage: &dyn SyncStorage) -> Result<PullReport> {
        self.sync_pull_with_budget(storage, AttachmentBudget::protocol())
    }

    fn sync_pull_with_budget(
        &self,
        storage: &dyn SyncStorage,
        recovery_budget: AttachmentBudget,
    ) -> Result<PullReport> {
        let _sync = crate::sync::lock::acquire_library_sync(self, "拉取")?;
        let (library_id, self_device, library_inflight, protocol) = {
            let _guard = self.write_guard()?;
            let library_id = self.info().id;
            if !SyncStore::exists(self.meta_path()) {
                return Err(CoreError::Unsupported(
                    "同步未显式启用：请先调用 sync_enable".to_string(),
                ));
            }
            recover_dirty(self)?;
            let store = open_existing_store(self, &library_id)?;
            let library_inflight = store.get_inflight()?.filter(|inflight| {
                inflight
                    .batch
                    .changes
                    .iter()
                    .any(|change| change.item_id == LIBRARY_ITEM_ID)
            });
            (
                library_id,
                store.device_id().to_string(),
                library_inflight,
                store.protocol(),
            )
        };

        // 网络：读取远端库头与设备进度，不持图库写锁。
        let Some(header_bytes) = storage.get(LIBRARY_KEY)? else {
            return Ok(PullReport::default());
        };
        let header: RemoteLibrary = serde_json::from_slice(&header_bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
        validate_remote_library(&header, &library_id, protocol)?;
        let progress_keys = storage.list(DEVICES_PREFIX)?;
        let mut device_latest: BTreeMap<String, u64> = BTreeMap::new();
        let mut self_listed = false;
        for key in progress_keys {
            let device = progress_device_id(&key)?;
            if device == self_device {
                self_listed = true;
                continue;
            }
            let progress =
                read_device_progress(storage, &key, device, &library_id, protocol)?
                    .ok_or_else(|| CoreError::Corrupt(format!("远端设备进度缺失：{key}")))?;
            device_latest.insert(device.to_string(), progress.latest_seq);
        }
        // 先读取对端进度，再按本机的确切键确认发布；进行中配置不依赖列表是否刚好列到本机。
        let self_progress = if self_listed || library_inflight.is_some() {
            let key = progress_key(&self_device);
            let progress =
                read_device_progress(storage, &key, &self_device, &library_id, protocol)?;
            if self_listed && progress.is_none() {
                return Err(CoreError::Corrupt(format!("远端设备进度缺失：{key}")));
            }
            progress
        } else {
            None
        };
        if let Some(progress) = self_progress {
            let latest = progress.latest_seq;
            if let Some(inflight) = library_inflight
                .as_ref()
                .filter(|inflight| latest >= inflight.seq)
            {
                if latest != inflight.seq {
                    return Err(CoreError::Corrupt(format!(
                        "远端设备进度 {latest} 领先于本机待发布批次 {}",
                        inflight.seq
                    )));
                }
                validate_batch(
                    &inflight.batch,
                    &self_device,
                    inflight.seq,
                    &library_id,
                    protocol,
                )?;
                self.recover_published_library_batch(storage, &inflight.batch)?;
            }
            let _guard = self.write_guard()?;
            let current_id = self.info().id;
            if current_id != library_id {
                return Err(CoreError::Corrupt(
                    "同步期间图库身份发生变化，已中止本次拉取".to_string(),
                ));
            }
            let store = open_existing_store(self, &current_id)?;
            let cursor = store.get_cursor(&self_device)?;
            if latest > cursor {
                store.set_cursor(&self_device, latest)?;
            }
        }

        let pending_retries_at_start = purged::pending_retry_ids(self.meta_path())?;
        let (pending_first, device_start, pending_retry_order) = {
            let mut ids = pending_retries_at_start.clone();
            let _guard = self.write_guard()?;
            let current_id = self.info().id;
            if current_id != library_id {
                return Err(CoreError::Corrupt(
                    "同步期间图库身份发生变化，已中止本次拉取".to_string(),
                ));
            }
            let store = open_existing_store(self, &current_id)?;
            // 普通增量与待补恢复跨轮交替优先，避免高负载普通同步永久饿死恢复，
            // 也避免待补每次先手抢光预算使后续剪藏无法推进。
            let pending_first = if ids.is_empty() {
                false
            } else {
                let value = store.get_meta("sync_pending_first")?.as_deref() == Some("1");
                store.set_meta("sync_pending_first", if value { "0" } else { "1" })?;
                value
            };
            if !ids.is_empty() {
                let len = ids.len();
                let turn = store
                    .get_meta("sync_pending_turn")?
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                let start = turn % len;
                ids.rotate_left(start);
                store.set_meta(
                    "sync_pending_turn",
                    &(start.wrapping_add(1) % len).to_string(),
                )?;
            }
            let device_count = device_latest.len().max(1);
            let device_turn = store
                .get_meta("sync_device_turn")?
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(0);
            let device_start = device_turn % device_count;
            if device_latest.len() > 1 {
                store.set_meta(
                    "sync_device_turn",
                    &((device_turn + 1) % device_count).to_string(),
                )?;
            }
            (pending_first, device_start, ids)
        };
        // 一次 sync_pull 内普通增量、清空恢复与待补共用同一份实际下载计量。
        let mut usage = purged::DownloadUsage::default();
        let mut pending_error: Option<CoreError> = None;
        if pending_first && !pending_retry_order.is_empty() {
            if let Err(error) = purged::retry_pending(
                self.meta_path(),
                storage,
                recovery_budget,
                &pending_retry_order,
                &mut usage,
            ) {
                if purged::terminates_sync(&error) {
                    return Err(error);
                }
                pending_error = Some(error);
            }
        }
        let mut ordered_devices: Vec<(&String, &u64)> = device_latest.iter().collect();
        if !ordered_devices.is_empty() {
            let start = device_start % ordered_devices.len();
            ordered_devices.rotate_left(start);
        }
        let mut report = PullReport::default();
        let mut deferred: Vec<DeferredBatch> = Vec::new();
        let mut paused_devices: HashSet<String> = HashSet::new();
        loop {
            let mut progressed = false;
            // 先重试之前缺少前置条目的批次（本地应用，锁内完成）。
            if !deferred.is_empty() {
                let mut still = Vec::new();
                {
                    let guard = self.write_guard()?;
                    let current_id = self.info().id;
                    if current_id != library_id {
                        return Err(CoreError::Corrupt(
                            "同步期间图库身份发生变化，已中止本次拉取".to_string(),
                        ));
                    }
                    recover_dirty(self)?;
                    let store = open_existing_store(self, &current_id)?;
                    for deferred_batch in deferred.drain(..) {
                        if self.batch_prerequisites_ready(&store, &deferred_batch.batch)? {
                            let applied = self.apply_remote_batch(
                                &guard,
                                &store,
                                &deferred_batch.batch,
                                &deferred_batch.preflight,
                            )?;
                            store.set_cursor(&deferred_batch.device, deferred_batch.seq)?;
                            report.batches += 1;
                            report.changes += applied.changes;
                            report.items_created += applied.items_created;
                            report.items_updated += applied.items_updated;
                            report.conflicts += applied.conflicts;
                            progressed = true;
                        } else {
                            still.push(deferred_batch);
                        }
                    }
                }
                deferred = still;
            }
            // 再按设备进度补齐游标之后的批次：网络下载在锁外，应用前重新校验并加锁。
            for (device, latest_seq) in ordered_devices.iter().copied() {
                if paused_devices.contains(device) {
                    continue;
                }
                if deferred.iter().any(|item| &item.device == device) {
                    continue;
                }
                loop {
                    let next_seq = {
                        let _guard = self.write_guard()?;
                        let current_id = self.info().id;
                        if current_id != library_id {
                            return Err(CoreError::Corrupt(
                                "同步期间图库身份发生变化，已中止本次拉取".to_string(),
                            ));
                        }
                        let store = open_existing_store(self, &current_id)?;
                        let cursor = store.get_cursor(device)?;
                        if cursor >= *latest_seq {
                            break;
                        }
                        cursor.saturating_add(1)
                    };
                    let key = batch_key(device, next_seq);
                    let batch_bytes = storage
                        .get(&key)?
                        .ok_or_else(|| CoreError::Corrupt(format!("远端缺失批次：{key}")))?;
                    let batch: RemoteBatch = serde_json::from_slice(&batch_bytes)
                        .map_err(|error| CoreError::Corrupt(format!("批次解析失败：{error}")))?;
                    validate_batch(&batch, device, next_seq, &library_id, protocol)?;
                    let purged_items = self.locally_purged_batch_items(&batch)?;
                    let preflight = match self.preflight_attachments(
                        storage,
                        &batch,
                        recovery_budget,
                        &mut usage,
                        &purged_items,
                    )? {
                        PreflightOutcome::Ready(preflight) => preflight,
                        PreflightOutcome::Paused => {
                            paused_devices.insert(device.clone());
                            break;
                        }
                    };
                    if !self.preflight_purged_recovery(
                        storage,
                        &batch,
                        &preflight,
                        recovery_budget,
                        &mut usage,
                    )? {
                        paused_devices.insert(device.clone());
                        break;
                    }
                    let mut defer_this = false;
                    {
                        let guard = self.write_guard()?;
                        let current_id = self.info().id;
                        if current_id != library_id {
                            return Err(CoreError::Corrupt(
                                "同步期间图库身份发生变化，已中止本次拉取".to_string(),
                            ));
                        }
                        recover_dirty(self)?;
                        let store = open_existing_store(self, &current_id)?;
                        let cursor = store.get_cursor(device)?;
                        if cursor >= next_seq {
                            // 已被本同步流程应用过；下一轮按最新游标推进。
                        } else if cursor.saturating_add(1) != next_seq {
                            return Err(CoreError::Corrupt(
                                "远端拉取游标在传输期间发生变化".to_string(),
                            ));
                        } else if !self.batch_prerequisites_ready(&store, &batch)? {
                            deferred.push(DeferredBatch {
                                device: device.clone(),
                                seq: next_seq,
                                batch,
                                preflight,
                            });
                            defer_this = true;
                        } else {
                            let applied = self.apply_remote_batch(
                                &guard,
                                &store,
                                &batch,
                                &preflight,
                            )?;
                            store.set_cursor(device, next_seq)?;
                            report.batches += 1;
                            report.changes += applied.changes;
                            report.items_created += applied.items_created;
                            report.items_updated += applied.items_updated;
                            report.conflicts += applied.conflicts;
                            progressed = true;
                        }
                    }
                    if defer_this {
                        break;
                    }
                }
            }
            if deferred.is_empty() {
                break;
            }
            if !progressed {
                break;
            }
        }
        if !pending_first && !pending_retry_order.is_empty() {
            if let Err(error) = purged::retry_pending(
                self.meta_path(),
                storage,
                recovery_budget,
                &pending_retry_order,
                &mut usage,
            ) {
                pending_error.get_or_insert(error);
            }
        }
        if let Some(error) = pending_error {
            return Err(error);
        }
        if let Some(item) = deferred.first() {
            return Err(CoreError::NotFound(format!(
                "同步缺少前置条目：设备 {} 批次 {} 引用的条目尚未同步",
                item.device, item.seq
            )));
        }
        report.remaining_recovery = purged::pending_retry_count(self.meta_path())?;
        {
            let _guard = self.write_guard()?;
            if self.info().id != library_id {
                return Err(CoreError::Corrupt(
                    "同步期间图库身份发生变化，已中止本次拉取".to_string(),
                ));
            }
            let store = open_existing_store(self, &library_id)?;
            let mut remaining = 0usize;
            for (device, latest) in &device_latest {
                let cursor = store.get_cursor(device)?;
                remaining = remaining.saturating_add(latest.saturating_sub(cursor) as usize);
            }
            report.remaining_batches = remaining;
        }
        Ok(report)
    }

    fn collect_initial_pending(&self) -> Result<Vec<(String, ChangeBody)>> {
        let scanned = crate::index::scan(self.root());
        if scanned.failed > 0 {
            return Err(CoreError::Corrupt(format!(
                "启用同步前扫描发现 {} 个条目无法读取，已拒绝启用以免静默漏项",
                scanned.failed
            )));
        }
        let mut initial = Vec::new();
        for scanned_item in scanned.items {
            let item = &scanned_item.item;
            let attachments = collect_attachments(&scanned_item.dir)?;
            initial.push((
                item.id.clone(),
                ChangeBody::Create {
                    item: snapshot_item(item)?,
                    attachments,
                },
            ));
        }
        Ok(initial)
    }

    fn locally_purged_batch_items(&self, batch: &RemoteBatch) -> Result<HashSet<String>> {
        let _guard = self.write_guard()?;
        if self.info().id != batch.library_id {
            return Err(CoreError::Corrupt(
                "同步期间图库身份发生变化，无法校验已清空条目".into(),
            ));
        }
        let store = open_existing_store(self, &batch.library_id)?;
        let mut purged = HashSet::new();
        for change in &batch.changes {
            if matches!(
                change.body,
                ChangeBody::Library { .. } | ChangeBody::Purge { .. }
            ) {
                continue;
            }
            match self.locate(&change.item_id) {
                Ok(_) => {}
                Err(CoreError::NotFound(_)) => {
                    if store.is_locally_purged(&change.item_id)? {
                        purged.insert(change.item_id.clone());
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(purged)
    }

    fn preflight_attachments(
        &self,
        storage: &dyn SyncStorage,
        batch: &RemoteBatch,
        budget: AttachmentBudget,
        usage: &mut purged::DownloadUsage,
        purged_items: &HashSet<String>,
    ) -> Result<PreflightOutcome> {
        let mut preflight = PreflightAttachments::default();
        let mixed_batch = batch.changes.iter().any(|change| {
            !matches!(change.body, ChangeBody::Purge { .. })
                && !purged_items.contains(&change.item_id)
        });
        // 先预检必须落盘的普通对象，再处理清空条目的恢复引用；不依赖批次内条目顺序。
        // 同一哈希即使也被已清空条目引用，仍先按普通对象下载一次并在后段复用去重。
        let mut ordered_changes: Vec<&SyncChange> = batch
            .changes
            .iter()
            .filter(|change| {
                !matches!(change.body, ChangeBody::Purge { .. })
                    && !purged_items.contains(&change.item_id)
            })
            .collect();
        ordered_changes.extend(batch.changes.iter().filter(|change| {
            !matches!(change.body, ChangeBody::Purge { .. })
                && purged_items.contains(&change.item_id)
        }));
        for change in ordered_changes {
            let purged_change = purged_items.contains(&change.item_id);
            for attachment in change.body.changed_attachments() {
                if preflight.bytes.contains_key(&attachment.sha256)
                    || preflight.failed.contains_key(&attachment.sha256)
                {
                    continue;
                }
                if let Some(bytes) = purged::cached_object(self.meta_path(), attachment)? {
                    preflight.bytes.insert(attachment.sha256.clone(), bytes);
                    continue;
                }
                if !usage.fits(budget, attachment.bytes) {
                    if purged_change && mixed_batch {
                        preflight.deferred.insert(attachment.sha256.clone());
                        continue;
                    }
                    return Ok(PreflightOutcome::Paused);
                }
                let remaining = budget.max_bytes.saturating_sub(usage.bytes);
                let att_key = format!("{ATTACHMENTS_PREFIX}{}", attachment.sha256);
                let attempt = storage.get_bounded_with_usage(&att_key, remaining);
                let consumed = attempt.bytes_read.min(remaining);
                let object = match attempt.outcome {
                    Ok(object) => object,
                    Err(error) => {
                        usage.record_download(consumed);
                        return Err(error);
                    }
                };
                match object {
                    BoundedObject::Missing => {
                        usage.record_download(consumed);
                        preflight
                            .failed
                            .insert(attachment.sha256.clone(), AttachmentPreflightFailure::Missing);
                    }
                    BoundedObject::TooLarge { .. } => {
                        usage.record_download(consumed);
                        preflight.failed.insert(
                            attachment.sha256.clone(),
                            AttachmentPreflightFailure::Invalid(attachment.path.clone()),
                        );
                    }
                    BoundedObject::Deferred { .. } => {
                        usage.record_download(consumed);
                        if purged_change && mixed_batch {
                            preflight.deferred.insert(attachment.sha256.clone());
                            continue;
                        }
                        return Ok(PreflightOutcome::Paused);
                    }
                    BoundedObject::Found(bytes) => {
                        usage.record_download(consumed);
                        if bytes.len() as u64 != attachment.bytes
                            || sha256_hex(&bytes) != attachment.sha256
                        {
                            preflight.failed.insert(
                                attachment.sha256.clone(),
                                AttachmentPreflightFailure::Invalid(attachment.path.clone()),
                            );
                        } else {
                            preflight.bytes.insert(attachment.sha256.clone(), bytes);
                        }
                    }
                }
            }
        }
        Ok(PreflightOutcome::Ready(preflight))
    }

    fn preflight_purged_recovery(
        &self,
        storage: &dyn SyncStorage,
        batch: &RemoteBatch,
        preflight: &PreflightAttachments,
        budget: AttachmentBudget,
        usage: &mut purged::DownloadUsage,
    ) -> Result<bool> {
        let (recovery, defer_on_budget) = {
            let _guard = self.write_guard()?;
            if self.info().id != batch.library_id {
                return Err(CoreError::Corrupt("同步期间图库身份发生变化，无法保存恢复原件".into()));
            }
            let store = open_existing_store(self, &batch.library_id)?;
            let mut recovery = Vec::new();
            for change in &batch.changes {
                if matches!(
                    change.body,
                    ChangeBody::Library { .. } | ChangeBody::Purge { .. }
                ) {
                    continue;
                }
                match self.locate(&change.item_id) {
                    Ok(_) => {}
                    Err(CoreError::NotFound(_)) => {
                        if store.is_locally_purged(&change.item_id)? {
                            recovery.push(change);
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
            // 批次里还有普通/图库等可落盘变更时，预算不足的恢复改为持久待补，
            // 让普通对象先落盘并推进游标；纯恢复批次仍保留分段暂停语义。
            let defer_on_budget = recovery.len() < batch.changes.len();
            (recovery, defer_on_budget)
        };
        for change in recovery {
            // 网络读不持图库写锁；清单在所有已确认对象落盘后提交。
            if matches!(
                purged::preserve(
                    self.meta_path(),
                    storage,
                    change,
                    preflight,
                    budget,
                    usage,
                    defer_on_budget,
                )?,
                purged::PreserveStatus::Pending
            ) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn purged_recovery_ready(&self, store: &SyncStore, change: &SyncChange) -> Result<bool> {
        if !store.is_locally_purged(&change.item_id)? {
            return Ok(false);
        }
        if purged::receipt_attachments(self.meta_path(), change)?.is_none() {
            // 预检后用户仍可以清空回收站；下轮补存原件，当前批次不推进。
            return Err(CoreError::Locked("条目在同步期间清空，需重试保存对端原件".into()));
        }
        Ok(true)
    }

    fn acknowledge_purged_change(
        &self,
        store: &SyncStore,
        batch: &RemoteBatch,
        change: &SyncChange,
    ) -> Result<bool> {
        if !self.purged_recovery_ready(store, change)? {
            return Ok(false);
        }
        let attachments = purged::receipt_attachments(self.meta_path(), change)?
            .ok_or_else(|| CoreError::Corrupt("原稿落盘后缺少恢复清单".into()))?;
        // 纯删除回执不带原件，不替换已经保全的上一份正文与配图。
        let head = (!attachments.is_empty()).then(|| PurgedRecoveryHead {
            seq: batch.seq,
            change_id: change.change_id.clone(),
        });
        store.acknowledge_local_purge(&change.item_id, &batch.device_id, head)?;
        Ok(true)
    }

    fn batch_prerequisites_ready(&self, store: &SyncStore, batch: &RemoteBatch) -> Result<bool> {
        let mut created_in_batch: HashSet<&str> = HashSet::new();
        for change in &batch.changes {
            match &change.body {
                ChangeBody::Create { .. } => {
                    created_in_batch.insert(change.item_id.as_str());
                }
                ChangeBody::Update { .. } => {
                    if created_in_batch.contains(change.item_id.as_str()) {
                        continue;
                    }
                    match self.locate(&change.item_id) {
                        Ok(_) => {}
                        Err(CoreError::NotFound(_)) => {
                            if !self.purged_recovery_ready(store, change)? {
                                return Ok(false);
                            }
                        }
                        Err(error) => return Err(error),
                    }
                }
                ChangeBody::Library { .. } | ChangeBody::Purge { .. } => {}
            }
        }
        Ok(true)
    }

    fn apply_remote_batch(
        &self,
        guard: &WriteTxn<'_>,
        store: &SyncStore,
        batch: &RemoteBatch,
        preflight: &PreflightAttachments,
    ) -> Result<BatchApplyReport> {
        let mut report = BatchApplyReport::default();
        for change in &batch.changes {
            match &change.body {
                ChangeBody::Create { item, attachments } => {
                    let parsed: ItemJson =
                        serde_json::from_value(item.clone()).map_err(|error| {
                            CoreError::Corrupt(format!("条目快照无法解析：{error}"))
                        })?;
                    if parsed.schema_version > MAX_ITEM_SCHEMA_VERSION {
                        return Err(CoreError::Unsupported(format!(
                            "条目 schema_version={} 高于本机支持的 {}",
                            parsed.schema_version, MAX_ITEM_SCHEMA_VERSION
                        )));
                    }
                    self.apply_remote_create(
                        store,
                        batch,
                        change,
                        parsed,
                        attachments,
                        preflight,
                        &mut report,
                    )?;
                }
                ChangeBody::Update {
                    fields,
                    base,
                    attachments,
                } => {
                    self.apply_remote_update(
                        store,
                        batch,
                        change,
                        fields,
                        base,
                        attachments,
                        preflight,
                        &mut report,
                    )?;
                }
                ChangeBody::Library { config } => {
                    self.apply_remote_library(guard, store, config, &mut report)?;
                }
                ChangeBody::Purge {
                    operation_id,
                    item_ids,
                } => {
                    self.apply_remote_purge(store, change, operation_id, item_ids, &mut report)?;
                }
            }
            report.changes += 1;
        }
        Ok(report)
    }

    fn apply_remote_create(
        &self,
        store: &SyncStore,
        batch: &RemoteBatch,
        change: &SyncChange,
        mut item: ItemJson,
        attachments: &[AttachmentRef],
        preflight: &PreflightAttachments,
        report: &mut BatchApplyReport,
    ) -> Result<()> {
        // 远端创建快照也只接受共享内容身份；本机路径/未下载视频状态一律不落到本机条目。
        item.source_path = None;
        item.quiet_doc = None;
        item.video_file = None;
        item.live_photo_video = None;
        for video in &mut item.videos {
            video.file = None;
            video.bytes = 0;
        }
        let item_id = change.item_id.clone();
        match self.locate(&item_id) {
            Ok(located) => {
                if store
                    .get_baseline(&item_id)?
                    .and_then(|baseline| baseline.create_stamp)
                    .as_deref()
                    == Some(change.change_id.as_str())
                {
                    return Ok(());
                }
                for attachment in attachments {
                    preflight.get_or_error(attachment)?;
                }
                let incoming_base = ChangeBase::default();
                let existing_baseline_attachments = store
                    .get_baseline(&item_id)?
                    .map(|baseline| baseline.attachments)
                    .unwrap_or_default();
                protect_pending_recovery(store, &item_id, &existing_baseline_attachments)?;
                let attachment_outcome = write_update_attachments(
                    &located.dir,
                    attachments,
                    &preflight.bytes,
                    &[],
                    &incoming_base,
                )?;
                let mut fields = ChangeFields {
                    title: Some(FieldChange {
                        value: TitleValue::plain(item.title.clone()),
                        base_version: None,
                    }),
                    tags: Some(FieldChange {
                        value: item.tags.clone(),
                        base_version: None,
                    }),
                    deleted_at: Some(FieldChange {
                        value: item.deleted_at.clone(),
                        base_version: None,
                    }),
                    ..ChangeFields::default()
                };
                for key in SYNCED_FIELDS {
                    fields.extra.insert(
                        (*key).to_string(),
                        FieldChange {
                            value: synced_field_value(&item, key)?,
                            base_version: None,
                        },
                    );
                }
                let mut local = read_item_json(&located.dir)?;
                let base = store
                    .get_baseline(&item_id)?
                    .unwrap_or_else(|| BaselineItem::from_local_item(&local));
                let local_title = local_title_value(store, &item_id, &local, &base)?;
                let local_attachment_draft = has_pending_attachment_draft(store, &item_id)?;
                let (mut new_base, changed, conflicts, local_title_after) = apply_fields(
                    base,
                    &mut local,
                    &fields,
                    &ChangeBase::default(),
                    &change.change_id,
                    &local_title,
                    local_attachment_draft,
                )?;
                merge_baseline_attachments(&mut new_base.attachments, &attachment_outcome.baseline);
                let attachments_changed = attachment_outcome.changed;
                if changed || attachments_changed {
                    self.persist_item_update(&item_id, &located, &mut local, attachments_changed)?;
                }
                store.put_baseline(&item_id, &new_base)?;
                let item_dir = self.locate(&item_id)?.dir;
                let scanned = if attachments_changed {
                    Some(collect_attachments(&item_dir)?)
                } else {
                    None
                };
                recompute_pending_after_remote(
                    store,
                    &local,
                    &item_dir,
                    scanned,
                    Some(&local_title_after),
                )?;
                report.items_updated += 1;
                report.conflicts += conflicts;
                Ok(())
            }
            Err(CoreError::NotFound(_)) => {
                if self.acknowledge_purged_change(store, batch, change)? {
                    return Ok(());
                }
                let trashed = item.deleted_at.is_some();
                let target = if trashed {
                    self.meta_path().join("trash").join(&item_id)
                } else {
                    canonical_dir(self.root(), &item)?
                };
                let was_dirty = self.mark_dirty()?;
                let staged = StagedItem::new(self.meta_path(), &item_id, "sync-create")?;
                let result = (|| -> Result<()> {
                    let payload = staged.payload().to_path_buf();
                    for attachment in attachments {
                        let bytes = preflight.get_or_error(attachment)?;
                        let destination = safe_join(&payload, &attachment.path)?;
                        atomic_write(&destination, bytes)?;
                    }
                    write_item_json(&payload, &item)?;
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    if target.exists() {
                        return Err(CoreError::Locked(format!(
                            "同步目标条目目录已存在：{}",
                            target.display()
                        )));
                    }
                    staged.publish(&target)?;
                    let db = self.db()?;
                    db.upsert_recovered_item(&item, &target, trashed)?;
                    Ok(())
                })();
                let finish = self.finish_mutation(was_dirty);
                result?;
                finish?;

                let baseline =
                    BaselineItem::from_item_full(&item, &change.change_id, attachments.to_vec())?;
                store.put_baseline(&item_id, &baseline)?;
                recompute_pending(store, &item, &target, None, None)?;
                report.items_created += 1;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn apply_remote_update(
        &self,
        store: &SyncStore,
        batch: &RemoteBatch,
        change: &SyncChange,
        fields: &ChangeFields,
        change_base: &ChangeBase,
        attachments: &[AttachmentRef],
        preflight: &PreflightAttachments,
        report: &mut BatchApplyReport,
    ) -> Result<()> {
        let item_id = change.item_id.clone();
        let located = match self.locate(&item_id) {
            Ok(located) => located,
            Err(error @ CoreError::NotFound(_)) => {
                if self.acknowledge_purged_change(store, batch, change)? {
                    return Ok(());
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let mut item = read_item_json(&located.dir)?;
        let base = store
            .get_baseline(&item_id)?
            .unwrap_or_else(|| BaselineItem::from_local_item(&item));
        let baseline_attachments_before = base.attachments.clone();
        let local_title = local_title_value(store, &item_id, &item, &base)?;
        let local_attachment_draft = has_pending_attachment_draft(store, &item_id)?;
        let (mut new_base, changed, mut conflicts, local_title_after) = apply_fields(
            base,
            &mut item,
            fields,
            change_base,
            &change.change_id,
            &local_title,
            local_attachment_draft,
        )?;
        let mut attachments_changed = false;
        if !attachments.is_empty() {
            for attachment in attachments {
                preflight.get_or_error(attachment)?;
            }
            // 先持久化离线稿的完整同版引用，再允许远端附件覆盖本地文件；
            // 保稿写入失败时保留本地修改并让同步报错重试。
            protect_pending_recovery(store, &item_id, &baseline_attachments_before)?;
            let outcome = write_update_attachments(
                &located.dir,
                attachments,
                &preflight.bytes,
                &new_base.attachments,
                change_base,
            )?;
            attachments_changed = outcome.changed;
            conflicts += outcome.conflicts;
            merge_baseline_attachments(&mut new_base.attachments, &outcome.baseline);
        }
        if changed || attachments_changed {
            self.persist_item_update(&item_id, &located, &mut item, attachments_changed)?;
        }
        store.put_baseline(&item_id, &new_base)?;
        // 恢复/删除可能把条目在回收站目录与正式目录间移动，落盘后重新取得当前目录。
        let item_dir = self.locate(&item_id)?.dir;
        // 附件批次重放时，正文可能已对齐、备份却尚未进入待发。
        let scanned = if !attachments.is_empty() {
            Some(collect_attachments(&item_dir)?)
        } else {
            None
        };
        recompute_pending_after_remote(
            store,
            &item,
            &item_dir,
            scanned,
            Some(&local_title_after),
        )?;
        report.items_updated += 1;
        report.conflicts += conflicts;
        Ok(())
    }

    fn apply_remote_purge(
        &self,
        store: &SyncStore,
        change: &SyncChange,
        operation_id: &str,
        item_ids: &[String],
        _report: &mut BatchApplyReport,
    ) -> Result<()> {
        if change.item_id != PURGE_ITEM_ID {
            return Err(CoreError::Corrupt("清空操作保留 ID 错误".to_string()));
        }
        let mut ids = item_ids.to_vec();
        ids.sort();
        ids.dedup();
        let was_dirty = self.mark_dirty()?;
        let mut result = Ok(());
        for id in &ids {
            let outcome = (|| -> Result<()> {
                let located = match self.locate(id) {
                    Ok(located) => Some(located),
                    Err(CoreError::NotFound(_)) => None,
                    Err(error) => return Err(error),
                };
                // 先保留本机未同步草稿，再标记/确认清空；保存失败时保持原条目。
                if let Some(located) = &located
                    && store.get_pending(id)?.is_some()
                {
                    purged::preserve_conflict_draft(
                        self.meta_path(),
                        operation_id,
                        id,
                        &located.dir,
                    )
                    .map_err(|error| {
                        CoreError::Io(std::io::Error::other(format!(
                            "清空前保留本机未同步修改失败，已保留原条目，请重试：{error}"
                        )))
                    })?;
                }
                let row = { self.db()?.row(id)? };
                if let Some(row) = &row {
                    store.mark_local_purge_at(id, row.added_at)?;
                } else {
                    store.mark_local_purge(id)?;
                }
                let trash_path = self.meta_path().join("trash").join(id);
                let canonical_path = row
                    .as_ref()
                    .map(|row| crate::util::item_dir(self.root(), row.added_at, id));
                let residue_path = self.purge_residue_dir().join(id);
                let residue_exists = path_exists_strict(&residue_path)?;
                let trash_exists = path_exists_strict(&trash_path)?;
                let canonical_exists = match &canonical_path {
                    Some(path) => path_exists_strict(path)?,
                    None => false,
                };
                if residue_exists {
                    if trash_exists || canonical_exists {
                        return Err(CoreError::Corrupt(format!(
                            "清空隔离残料与可见条目同时存在，已保留原条目：{id}"
                        )));
                    }
                    if row.is_some() {
                        self.db()?.delete(id)?;
                    }
                    let _ = fs::remove_dir_all(&residue_path);
                } else if located.is_some() {
                    let Some(canonical_path) = canonical_path.as_deref() else {
                        return Err(CoreError::Corrupt(format!(
                            "清空条目缺少索引行，无法定位规范目录：{id}"
                        )));
                    };
                    let residue =
                        self.commit_visible_purge_to_residue(id, canonical_path, &trash_path)?;
                    if row.is_some() {
                        self.db()?.delete(id)?;
                    }
                    let _ = fs::remove_dir_all(&residue);
                } else if row.is_some() {
                    // 只有索引行而没有任何可见目录/隔离残料：不碰旧残缺目录，只清索引行与同步记录。
                    self.db()?.delete(id)?;
                }
                store.delete_pending(id)?;
                store.clear_blocked(id)?;
                store.clear_dirty(id)?;
                let removed = vec![id.clone()];
                store.remove_purge_ids_from_pending(&removed)?;
                Ok(())
            })();
            if let Err(error) = outcome {
                result = Err(error);
                break;
            }
        }
        if result.is_ok() {
            self.finish_mutation(was_dirty)?;
            self.cleanup_purge_residues();
        }
        result
    }

    fn apply_remote_library(
        &self,
        guard: &WriteTxn<'_>,
        store: &SyncStore,
        config: &LibraryConfig,
        report: &mut BatchApplyReport,
    ) -> Result<()> {
        let previous = store.library_config_baseline()?.unwrap_or_default();
        let mut clean = config.accepted_config(&previous)?;
        self.apply_synced_library_config(guard, &clean, &previous)?;
        clean.deleted_folders.clear();
        let json = serde_json::to_string(&clean)
            .map_err(|error| CoreError::Corrupt(format!("图库配置序列化失败：{error}")))?;
        store.set_meta(LIBRARY_CONFIG_BASE, &json)?;
        crate::sync::record_library_change(self)?;
        report.items_updated += 1;
        Ok(())
    }

    fn persist_item_update(
        &self,
        item_id: &str,
        located: &Located,
        item: &mut ItemJson,
        attachments_changed: bool,
    ) -> Result<()> {
        let target_trashed = item.deleted_at.is_some();
        let target = if target_trashed {
            self.meta_path().join("trash").join(item_id)
        } else {
            canonical_dir(self.root(), item)?
        };
        let need_move = target != located.dir;
        let was_dirty = self.mark_dirty()?;
        let mut moved = false;
        let result = (|| -> Result<()> {
            if need_move {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                if target.exists() {
                    return Err(CoreError::Locked(format!(
                        "同步目标条目目录已存在：{}",
                        target.display()
                    )));
                }
                fs::rename(&located.dir, &target)?;
                moved = true;
            }
            let destination = if need_move {
                target.as_path()
            } else {
                located.dir.as_path()
            };
            write_item_json(destination, item)?;
            let db = self.db()?;
            if attachments_changed || db.row(item_id)?.is_none() {
                db.upsert_recovered_item(item, destination, target_trashed)?;
            } else {
                db.update_fields(item, target_trashed)?;
            }
            Ok(())
        })();
        if result.is_err() && moved {
            let _ = fs::rename(&target, &located.dir);
        }
        let finish = self.finish_mutation(was_dirty);
        result?;
        finish
    }
}

fn ensure_remote_library(
    storage: &dyn SyncStorage,
    library_id: &str,
    allow_create: bool,
    protocol: u32,
) -> Result<()> {
    match storage.get(LIBRARY_KEY)? {
        Some(bytes) => {
            let header: RemoteLibrary = serde_json::from_slice(&bytes)
                .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
            validate_remote_library(&header, library_id, protocol)
        }
        None => {
            if !allow_create {
                return Ok(());
            }
            if !protocol_supported(protocol) {
                return Err(CoreError::Unsupported(format!(
                    "不支持的同步协议版本：{protocol}"
                )));
            }
            let header = RemoteLibrary {
                protocol,
                library_id: library_id.to_string(),
            };
            let bytes = serde_json::to_vec_pretty(&header)
                .map_err(|error| CoreError::Corrupt(format!("远端库头序列化失败：{error}")))?;
            match storage.put_if_version(LIBRARY_KEY, &bytes, None)? {
                ConditionalPut::Written { .. } => Ok(()),
                ConditionalPut::Conflict => {
                    // 另一设备先完成库头初始化：重新读取并校验库身份/协议版本，绝不覆盖。
                    let existing = storage.get(LIBRARY_KEY)?.ok_or_else(|| {
                        CoreError::Corrupt("远端库头条件初始化冲突但无法读回现有库头".to_string())
                    })?;
                    let header: RemoteLibrary = serde_json::from_slice(&existing)
                        .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
                    validate_remote_library(&header, library_id, protocol)
                }
            }
        }
    }
}

fn verify_published_batch(key: &str, bytes: &[u8], expected: &RemoteBatch) -> Result<()> {
    let actual: RemoteBatch = serde_json::from_slice(bytes)
        .map_err(|error| CoreError::Corrupt(format!("批次解析失败：{error}")))?;
    if actual != *expected {
        return Err(CoreError::Corrupt(format!(
            "远端同序号批次内容不一致：{key}"
        )));
    }
    Ok(())
}

fn progress_device_id(key: &str) -> Result<&str> {
    let (device, file) = key
        .strip_prefix(DEVICES_PREFIX)
        .and_then(|rest| rest.split_once('/'))
        .ok_or_else(|| CoreError::Corrupt(format!("远端设备键结构非法：{key}")))?;
    if file != PROGRESS_FILE {
        return Err(CoreError::Corrupt(format!("远端设备键结构非法：{key}")));
    }
    validate_device_id(device)?;
    Ok(device)
}

fn read_device_progress(
    storage: &dyn SyncStorage,
    key: &str,
    device_id: &str,
    library_id: &str,
    protocol: u32,
) -> Result<Option<DeviceProgress>> {
    let Some(bytes) = storage.get(key)? else {
        return Ok(None);
    };
    let progress: DeviceProgress = serde_json::from_slice(&bytes)
        .map_err(|error| CoreError::Corrupt(format!("远端设备进度损坏：{error}")))?;
    validate_device_progress(&progress, device_id, library_id, protocol)?;
    Ok(Some(progress))
}

fn publish_progress(
    storage: &dyn SyncStorage,
    library_id: &str,
    device_id: &str,
    seq: u64,
    protocol: u32,
) -> Result<()> {
    let key = progress_key(device_id);
    if let Some(existing) = read_device_progress(storage, &key, device_id, library_id, protocol)? {
        if existing.latest_seq == seq {
            return Ok(());
        }
        if existing.latest_seq > seq {
            return Err(CoreError::Corrupt(format!(
                "远端设备进度 {} 领先于本机待发布批次 {}",
                existing.latest_seq, seq
            )));
        }
    }
    let progress = DeviceProgress {
        protocol,
        library_id: library_id.to_string(),
        device_id: device_id.to_string(),
        latest_seq: seq,
    };
    let bytes = serde_json::to_vec_pretty(&progress)
        .map_err(|error| CoreError::Corrupt(format!("设备进度序列化失败：{error}")))?;
    storage.put(&key, &bytes)
}

fn progress_key(device_id: &str) -> String {
    format!("{DEVICES_PREFIX}{device_id}/{PROGRESS_FILE}")
}

fn batch_key(device_id: &str, seq: u64) -> String {
    format!("{BATCHES_PREFIX}{device_id}/{seq}.json")
}

/// 远端附件即将覆盖本地文件前，先把已有待发离线稿的完整同版引用持久化。
/// 写入失败时不覆盖本地文件，待发戳保持不变，重试不会产生重复变更。
fn protect_pending_recovery(
    store: &SyncStore,
    item_id: &str,
    baseline_attachments: &[AttachmentRef],
) -> Result<()> {
    let Some(mut pending) = store.get_pending(item_id)? else {
        return Ok(());
    };
    let ChangeBody::Update {
        base, attachments, ..
    } = &mut pending.body
    else {
        return Ok(());
    };
    let mut recovery = base
        .recovery_attachments
        .clone()
        .unwrap_or_else(|| baseline_attachments.to_vec());
    merge_baseline_attachments(&mut recovery, attachments);
    base.recovery_attachments = (!recovery.is_empty()).then_some(recovery);
    store.put_pending(item_id, &pending)
}

fn path_exists_strict(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// 旧本地状态没有记录规范目录时间时，有界扫描年/月目录查找同名条目残留。
fn canonical_residue_ids(root: &Path, wanted: &BTreeSet<String>) -> Result<HashSet<String>> {
    let mut found = HashSet::new();
    for year in fs::read_dir(root)? {
        let year = year?;
        let name = year.file_name().to_string_lossy().to_string();
        if name.len() != 4 || !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if !year.file_type()?.is_dir() {
            continue;
        }
        for month in fs::read_dir(year.path())? {
            let month = month?;
            if !month.file_type()?.is_dir() {
                continue;
            }
            for entry in fs::read_dir(month.path())? {
                let entry = entry?;
                if let Ok(name) = entry.file_name().into_string()
                    && wanted.contains(&name)
                {
                    found.insert(name);
                }
            }
        }
    }
    Ok(found)
}

fn prepare_pending_change(
    store: &SyncStore,
    item_id: &str,
    pending: PendingChange,
) -> Result<SyncChange> {
    let mut body = pending.body;
    if let ChangeBody::Purge {
        operation_id,
        item_ids,
    } = &mut body
    {
        *operation_id = pending.stamp.clone();
        item_ids.sort();
        item_ids.dedup();
        return Ok(SyncChange {
            change_id: pending.stamp,
            item_id: PURGE_ITEM_ID.to_owned(),
            device_version: pending.device_version,
            body,
        });
    }
    let needs_recovery = body.needs_recovery_refs();
    if let ChangeBody::Update {
        base, attachments, ..
    } = &mut body
    {
        if needs_recovery {
            // 优先使用待发时已落盘的离线稿同版引用，不能用拉取后的基线替换它；
            // 旧持久状态没有该字段时才回退到当前基线与增量合并。
            let mut recovery = match &base.recovery_attachments {
                Some(saved) => saved.clone(),
                None => store.get_baseline(item_id)?.unwrap_or_default().attachments,
            };
            merge_baseline_attachments(&mut recovery, attachments);
            base.recovery_attachments = (!recovery.is_empty()).then_some(recovery);
        } else {
            // 纯移入回收站不携带恢复引用，不替换已经保全的原稿。
            base.recovery_attachments = None;
        }
    }
    Ok(SyncChange {
        change_id: pending.stamp,
        item_id: item_id.to_owned(),
        device_version: pending.device_version,
        body,
    })
}

fn collect_batch_attachments(batch: &RemoteBatch) -> Vec<AttachmentRef> {
    let mut unique: BTreeMap<String, AttachmentRef> = BTreeMap::new();
    for change in &batch.changes {
        for attachment in change.body.changed_attachments() {
            unique
                .entry(attachment.sha256.clone())
                .or_insert_with(|| attachment.clone());
        }
    }
    unique.into_values().collect()
}

fn find_attachment_source(batch: &RemoteBatch, sha256: &str) -> Option<(String, String)> {
    for change in &batch.changes {
        if let Some(attachment) = change
            .body
            .changed_attachments()
            .iter()
            .find(|file| file.sha256 == sha256)
        {
            return Some((change.item_id.clone(), attachment.path.clone()));
        }
    }
    None
}

fn safe_join(root: &Path, rel: &str) -> Result<std::path::PathBuf> {
    validate_attachment_path(rel)?;
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
    }
    Ok(path)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(Sha256::digest(bytes).as_slice())
}

fn attachment_matches(bytes: &[u8], attachment: &AttachmentRef) -> bool {
    bytes.len() as u64 == attachment.bytes && sha256_hex(bytes) == attachment.sha256
}


fn attachment_local_bytes(
    ff: &Fullfold,
    batch: &RemoteBatch,
    attachment: &AttachmentRef,
) -> Result<Option<Vec<u8>>> {
    let (item_id, rel_path) = find_attachment_source(batch, &attachment.sha256).ok_or_else(|| {
        CoreError::Corrupt(format!(
            "批次引用的附件缺少来源：{}",
            attachment.sha256
        ))
    })?;
    let located = match ff.locate(&item_id) {
        Ok(located) => located,
        Err(CoreError::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let local_path = safe_join(&located.dir, &rel_path)?;
    let file = match fs::File::open(&local_path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if file.metadata()?.len() != attachment.bytes {
        return Ok(None);
    }
    let read_limit = attachment.bytes + 1;
    let mut bytes = Vec::with_capacity(read_limit as usize);
    file.take(read_limit).read_to_end(&mut bytes)?;
    Ok(attachment_matches(&bytes, attachment).then_some(bytes))
}

fn record_inflight_upload(
    ff: &Fullfold,
    library_id: &str,
    seq: u64,
    batch: &RemoteBatch,
    sha256: &str,
) -> Result<()> {
    let _guard = ff.write_guard()?;
    let current_id = ff.info().id;
    if current_id != library_id {
        return Err(CoreError::Corrupt(
            "同步期间图库身份发生变化，已中止本次推送".to_string(),
        ));
    }
    let store = open_existing_store(ff, &current_id)?;
    match store.get_inflight()? {
        Some(restored) if restored.seq == seq && restored.batch == *batch => {}
        _ => {
            return Err(CoreError::Locked(
                "同步进行中批次在传输期间发生变化".to_string(),
            ));
        }
    }
    store.mark_inflight_uploaded(sha256)
}

fn pending_library_change(
    store: &SyncStore,
    current: &LibraryConfig,
    clean_base: &LibraryConfig,
) -> Result<Option<PendingChange>> {
    let folder_id = |value: &serde_json::Value| {
        value
            .get("id")
            .and_then(|id| id.as_str())
            .map(str::to_string)
    };
    let current_ids: HashSet<String> = current.folders.iter().filter_map(folder_id).collect();
    let mut deleted_folders = Vec::new();
    for value in &clean_base.folders {
        if let Some(id) = folder_id(value)
            && !current_ids.contains(&id)
        {
            deleted_folders.push(id);
        }
    }
    if clean_base == current && deleted_folders.is_empty() {
        return Ok(None);
    }
    let mut config = current.clone();
    config.deleted_folders = deleted_folders;
    config.mark_tag_base(Some(clean_base));
    let existing = store.get_pending(LIBRARY_ITEM_ID)?;
    let (stamp, device_version) = match existing {
        Some(pending) => (pending.stamp, pending.device_version),
        None => store.allocate_stamp()?,
    };
    Ok(Some(PendingChange {
        stamp,
        device_version,
        body: ChangeBody::Library { config },
    }))
}

fn local_title_value(
    store: &SyncStore,
    item_id: &str,
    item: &ItemJson,
    base: &BaselineItem,
) -> Result<TitleValue> {
    if item.title == base.title {
        return Ok(TitleValue {
            text: base.title.clone(),
            conflict: base.title_conflict.clone(),
        });
    }
    if let Some(pending) = store.get_pending(item_id)?
        && let ChangeBody::Update { fields, .. } = &pending.body
        && let Some(title) = &fields.title
        && title.value.text == item.title
    {
        return Ok(title.value.clone());
    }
    Ok(TitleValue::plain(item.title.clone()))
}

fn has_pending_attachment_draft(store: &SyncStore, item_id: &str) -> Result<bool> {
    Ok(match store.get_pending(item_id)? {
        Some(pending) => match pending.body {
            ChangeBody::Update { attachments, .. } => !attachments.is_empty(),
            ChangeBody::Create { .. } => true,
            ChangeBody::Library { .. } | ChangeBody::Purge { .. } => false,
        },
        None => false,
    })
}

fn apply_fields(
    mut base: BaselineItem,
    item: &mut ItemJson,
    fields: &ChangeFields,
    change_base: &ChangeBase,
    stamp: &str,
    local_title: &TitleValue,
    local_attachment_draft: bool,
) -> Result<(BaselineItem, bool, usize, TitleValue)> {
    let mut changed = false;
    let mut conflicts = 0usize;

    let local_title_dirty = item.title != base.title;
    let local_tags_dirty = normalize_tags(&item.tags) != base.tags;
    let mut extra_dirty = false;
    let mut extra_concurrent = false;
    for key in SYNCED_FIELDS {
        let local_value = synced_field_value(item, key)?;
        if base.fields.get(*key) != Some(&local_value) {
            extra_dirty = true;
        }
        if change_base.fields.get(*key) != base.field_versions.get(*key) {
            extra_concurrent = true;
        }
    }
    let local_has_draft = local_title_dirty || local_tags_dirty || extra_dirty;
    let content_concurrent = change_base.title_version != base.title_version
        || change_base.tags_version != base.tags_version
        || extra_concurrent;
    let mut local_title_after = local_title.clone();

    if let Some(title_change) = &fields.title {
        let remote_value = &title_change.value;
        let base_match = title_change.base_version == base.title_version;
        let next = if local_title.text == remote_value.text {
            remote_value.clone()
        } else if base_match && !local_title_dirty {
            remote_value.clone()
        } else {
            conflicts += 1;
            merge_title_values(local_title, remote_value)
        };
        if next.text != item.title {
            item.title = next.text.clone();
            changed = true;
        }
        base.title = remote_value.text.clone();
        base.title_conflict = remote_value.conflict.clone();
        base.title_version = Some(stamp.to_string());
        local_title_after = next;
    }

    if let Some(tags_change) = &fields.tags {
        let local_value = normalize_tags(&item.tags);
        let remote_value = normalize_tags(&tags_change.value);
        let base_match = tags_change.base_version == base.tags_version;
        let next = if local_value == remote_value {
            remote_value
        } else if base_match && !local_tags_dirty {
            remote_value
        } else {
            conflicts += 1;
            merge_tags_conflict(&local_value, &remote_value)
        };
        if next != item.tags {
            item.tags = next;
            changed = true;
        }
        base.tags = normalize_tags(&tags_change.value);
        base.tags_version = Some(stamp.to_string());
    }

    for (key, field_change) in &fields.extra {
        let remote_value = canonical_synced_field(key, field_change.value.clone())?;
        let local_value = synced_field_value(item, key)?;
        let local_dirty = base.fields.get(key) != Some(&local_value);
        let base_match = field_change.base_version == base.field_versions.get(key).cloned()
            && change_base.fields.get(key) == base.field_versions.get(key);
        let (next, conflicted) = if local_value == remote_value {
            (remote_value.clone(), false)
        } else if base_match && !local_dirty {
            (remote_value.clone(), false)
        } else {
            merge_synced_conflict(key, &local_value, &remote_value)?
        };
        if conflicted {
            conflicts += 1;
        }
        if next != local_value {
            apply_synced_field(item, key, &next)?;
            changed = true;
        }
        base.fields.insert(key.clone(), remote_value);
        base.field_versions.insert(key.clone(), stamp.to_string());
    }

    if let Some(deleted_change) = &fields.deleted_at {
        let local_value = item.deleted_at.clone();
        let remote_value = deleted_change.value.clone();
        let base_match = deleted_change.base_version == base.deleted_version;
        let local_deleted_dirty = local_value != base.deleted_at;
        let next = if local_value == remote_value {
            remote_value
        } else if base_match && !local_deleted_dirty {
            if remote_value.is_some()
                && (local_has_draft || content_concurrent || local_attachment_draft)
            {
                conflicts += 1;
                None
            } else {
                remote_value.clone()
            }
        } else {
            conflicts += 1;
            merge_deleted_conflict(&local_value, &remote_value)
        };
        if next != item.deleted_at {
            item.deleted_at = next;
            changed = true;
        }
        base.deleted_at = deleted_change.value.clone();
        base.deleted_version = Some(stamp.to_string());
    }

    Ok((base, changed, conflicts, local_title_after))
}

struct AttachmentUpdateOutcome {
    changed: bool,
    conflicts: usize,
    baseline: Vec<AttachmentRef>,
}

/// 应用远端新增/替换附件：若本机同路径有未同步草稿，或写入方基线与本机基线分叉，
/// 则保留双方内容。标准路径与冲突副本按内容哈希确定性择一（较小哈希为标准正文），
/// 因此多端无论以何种顺序应用同一组批次都会收敛到相同的路径与字节；尚未同步的本地草稿
/// 仍不提前记入基线，从而继续作为待发附件上传。
fn write_update_attachments(
    item_dir: &Path,
    attachments: &[AttachmentRef],
    attachment_bytes: &BTreeMap<String, Vec<u8>>,
    baseline: &[AttachmentRef],
    change_base: &ChangeBase,
) -> Result<AttachmentUpdateOutcome> {
    let mut changed = false;
    let mut conflicts = 0usize;
    let mut baseline_updates = Vec::new();
    for attachment in attachments {
        validate_attachment_path(&attachment.path)?;
        validate_sha256(&attachment.sha256)?;
        let bytes = attachment_bytes
            .get(&attachment.sha256)
            .ok_or_else(|| CoreError::Corrupt(format!("缺少已校验附件：{}", attachment.path)))?;
        let destination = safe_join(item_dir, &attachment.path)?;
        let local_bytes = if destination.exists() {
            Some(fs::read(&destination)?)
        } else {
            None
        };
        let local_sha = local_bytes.as_ref().map(|bytes| sha256_hex(bytes));
        let known = baseline.iter().find(|entry| entry.path == attachment.path);
        let known_sha = known.map(|entry| entry.sha256.as_str());
        let local_modified = local_sha
            .as_deref()
            .is_some_and(|sha| known_sha != Some(sha));
        let base_diverged = change_base
            .attachments
            .get(&attachment.path)
            .map(String::as_str)
            != known_sha;
        if local_sha.as_deref() == Some(attachment.sha256.as_str()) {
            // 上次可能已换好正文、尚未归档。补做索引和待发附件扫描。
            changed |= known_sha != Some(attachment.sha256.as_str());
            baseline_updates.push(attachment.clone());
            continue;
        }
        if local_sha.is_none() || (!local_modified && !base_diverged) {
            atomic_write(&destination, bytes)?;
            baseline_updates.push(attachment.clone());
            changed = true;
            continue;
        }

        // 双方内容不同且存在并发/未同步修改：按确定性规则保留两份。
        conflicts += 1;
        changed = true;
        let local_bytes = local_bytes.as_ref().expect("local_sha implies local bytes");
        let local_sha = local_sha.expect("local_sha implies local bytes");
        let local_is_winner = local_sha.as_str() <= attachment.sha256.as_str();
        let (winner_sha, winner_bytes, winner_len, loser_sha, loser_bytes) = if local_is_winner {
            (
                local_sha.clone(),
                local_bytes.as_slice(),
                local_bytes.len() as u64,
                attachment.sha256.clone(),
                bytes.as_slice(),
            )
        } else {
            (
                attachment.sha256.clone(),
                bytes.as_slice(),
                bytes.len() as u64,
                local_sha.clone(),
                local_bytes.as_slice(),
            )
        };
        let conflict_path = conflict_attachment_path(item_dir, &attachment.path, &loser_sha)?;
        let conflict_dest = safe_join(item_dir, &conflict_path)?;
        let conflict_matches = conflict_dest.is_file()
            && fs::read(&conflict_dest).is_ok_and(|existing| existing == loser_bytes);
        if !conflict_matches {
            atomic_write(&conflict_dest, loser_bytes)?;
        }
        // 只有在冲突原稿可恢复后，才允许替换当前正文。
        if local_sha != winner_sha {
            atomic_write(&destination, winner_bytes)?;
        }
        let winner_is_local_draft = local_modified && winner_sha == local_sha;
        if !winner_is_local_draft {
            baseline_updates.push(AttachmentRef {
                path: attachment.path.clone(),
                sha256: winner_sha.clone(),
                bytes: winner_len,
            });
        }
        let loser_is_local_draft = local_modified && loser_sha == local_sha;
        if !loser_is_local_draft {
            baseline_updates.push(AttachmentRef {
                path: conflict_path,
                sha256: loser_sha.clone(),
                bytes: loser_bytes.len() as u64,
            });
        }
    }
    Ok(AttachmentUpdateOutcome {
        changed,
        conflicts,
        baseline: baseline_updates,
    })
}

fn conflict_attachment_path(item_dir: &Path, rel: &str, sha256: &str) -> Result<String> {
    let short = &sha256[..12.min(sha256.len())];
    let (parent, file_name) = match rel.rsplit_once('/') {
        Some((parent, name)) => (Some(parent), name),
        None => (None, rel),
    };
    let base = format!("conflict-{short}-{file_name}");
    let mut candidate = match parent {
        Some(parent) => format!("{parent}/{base}"),
        None => base,
    };
    let mut suffix = 1usize;
    while safe_join(item_dir, &candidate)?.exists()
        && sha256_hex(&fs::read(safe_join(item_dir, &candidate)?)?) != sha256
    {
        candidate = match parent {
            Some(parent) => format!("{parent}/conflict-{short}-{suffix}-{file_name}"),
            None => format!("conflict-{short}-{suffix}-{file_name}"),
        };
        suffix += 1;
    }
    Ok(candidate)
}

fn pending_after_baseline(
    store: &SyncStore,
    item: &ItemJson,
    baseline: &BaselineItem,
) -> Result<Option<PendingChange>> {
    let tags = normalize_tags(&item.tags);
    let mut fields = ChangeFields::default();
    if item.title != baseline.title {
        fields.title = Some(FieldChange {
            value: TitleValue::plain(item.title.clone()),
            base_version: baseline.title_version.clone(),
        });
    }
    if tags != baseline.tags {
        fields.tags = Some(FieldChange {
            value: tags,
            base_version: baseline.tags_version.clone(),
        });
    }
    if item.deleted_at != baseline.deleted_at {
        fields.deleted_at = Some(FieldChange {
            value: item.deleted_at.clone(),
            base_version: baseline.deleted_version.clone(),
        });
    }
    for key in SYNCED_FIELDS {
        let local = synced_field_value(item, key)?;
        if baseline.fields.get(*key) != Some(&local) {
            fields.extra.insert(
                (*key).to_string(),
                FieldChange {
                    value: local,
                    base_version: baseline.field_versions.get(*key).cloned(),
                },
            );
        }
    }
    if fields.is_empty() {
        return Ok(None);
    }
    let (stamp, device_version) = store.allocate_stamp()?;
    Ok(Some(PendingChange {
        stamp,
        device_version,
        body: ChangeBody::Update {
            fields,
            base: ChangeBase {
                title_version: baseline.title_version.clone(),
                tags_version: baseline.tags_version.clone(),
                deleted_version: baseline.deleted_version.clone(),
                fields: baseline.field_versions.clone(),
                attachments: BTreeMap::new(),
                recovery_attachments: (!baseline.attachments.is_empty())
                    .then_some(baseline.attachments.clone()),
            },
            attachments: Vec::new(),
        },
    }))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

    use super::*;
    use crate::api::{Backend, ImportSource};
    use crate::sync::LocalDirStorage;
    use crate::sync::protocol::SYNC_PROTOCOL;
    use crate::sync::storage::{BoundedAttempt, BoundedRead};

    fn png(seed: u8) -> Vec<u8> {
        let mut image = RgbaImage::new(4, 4);
        for pixel in image.pixels_mut() {
            *pixel = Rgba([seed, seed.wrapping_add(1), 128, 255]);
        }
        let mut buffer = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut buffer, ImageFormat::Png)
            .unwrap();
        buffer.into_inner()
    }

    #[test]
    fn recovery_refs_do_not_count_against_push_budget_or_reupload_unchanged_files() {
        struct Ops<'a> {
            inner: &'a LocalDirStorage,
            gets: std::cell::RefCell<Vec<String>>,
            puts: std::cell::RefCell<Vec<String>>,
        }
        impl SyncStorage for Ops<'_> {
            fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
                self.gets.borrow_mut().push(key.to_string());
                self.inner.get(key)
            }
            fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
                self.gets.borrow_mut().push(key.to_string());
                self.inner.get_bounded(key, max_bytes)
            }
            fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
                self.puts.borrow_mut().push(key.to_string());
                self.inner.put(key, bytes)
            }
            fn list(&self, prefix: &str) -> Result<Vec<String>> {
                self.inner.list(prefix)
            }
            fn put_if_version(
                &self,
                key: &str,
                bytes: &[u8],
                expected: Option<&str>,
            ) -> Result<ConditionalPut> {
                self.inner.put_if_version(key, bytes, expected)
            }
        }
        let root = tempfile::tempdir().unwrap();
        let remote = LocalDirStorage::new(root.path().join("remote"));
        let library = Fullfold::open(&root.path().join("lib")).unwrap();
        let report = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(70),
                    filename: "base.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap();
        let id = report.imported_ids[0].clone();
        library.sync_enable().unwrap();
        let original = library.original_path(&id).unwrap();
        let base_size = fs::metadata(&original).unwrap().len();
        let first = library
            .push_with_budget(&remote, 16, AttachmentBudget::with_limits(16, base_size))
            .unwrap();
        assert_eq!(first.seq, Some(1));
        let item_dir = original.parent().unwrap().parent().unwrap().to_path_buf();
        let extra = png(71);
        fs::write(item_dir.join("files").join("extra.png"), &extra).unwrap();
        let state = library.info().root.join(".fullfold/sync/state.db");
        let dirty = || {
            rusqlite::Connection::open(&state)
                .unwrap()
                .execute("INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)", [&id])
                .unwrap();
        };
        dirty();
        // 旧条目基线已有两个附件：单批预算只够本次新增的小文件。
        let extra_size = extra.len() as u64;
        let second_probe = Ops {
            inner: &remote,
            gets: Default::default(),
            puts: Default::default(),
        };
        let second = library
            .push_with_budget(
                &second_probe,
                16,
                AttachmentBudget::with_limits(1, extra_size),
            )
            .unwrap();
        assert_eq!(second.seq, Some(2), "恢复引用不得计入单批附件预算");
        assert_eq!(second.attachments_total, 1);
        assert_eq!(second.attachments_uploaded, 1);
        let second_gets: Vec<String> = second_probe
            .gets
            .borrow()
            .iter()
            .filter(|key| key.starts_with("attachments/"))
            .cloned()
            .collect();
        assert_eq!(
            second_gets,
            vec![format!("attachments/{:x}", Sha256::digest(&extra))]
        );

        let new_original = png(72);
        fs::write(&original, &new_original).unwrap();
        dirty();
        let new_size = new_original.len() as u64;
        let third_probe = Ops {
            inner: &remote,
            gets: Default::default(),
            puts: Default::default(),
        };
        let third = library
            .push_with_budget(
                &third_probe,
                16,
                AttachmentBudget::with_limits(16, new_size),
            )
            .unwrap();
        assert_eq!(third.seq, Some(3));
        assert_eq!(third.attachments_total, 1);
        assert_eq!(third.attachments_uploaded, 1);
        let new_sha = format!("{:x}", Sha256::digest(&new_original));
        let third_gets: Vec<String> = third_probe
            .gets
            .borrow()
            .iter()
            .filter(|key| key.starts_with("attachments/"))
            .cloned()
            .collect();
        let third_puts: Vec<String> = third_probe
            .puts
            .borrow()
            .iter()
            .filter(|key| key.starts_with("attachments/"))
            .cloned()
            .collect();
        assert_eq!(third_gets, vec![format!("attachments/{new_sha}")]);
        assert_eq!(third_puts, vec![format!("attachments/{new_sha}")]);
        let device = library.sync_status().unwrap().device_id.unwrap();
        let batch: RemoteBatch = serde_json::from_slice(
            &remote
                .get(&batch_key(&device, 3))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let ChangeBody::Update {
            base, attachments, ..
        } = &batch.changes[0].body
        else {
            panic!("expected update");
        };
        assert_eq!(attachments.len(), 1);
        let recovery = base.recovery_attachments.as_ref().expect("保留可证明的原稿引用");
        assert_eq!(recovery.len(), 2);
        assert!(recovery.iter().any(|file| file.path.ends_with("extra.png")));
        assert!(recovery.iter().any(|file| file.sha256 == new_sha));
    }

    #[test]
    fn explicit_empty_cloud_create_waits_for_conditional_header_before_enabling_local_sync() {
        struct HeaderStore {
            files: LocalDirStorage,
            state_db: std::path::PathBuf,
            reject_write: std::cell::Cell<bool>,
            attempts: std::cell::Cell<usize>,
        }

        impl SyncStorage for HeaderStore {
            fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
                self.files.get(key)
            }
            fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
                self.files.get_bounded(key, max_bytes)
            }

            fn put(&self, _key: &str, _bytes: &[u8]) -> Result<()> {
                panic!("cloud creation must not use unconditional writes");
            }

            fn list(&self, prefix: &str) -> Result<Vec<String>> {
                self.files.list(prefix)
            }

            fn put_if_version(
                &self,
                key: &str,
                bytes: &[u8],
                expected: Option<&str>,
            ) -> Result<ConditionalPut> {
                assert_eq!(key, LIBRARY_KEY);
                assert_eq!(expected, None);
                assert!(!self.state_db.exists());
                self.attempts.set(self.attempts.get() + 1);
                if self.reject_write.get() {
                    return Err(CoreError::Unsupported("synthetic remote write failure".into()));
                }
                self.files.put_if_version(key, bytes, expected)
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let creator_root = tmp.path().join("creator");
        let creator = Fullfold::open_with_sync_install_id(&creator_root, "create-install").unwrap();
        let library_id = creator.info().id;
        let store = HeaderStore {
            files: LocalDirStorage::new(tmp.path().join("remote")),
            state_db: creator_root.join(".fullfold/sync/state.db"),
            reject_write: std::cell::Cell::new(true),
            attempts: std::cell::Cell::new(0),
        };
        assert!(creator.sync_enable_with_remote(&store, &library_id).is_err());
        assert!(!creator.sync_status().unwrap().enabled);
        assert!(store.get(LIBRARY_KEY).unwrap().is_none());

        store.reject_write.set(false);
        assert!(creator.sync_enable_with_remote(&store, &library_id).unwrap().enabled);
        let original_header = store.get(LIBRARY_KEY).unwrap().unwrap();
        let joiner = Fullfold::open_with_sync_install_id(tmp.path().join("joiner"), "join-install").unwrap();
        assert_eq!(
            joiner.sync_join(&store).unwrap().library_id.as_deref(),
            Some(library_id.as_str())
        );
        assert!(creator.sync_enable_with_remote(&store, &library_id).unwrap().enabled);
        assert_eq!(store.get(LIBRARY_KEY).unwrap().unwrap(), original_header);
        assert_eq!(store.attempts.get(), 2, "one rejected write and one successful write");
    }

    #[test]
    fn pending_queue_drains_across_batches_and_reopen() {
        let root = tempfile::tempdir().unwrap();
        let lib_dir = root.path().join("lib");
        let remote = LocalDirStorage::new(root.path().join("remote"));
        let library = Fullfold::open(&lib_dir).unwrap();
        for index in 0..5u8 {
            let report = library
                .import(
                    vec![ImportSource::Bytes {
                        bytes: png(60 + index),
                        filename: format!("p{index}.png"),
                    }],
                    &mut |_| {},
                )
                .unwrap();
            assert_eq!(report.imported, 1);
        }
        assert_eq!(library.sync_enable().unwrap().pending_changes, 5);

        // 小上限注入 2：首轮只发 2 条并明确告知仍有待发。
        let first = library.push_with_limit(&remote, 2).unwrap();
        assert_eq!(first.seq, Some(1));
        assert_eq!(first.changes, 2);
        assert!(first.has_more_pending);
        assert_eq!(library.sync_status().unwrap().pending_changes, 3);
        drop(library);

        // 重新打开本地状态库，继续按批次清空剩余待发。
        let library = Fullfold::open(&lib_dir).unwrap();
        let second = library.push_with_limit(&remote, 2).unwrap();
        assert_eq!(second.seq, Some(2));
        assert_eq!(second.changes, 2);
        assert!(second.has_more_pending);
        let third = library.push_with_limit(&remote, 2).unwrap();
        assert_eq!(third.seq, Some(3));
        assert_eq!(third.changes, 1);
        assert!(!third.has_more_pending);
        assert_eq!(library.sync_status().unwrap().pending_changes, 0);
        assert_eq!(
            library.push_with_limit(&remote, 2).unwrap(),
            PushReport::default()
        );
        assert_eq!(remote.list("batches/").unwrap().len(), 3);
        let progress = serde_json::from_slice::<DeviceProgress>(
            &remote
                .get(&progress_key(
                    &library.sync_status().unwrap().device_id.unwrap(),
                ))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(progress.latest_seq, 3);
    }

    #[test]
    fn attachments_budget_splits_batch_and_single_over_budget_keeps_record() {
        let root = tempfile::tempdir().unwrap();
        let lib_dir = root.path().join("lib");
        let remote = LocalDirStorage::new(root.path().join("remote"));
        let library = Fullfold::open(&lib_dir).unwrap();
        let mut ids = Vec::new();
        for index in 0..2u8 {
            let report = library
                .import(
                    vec![ImportSource::Bytes {
                        bytes: png(70 + index),
                        filename: format!("budget{index}.png"),
                    }],
                    &mut |_| {},
                )
                .unwrap();
            ids.push(report.imported_ids[0].clone());
        }
        assert_eq!(library.sync_enable().unwrap().pending_changes, 2);
        let sizes: Vec<u64> = ids
            .iter()
            .map(|id| {
                fs::metadata(library.original_path(id).unwrap())
                    .unwrap()
                    .len()
            })
            .collect();
        let single_max = *sizes.iter().max().unwrap();
        assert!(sizes.iter().sum::<u64>() > single_max);

        // 注入仅够容纳单条附件的预算：两条各自合法但合并超限，应拆成两批清空。
        let budget = AttachmentBudget::with_limits(16, single_max);
        let first = library.push_with_budget(&remote, 16, budget).unwrap();
        assert_eq!(first.seq, Some(1));
        assert_eq!(first.changes, 1);
        assert_eq!(first.attachments_total, 1);
        assert!(first.has_more_pending);
        assert_eq!(library.sync_status().unwrap().pending_changes, 1);
        let second = library.push_with_budget(&remote, 16, budget).unwrap();
        assert_eq!(second.seq, Some(2));
        assert_eq!(second.changes, 1);
        assert!(!second.has_more_pending);
        assert_eq!(library.sync_status().unwrap().pending_changes, 0);
        assert_eq!(remote.list("batches/").unwrap().len(), 2);

        // 单条本身超限：明确报错、不建批次、不移出待发；恢复正常预算后可继续。
        let report = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(72),
                    filename: "oversized.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap();
        let oversized_id = report.imported_ids[0].clone();
        let third_size = fs::metadata(library.original_path(&oversized_id).unwrap())
            .unwrap()
            .len();
        let tiny = AttachmentBudget::with_limits(16, third_size - 1);
        let err = library
            .push_with_budget(&remote, 16, tiny)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("单条待发变更") && err.contains("附件总字节"),
            "{err}"
        );
        let status = library.sync_status().unwrap();
        assert_eq!(status.pending_changes, 1);
        assert_eq!(status.blocked_changes, 1);
        assert_eq!(status.inflight_seq, None);
        // 普通推送不会把隔离条误报为完成，也不会无限重试。
        let idle = library
            .push_with_budget(&remote, 16, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(idle.seq, None);
        assert_eq!(idle.blocked_changes, 1);
        // 仍超预算时显式重试保持隔离并报错。
        let retry_err = library
            .retry_blocked_with_budget(&remote, tiny)
            .unwrap_err()
            .to_string();
        assert!(retry_err.contains("保持隔离"), "{retry_err}");
        // 恢复正常预算后显式重试成功清空，不丢记录。
        let final_push = library
            .retry_blocked_with_budget(&remote, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(final_push.seq, Some(3));
        assert_eq!(final_push.changes, 1);
        assert!(!final_push.has_more_pending);
        let status = library.sync_status().unwrap();
        assert_eq!(status.pending_changes, 0);
        assert_eq!(status.blocked_changes, 0);
        assert_eq!(remote.list("batches/").unwrap().len(), 3);
    }

    #[test]
    fn oversized_item_is_isolated_without_blocking_later_normal_items() {
        let root = tempfile::tempdir().unwrap();
        let lib_dir = root.path().join("lib");
        let remote = LocalDirStorage::new(root.path().join("remote"));
        let library = Fullfold::open(&lib_dir).unwrap();
        let oversized_id = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(90),
                    filename: "oversized.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        let oversized_size = fs::metadata(library.original_path(&oversized_id).unwrap())
            .unwrap()
            .len();
        assert_eq!(library.sync_enable().unwrap().pending_changes, 1);
        let tiny = AttachmentBudget::with_limits(16, oversized_size - 1);
        let err = library
            .push_with_budget(&remote, 16, tiny)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("单条待发变更") && err.contains("隔离"),
            "{err}"
        );
        let status = library.sync_status().unwrap();
        assert_eq!(status.pending_changes, 1);
        assert_eq!(status.blocked_changes, 1);
        assert_eq!(status.inflight_seq, None);

        // 之后新导入的正常条目仍可照常推送，不被先前的超大条目堵住。
        let normal_id = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(91),
                    filename: "normal.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        assert_ne!(normal_id, oversized_id);
        let pushed = library.sync_push(&remote).unwrap();
        assert_eq!(pushed.seq, Some(1));
        assert_eq!(pushed.changes, 1);
        assert_eq!(pushed.blocked_changes, 1);
        assert!(!pushed.has_more_pending);
        let status = library.sync_status().unwrap();
        assert_eq!(status.pending_changes, 1);
        assert_eq!(status.blocked_changes, 1);
        // 普通推送不重试隔离条，也不误报仍有普通待发。
        let idle = library.sync_push(&remote).unwrap();
        assert_eq!(idle.seq, None);
        assert_eq!(idle.blocked_changes, 1);
        // 显式重试恢复正常预算后发出超大条目。
        let retry = library.sync_retry_blocked(&remote).unwrap();
        assert_eq!(retry.seq, Some(2));
        assert_eq!(retry.changes, 1);
        assert_eq!(retry.blocked_changes, 0);
        let status = library.sync_status().unwrap();
        assert_eq!(status.pending_changes, 0);
        assert_eq!(status.blocked_changes, 0);
    }

    struct CountingGetStorage<'a> {
        inner: &'a LocalDirStorage,
        gets: std::cell::RefCell<Vec<String>>,
        puts: std::cell::RefCell<Vec<String>>,
        fail_once: std::cell::RefCell<Option<String>>,
        attachment_bytes: std::cell::Cell<u64>,
    }

    impl<'a> CountingGetStorage<'a> {
        fn new(inner: &'a LocalDirStorage) -> Self {
            Self {
                inner,
                gets: std::cell::RefCell::new(Vec::new()),
                puts: std::cell::RefCell::new(Vec::new()),
                fail_once: std::cell::RefCell::new(None),
                attachment_bytes: std::cell::Cell::new(0),
            }
        }

        fn attachment_gets(&self) -> Vec<String> {
            self.gets
                .borrow()
                .iter()
                .filter(|key| key.starts_with("attachments/"))
                .cloned()
                .collect()
        }
    }

    impl SyncStorage for CountingGetStorage<'_> {
        fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
            self.gets.borrow_mut().push(key.to_string());
            if self.fail_once.borrow().as_deref() == Some(key) {
                *self.fail_once.borrow_mut() = None;
                return Err(CoreError::Io(std::io::Error::other(
                    "injected recovery read fault",
                )));
            }
            let value = self.inner.get(key)?;
            if key.starts_with("attachments/")
                && let Some(bytes) = &value
            {
                self.attachment_bytes
                    .set(self.attachment_bytes.get() + bytes.len() as u64);
            }
            Ok(value)
        }
        fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
            self.gets.borrow_mut().push(key.to_string());
            if self.fail_once.borrow().as_deref() == Some(key) {
                *self.fail_once.borrow_mut() = None;
                return Err(CoreError::Io(std::io::Error::other(
                    "injected recovery read fault",
                )));
            }
            let value = self.inner.get_bounded(key, max_bytes)?;
            if key.starts_with("attachments/") {
                let read = match &value {
                    BoundedObject::Found(bytes) => bytes.len() as u64,
                    BoundedObject::TooLarge { bytes_read }
                    | BoundedObject::Deferred { bytes_read } => *bytes_read,
                    BoundedObject::Missing => 0,
                };
                self.attachment_bytes
                    .set(self.attachment_bytes.get() + read);
            }
            Ok(value)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
            self.puts.borrow_mut().push(key.to_string());
            self.inner.put(key, bytes)
        }
        fn list(&self, prefix: &str) -> Result<Vec<String>> {
            self.inner.list(prefix)
        }
        fn put_if_version(
            &self,
            key: &str,
            bytes: &[u8],
            expected: Option<&str>,
        ) -> Result<ConditionalPut> {
            self.inner.put_if_version(key, bytes, expected)
        }
    }

    fn ref_for(path: &str, bytes: &[u8]) -> AttachmentRef {
        AttachmentRef {
            path: path.to_string(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
            bytes: bytes.len() as u64,
        }
    }

    fn purged_recovery_fixture(
        root: &std::path::Path,
    ) -> (Fullfold, LocalDirStorage, String, Vec<AttachmentRef>) {
        let remote = LocalDirStorage::new(root.join("remote"));
        let library = Fullfold::open(&root.join("lib")).unwrap();
        let report = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(80),
                    filename: "own.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap();
        let id = report.imported_ids[0].clone();
        library.sync_enable().unwrap();
        library.sync_push(&remote).unwrap();
        library.trash(std::slice::from_ref(&id)).unwrap();
        library.sync_push(&remote).unwrap();
        assert_eq!(library.empty_trash().unwrap(), vec![id.clone()]);

        let payloads: [(&str, &[u8]); 4] = [
            ("files/inline/new.png", b"new-inline-bytes"),
            ("files/content.md", b"peer-old-body---"),
            ("files/inline/old.png", b"peer-old-inline-"),
            ("files/cover.png", b"peer-old-cover--"),
        ];
        let mut refs = Vec::new();
        for (path, bytes) in payloads {
            let reference = ref_for(path, bytes);
            remote
                .put(
                    &format!("{ATTACHMENTS_PREFIX}{}", reference.sha256),
                    bytes,
                )
                .unwrap();
            refs.push(reference);
        }
        let delta = refs[0].clone();
        let peer = "peer_device";
        let library_id = library.info().id;
        let change = SyncChange {
            change_id: format!("{peer}-1"),
            item_id: id.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase {
                    recovery_attachments: Some(refs.clone()),
                    ..Default::default()
                },
                attachments: vec![delta],
            },
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            seq: 1,
            changes: vec![change],
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id,
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        (library, remote, id, refs)
    }

    fn peer_manifest(root: &std::path::Path, id: &str) -> std::path::PathBuf {
        root.join("lib/.fullfold/sync/purge-recovery/manifests")
            .join(format!(
                "{:x}.json",
                Sha256::digest(format!("{id}\npeer_device-1"))
            ))
    }

    fn archive_object_names(library: &Fullfold) -> std::collections::BTreeSet<String> {
        let dir = library
            .info()
            .root
            .join(".fullfold/sync/purge-recovery/objects");
        match fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(|entry| entry.ok())
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect(),
            Err(_) => Default::default(),
        }
    }

    #[test]
    fn recovery_download_budget_segments_progress_and_reuses_verified_objects() {
        for byte_limited in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let (library, remote, id, refs) = purged_recovery_fixture(root.path());
            let object_len = refs[0].bytes;
            let budget = if byte_limited {
                AttachmentBudget::with_limits(16, object_len * 2)
            } else {
                AttachmentBudget::with_limits(2, u64::MAX)
            };
            let first_probe = CountingGetStorage::new(&remote);
            let first = library.sync_pull_with_budget(&first_probe, budget).unwrap();
            assert_eq!(first.batches, 0, "预算不足不能假报完成");
            assert!(library.item(&id).is_err());
            assert_eq!(
                library
                    .sync_status()
                    .unwrap()
                    .cursors
                    .get("peer_device")
                    .copied()
                    .unwrap_or(0),
                0
            );
            let manifest = peer_manifest(root.path(), &id);
            assert!(!manifest.exists());
            assert_eq!(
                archive_object_names(&library).len(),
                2,
                "增量下载计入预算后首段只能再下 1 个恢复对象（byte_limited={byte_limited}）"
            );
            assert_eq!(first_probe.attachment_bytes.get(), object_len * 2);
            assert_eq!(first_probe.attachment_gets().len(), 2);

            let second_probe = CountingGetStorage::new(&remote);
            let second = library.sync_pull_with_budget(&second_probe, budget).unwrap();
            assert_eq!(second.batches, 1);
            assert_eq!(
                library
                    .sync_status()
                    .unwrap()
                    .cursors
                    .get("peer_device")
                    .copied(),
                Some(1)
            );
            assert!(library.item(&id).is_err());
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            assert_eq!(record["complete"], true);
            assert_eq!(record["attachments"].as_array().unwrap().len(), refs.len());
            assert_eq!(archive_object_names(&library).len(), refs.len());

            let mut counts = BTreeMap::new();
            for key in first_probe
                .attachment_gets()
                .into_iter()
                .chain(second_probe.attachment_gets())
            {
                *counts.entry(key).or_insert(0usize) += 1;
            }
            assert_eq!(counts.len(), refs.len(), "{counts:?}");
            assert!(counts.values().all(|count| *count == 1), "{counts:?}");
        }
    }

    #[test]
    fn recovery_download_fault_keeps_verified_progress_without_duplicate_reads() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let manifest = peer_manifest(root.path(), &id);
        let failed_key = format!("attachments/{}", refs[2].sha256);
        let first_probe = CountingGetStorage::new(&remote);
        *first_probe.fail_once.borrow_mut() = Some(failed_key.clone());
        assert!(
            library
                .sync_pull_with_budget(&first_probe, AttachmentBudget::protocol())
                .is_err()
        );
        assert!(!manifest.exists(), "断线不能写入完整清单");
        assert!(library.item(&id).is_err());
        assert_eq!(archive_object_names(&library).len(), 2);
        assert_eq!(
            first_probe.attachment_gets(),
            vec![
                format!("attachments/{}", refs[0].sha256),
                format!("attachments/{}", refs[1].sha256),
                failed_key.clone(),
            ]
        );

        let retry_probe = CountingGetStorage::new(&remote);
        let second = library
            .sync_pull_with_budget(&retry_probe, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(second.batches, 1);
        assert_eq!(
            retry_probe.attachment_gets(),
            vec![
                failed_key,
                format!("attachments/{}", refs[3].sha256),
            ],
            "重试不得重复下载已验增量或恢复对象"
        );
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], true);
        assert_eq!(record["attachments"].as_array().unwrap().len(), refs.len());
    }

    #[test]
    fn receive_budget_checks_incremental_get_before_requesting_and_continues_later() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let declared = refs[0].bytes;
        assert!(declared > 1);
        let starved = AttachmentBudget::with_limits(1, declared - 1);
        let probe = CountingGetStorage::new(&remote);
        let first = library.sync_pull_with_budget(&probe, starved).unwrap();
        assert_eq!(first.batches, 0);
        assert!(
            probe.attachment_gets().is_empty(),
            "余额不足以容纳声明大小时不得发起增量附件 GET: {:?}",
            probe.attachment_gets()
        );
        assert!(!peer_manifest(root.path(), &id).exists());
        assert_eq!(
            library
                .sync_status()
                .unwrap()
                .cursors
                .get("peer_device")
                .copied()
                .unwrap_or(0),
            0
        );

        let later_probe = CountingGetStorage::new(&remote);
        let later = library
            .sync_pull_with_budget(&later_probe, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(later.batches, 1);
        assert_eq!(later_probe.attachment_gets().len(), refs.len());
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(peer_manifest(root.path(), &id)).unwrap())
                .unwrap();
        assert_eq!(record["complete"], true);
    }

    #[test]
    fn budget_paused_first_device_does_not_starve_other_devices() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, _id, _refs) = purged_recovery_fixture(root.path());
        let library_id = library.info().id;
        let other = "zz_peer";
        let config = LibraryConfig {
            clip_tags: vec!["after-a".to_string()],
            tag_styles: serde_json::json!({}),
            ..Default::default()
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: other.to_string(),
            seq: 1,
            changes: vec![SyncChange {
                change_id: format!("{other}-1"),
                item_id: LIBRARY_ITEM_ID.to_string(),
                device_version: 1,
                body: ChangeBody::Library { config },
            }],
        };
        remote
            .put(&batch_key(other, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id,
            device_id: other.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(other), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        let probe = CountingGetStorage::new(&remote);
        let report = library
            .sync_pull_with_budget(&probe, AttachmentBudget::with_limits(2, u64::MAX))
            .unwrap();
        assert_eq!(
            library
                .sync_status()
                .unwrap()
                .cursors
                .get(other)
                .copied(),
            Some(1),
            "首设备恢复分段不得饿死后续设备（report={report:?} gets={:?}）",
            probe.attachment_gets()
        );
    }

    #[test]
    fn pending_missing_recovery_object_is_retried_on_next_sync() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let missing = refs[2].clone();
        let missing_key = format!("{ATTACHMENTS_PREFIX}{}", missing.sha256);
        let parked = root.path().join("parked-recovery-object");
        std::fs::rename(remote.root().join(&missing_key), &parked).unwrap();

        let first_probe = CountingGetStorage::new(&remote);
        let first = library
            .sync_pull_with_budget(&first_probe, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(first.batches, 1);
        let manifest = peer_manifest(root.path(), &id);
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], false);
        assert!(record["missing"].as_array().unwrap().iter().any(|entry| {
            entry["path"] == missing.path.as_str()
                && entry["sha256"] == missing.sha256.as_str()
        }));

        std::fs::rename(&parked, remote.root().join(&missing_key)).unwrap();
        let retry_probe = CountingGetStorage::new(&remote);
        let second = library
            .sync_pull_with_budget(&retry_probe, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(second.batches, 0);
        assert_eq!(
            retry_probe.attachment_gets(),
            vec![missing_key.clone()],
            "下次同步应只重试缺失对象"
        );
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], true);
        assert_eq!(record["attachments"].as_array().unwrap().len(), refs.len());
        assert!(library.item(&id).is_err());

        let before = std::fs::read(&manifest).unwrap();
        let idle_probe = CountingGetStorage::new(&remote);
        library
            .sync_pull_with_budget(&idle_probe, AttachmentBudget::protocol())
            .unwrap();
        assert!(idle_probe.attachment_gets().is_empty());
        assert_eq!(std::fs::read(&manifest).unwrap(), before);
    }

    #[test]
    fn recovery_bounded_read_rejects_oversized_payload_without_charging_unread_bytes() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let oversized = refs[2].clone();
        let key = format!("{ATTACHMENTS_PREFIX}{}", oversized.sha256);
        remote.put(&key, &vec![b'x'; 1000]).unwrap();
        let budget = AttachmentBudget::with_limits(16, 50);
        let probe = CountingGetStorage::new(&remote);
        let pull = library.sync_pull_with_budget(&probe, budget).unwrap();
        assert_eq!(pull.batches, 1);
        assert_eq!(probe.attachment_gets().len(), 4);
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(peer_manifest(root.path(), &id)).unwrap())
                .unwrap();
        assert_eq!(record["complete"], false);
        assert!(record["missing"].as_array().unwrap().iter().any(|entry| {
            entry["path"] == oversized.path.as_str() && entry["reason"] == "invalid"
        }));
        assert_eq!(record["attachments"].as_array().unwrap().len(), 3);
        let archive = root.path().join("lib/.fullfold/sync/purge-recovery/objects");
        assert!(!archive.join(&oversized.sha256).exists());
        for kept in [&refs[0], &refs[1], &refs[3]] {
            assert!(archive.join(&kept.sha256).is_file());
        }
    }

    #[test]
    fn recovery_short_declared_object_charges_actual_bytes_and_segments() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let bad = refs[2].clone();
        let key = format!("{ATTACHMENTS_PREFIX}{}", bad.sha256);
        remote.put(&key, &vec![b'y'; 40]).unwrap();
        // 声明 16 字节但实际 40 字节：按实际计入后 delta(16)+old1(16)+40=72，
        // 剩余 old3 不能在本轮继续，不能按声明值 16 误算成 64 而强行完成。
        let budget = AttachmentBudget::with_limits(16, 72);
        let first_probe = CountingGetStorage::new(&remote);
        let first = library.sync_pull_with_budget(&first_probe, budget).unwrap();
        assert_eq!(first.batches, 0);
        let manifest = peer_manifest(root.path(), &id);
        assert!(!manifest.exists());
        assert_eq!(archive_object_names(&library).len(), 2);

        let second_probe = CountingGetStorage::new(&remote);
        let second = library.sync_pull_with_budget(&second_probe, budget).unwrap();
        assert_eq!(second.batches, 1);
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], false);
        assert_eq!(record["attachments"].as_array().unwrap().len(), 3);
        assert!(record["missing"].as_array().unwrap().iter().any(|entry| {
            entry["path"] == bad.path.as_str() && entry["reason"] == "invalid"
        }));
        assert_eq!(archive_object_names(&library).len(), 3);
    }

    #[test]
    fn recovery_missing_delta_404_consumes_budget_count_and_retries_later() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let delta = refs[0].clone();
        let delta_key = format!("{ATTACHMENTS_PREFIX}{}", delta.sha256);
        std::fs::remove_file(remote.root().join(&delta_key)).unwrap();
        let budget = AttachmentBudget::with_limits(2, u64::MAX);
        let probe1 = CountingGetStorage::new(&remote);
        assert_eq!(
            library.sync_pull_with_budget(&probe1, budget).unwrap().batches,
            0
        );
        assert_eq!(
            probe1.attachment_gets(),
            vec![
                delta_key.clone(),
                format!("{ATTACHMENTS_PREFIX}{}", refs[1].sha256)
            ]
        );
        let probe2 = CountingGetStorage::new(&remote);
        assert_eq!(
            library.sync_pull_with_budget(&probe2, budget).unwrap().batches,
            0
        );
        assert_eq!(
            probe2.attachment_gets(),
            vec![
                delta_key.clone(),
                format!("{ATTACHMENTS_PREFIX}{}", refs[2].sha256)
            ]
        );
        let probe3 = CountingGetStorage::new(&remote);
        assert_eq!(
            library.sync_pull_with_budget(&probe3, budget).unwrap().batches,
            1
        );
        assert_eq!(
            probe3.attachment_gets(),
            vec![
                delta_key,
                format!("{ATTACHMENTS_PREFIX}{}", refs[3].sha256)
            ]
        );
        let record: serde_json::Value = serde_json::from_slice(
            &std::fs::read(peer_manifest(root.path(), &id)).unwrap(),
        )
        .unwrap();
        assert_eq!(record["complete"], false);
        assert_eq!(record["attachments"].as_array().unwrap().len(), 3);
        assert!(record["missing"].as_array().unwrap().iter().any(|entry| {
            entry["path"] == delta.path.as_str() && entry["reason"] == "missing"
        }));
    }

    #[test]
    fn pending_missing_recovery_survives_restart_and_transient_read_error() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let missing = refs[2].clone();
        let key = format!("{ATTACHMENTS_PREFIX}{}", missing.sha256);
        let parked = root.path().join("parked-restart-object");
        std::fs::rename(remote.root().join(&key), &parked).unwrap();
        library
            .sync_pull_with_budget(
                &CountingGetStorage::new(&remote),
                AttachmentBudget::protocol(),
            )
            .unwrap();
        let manifest = peer_manifest(root.path(), &id);
        let before_error = std::fs::read(&manifest).unwrap();
        drop(library);
        let reopened = Fullfold::open(&root.path().join("lib")).unwrap();
        std::fs::rename(&parked, remote.root().join(&key)).unwrap();
        let failing = CountingGetStorage::new(&remote);
        *failing.fail_once.borrow_mut() = Some(key.clone());
        assert!(
            reopened
                .sync_pull_with_budget(&failing, AttachmentBudget::protocol())
                .is_err()
        );
        assert_eq!(std::fs::read(&manifest).unwrap(), before_error);

        let retry_probe = CountingGetStorage::new(&remote);
        let retried = reopened
            .sync_pull_with_budget(&retry_probe, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(retried.batches, 0);
        assert_eq!(retry_probe.attachment_gets(), vec![key]);
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], true);
        assert_eq!(record["attachments"].as_array().unwrap().len(), refs.len());
        assert!(reopened.item(&id).is_err());
        let idle = CountingGetStorage::new(&remote);
        reopened
            .sync_pull_with_budget(&idle, AttachmentBudget::protocol())
            .unwrap();
        assert!(idle.attachment_gets().is_empty());
    }

    #[test]
    fn pending_invalid_recovery_object_is_retried_after_remote_fix() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, id, refs) = purged_recovery_fixture(root.path());
        let broken = refs[2].clone();
        let key = format!("{ATTACHMENTS_PREFIX}{}", broken.sha256);
        remote.put(&key, b"corrupt-object!!").unwrap();
        library
            .sync_pull_with_budget(
                &CountingGetStorage::new(&remote),
                AttachmentBudget::protocol(),
            )
            .unwrap();
        let manifest = peer_manifest(root.path(), &id);
        let first: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(first["complete"], false);
        assert!(first["missing"].as_array().unwrap().iter().any(|entry| {
            entry["path"] == broken.path.as_str() && entry["reason"] == "invalid"
        }));
        remote.put(&key, b"peer-old-inline-").unwrap();
        let probe = CountingGetStorage::new(&remote);
        library
            .sync_pull_with_budget(&probe, AttachmentBudget::protocol())
            .unwrap();
        assert_eq!(probe.attachment_gets(), vec![key]);
        let fixed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(fixed["complete"], true);
        assert_eq!(fixed["attachments"].as_array().unwrap().len(), refs.len());
        assert!(library.item(&id).is_err());
    }

    fn purged_with_live_fixture(
        root: &std::path::Path,
    ) -> (
        Fullfold,
        LocalDirStorage,
        String,
        String,
        Vec<AttachmentRef>,
    ) {
        let remote = LocalDirStorage::new(root.join("remote"));
        let library = Fullfold::open(&root.join("lib")).unwrap();
        let purged = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(80),
                    filename: "purged.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        let live = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(81),
                    filename: "live.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        library.sync_enable().unwrap();
        library.sync_push(&remote).unwrap();
        library.trash(std::slice::from_ref(&purged)).unwrap();
        library.sync_push(&remote).unwrap();
        assert_eq!(library.empty_trash().unwrap(), vec![purged.clone()]);

        let payloads: [(&str, &[u8]); 4] = [
            ("files/inline/new.png", b"new-inline-bytes"),
            ("files/content.md", b"peer-old-body---"),
            ("files/inline/old.png", b"peer-old-inline-"),
            ("files/cover.png", b"peer-old-cover--"),
        ];
        let mut refs = Vec::new();
        for (path, bytes) in payloads {
            let reference = ref_for(path, bytes);
            remote
                .put(&format!("{ATTACHMENTS_PREFIX}{}", reference.sha256), bytes)
                .unwrap();
            refs.push(reference);
        }
        let peer = "peer_device";
        let library_id = library.info().id;
        let change = SyncChange {
            change_id: format!("{peer}-1"),
            item_id: purged.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase {
                    recovery_attachments: Some(refs.clone()),
                    ..Default::default()
                },
                attachments: vec![refs[0].clone()],
            },
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            seq: 1,
            changes: vec![change],
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id,
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        (library, remote, purged, live, refs)
    }

    fn mixed_batch_fixture(
        root: &std::path::Path,
    ) -> (
        Fullfold,
        LocalDirStorage,
        String,
        String,
        Vec<AttachmentRef>,
        AttachmentRef,
        Vec<u8>,
    ) {
        let remote = LocalDirStorage::new(root.join("remote"));
        let library = Fullfold::open(&root.join("lib")).unwrap();
        let purged = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(80),
                    filename: "purged.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        let live = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(81),
                    filename: "live.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        library.sync_enable().unwrap();
        library.sync_push(&remote).unwrap();
        library.trash(std::slice::from_ref(&purged)).unwrap();
        library.sync_push(&remote).unwrap();
        assert_eq!(library.empty_trash().unwrap(), vec![purged.clone()]);

        let old_payloads: [(&str, &[u8]); 4] = [
            ("files/content.md", b"peer-old-body---"),
            ("files/inline/old.png", b"peer-old-inline-"),
            ("files/cover.png", b"peer-old-cover--"),
            ("files/inline/extra.png", b"peer-old-extra--"),
        ];
        let mut old_refs = Vec::new();
        for (path, bytes) in old_payloads {
            let reference = ref_for(path, bytes);
            remote
                .put(&format!("{ATTACHMENTS_PREFIX}{}", reference.sha256), bytes)
                .unwrap();
            old_refs.push(reference);
        }
        let normal_bytes = vec![b'n'; 200];
        let normal_ref = ref_for("files/new-object.bin", &normal_bytes);
        remote
            .put(
                &format!("{ATTACHMENTS_PREFIX}{}", normal_ref.sha256),
                &normal_bytes,
            )
            .unwrap();
        let peer = "peer_device";
        let library_id = library.info().id;
        let normal_change = SyncChange {
            change_id: format!("{peer}-2"),
            item_id: live.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase::default(),
                attachments: vec![normal_ref.clone()],
            },
        };
        let purged_change = SyncChange {
            change_id: format!("{peer}-1"),
            item_id: purged.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields {
                    deleted_at: Some(FieldChange {
                        value: None,
                        base_version: None,
                    }),
                    ..Default::default()
                },
                base: ChangeBase {
                    recovery_attachments: Some(old_refs.clone()),
                    ..Default::default()
                },
                attachments: Vec::new(),
            },
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            seq: 1,
            changes: vec![normal_change, purged_change],
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id,
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        (
            library,
            remote,
            purged,
            live,
            old_refs,
            normal_ref,
            normal_bytes,
        )
    }

    fn add_peer_normal_batch(
        remote: &LocalDirStorage,
        library_id: &str,
        live_id: &str,
        seq: u64,
        bytes: &[u8],
    ) -> String {
        let path = format!("files/extra-{seq}.bin");
        let reference = ref_for(&path, bytes);
        remote
            .put(&format!("{ATTACHMENTS_PREFIX}{}", reference.sha256), bytes)
            .unwrap();
        let peer = "peer_device";
        let change = SyncChange {
            change_id: format!("{peer}-{seq}"),
            item_id: live_id.to_string(),
            device_version: seq,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase::default(),
                attachments: vec![reference.clone()],
            },
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.to_string(),
            device_id: peer.to_string(),
            seq,
            changes: vec![change],
        };
        remote
            .put(&batch_key(peer, seq), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.to_string(),
            device_id: peer.to_string(),
            latest_seq: seq,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        format!("attachments/{}", reference.sha256)
    }

    #[test]
    fn default_get_bounded_rejects_unbounded_custom_storage() {
        struct LegacyStorage<'a> {
            inner: &'a LocalDirStorage,
            gets: std::cell::Cell<usize>,
        }
        impl SyncStorage for LegacyStorage<'_> {
            fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
                self.gets.set(self.gets.get() + 1);
                self.inner.get(key)
            }
            fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
                self.inner.put(key, bytes)
            }
            fn list(&self, prefix: &str) -> Result<Vec<String>> {
                self.inner.list(prefix)
            }
        }
        let root = tempfile::tempdir().unwrap();
        let remote = LocalDirStorage::new(root.path().join("remote"));
        remote.put("attachments/example", b"12345678").unwrap();
        let storage = LegacyStorage {
            inner: &remote,
            gets: std::cell::Cell::new(0),
        };
        let error = storage.get_bounded("attachments/example", 4).unwrap_err();
        assert!(matches!(error, CoreError::Unsupported(_)), "{error}");
        assert_eq!(storage.gets.get(), 0, "默认实现不得先整包读取再声称有界");
    }

    #[test]
    fn mixed_batch_applies_ordinary_object_and_hands_recovery_to_pending_retry() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, purged, live, old_refs, normal_ref, normal_bytes) =
            mixed_batch_fixture(root.path());
        let budget = AttachmentBudget::with_limits(8, normal_bytes.len() as u64);
        let first_probe = CountingGetStorage::new(&remote);
        let first = library.sync_pull_with_budget(&first_probe, budget).unwrap();
        assert_eq!(first.batches, 1, "混批普通对象必须落盘并推进游标");
        assert_eq!(
            library
                .sync_status()
                .unwrap()
                .cursors
                .get("peer_device")
                .copied(),
            Some(1)
        );
        let live_dir = library.locate(&live).unwrap().dir;
        assert_eq!(
            fs::read(live_dir.join("files/new-object.bin")).unwrap(),
            normal_bytes,
            "普通对象应已持久落盘"
        );
        assert!(library.item(&purged).is_err(), "清空条目不得复活");
        let manifest = peer_manifest(root.path(), &purged);
        let first_record: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(first_record["complete"], false);
        let missing: Vec<&str> = first_record["missing"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["sha256"].as_str())
            .collect();
        assert_eq!(missing.len(), old_refs.len());
        for reference in &old_refs {
            assert!(missing.contains(&reference.sha256.as_str()));
        }
        assert_eq!(
            first_probe.attachment_gets(),
            vec![format!("attachments/{}", normal_ref.sha256)],
            "首轮只应下载普通新对象，恢复原件交由持久待补"
        );

        drop(library);
        let reopened = Fullfold::open(&root.path().join("lib")).unwrap();
        let delayed = old_refs[1].clone();
        let delayed_key = format!("{ATTACHMENTS_PREFIX}{}", delayed.sha256);
        let parked = root.path().join("parked-mixed-recovery");
        fs::rename(remote.root().join(&delayed_key), &parked).unwrap();

        let second_probe = CountingGetStorage::new(&remote);
        let second = reopened
            .sync_pull_with_budget(&second_probe, AttachmentBudget::with_limits(8, 200))
            .unwrap();
        assert_eq!(second.batches, 0);
        assert!(
            !second_probe
                .attachment_gets()
                .contains(&format!("attachments/{}", normal_ref.sha256)),
            "重启后的待补不得重下已落盘的普通新对象"
        );
        let partial: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(partial["complete"], false);
        assert!(partial["missing"].as_array().unwrap().iter().any(|entry| {
            entry["sha256"] == delayed.sha256.as_str() && entry["reason"] == "missing"
        }));
        assert!(reopened.item(&purged).is_err());

        fs::rename(&parked, remote.root().join(&delayed_key)).unwrap();
        let third_probe = CountingGetStorage::new(&remote);
        let third = reopened
            .sync_pull_with_budget(&third_probe, AttachmentBudget::with_limits(8, 200))
            .unwrap();
        assert_eq!(third.batches, 0);
        assert_eq!(
            third_probe.attachment_gets(),
            vec![delayed_key.clone()],
            "远端补齐后只补下缺失原件"
        );
        let complete: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(complete["complete"], true);
        assert_eq!(
            complete["attachments"].as_array().unwrap().len(),
            old_refs.len()
        );
        assert!(
            reopened.item(&purged).is_err(),
            "原稿恢复后仍不得复活清空条目"
        );
        assert_eq!(
            fs::read(
                reopened
                    .locate(&live)
                    .unwrap()
                    .dir
                    .join("files/new-object.bin")
            )
            .unwrap(),
            normal_bytes
        );
        let mut counts = BTreeMap::new();
        for key in first_probe
            .attachment_gets()
            .into_iter()
            .chain(second_probe.attachment_gets())
            .chain(third_probe.attachment_gets())
        {
            *counts.entry(key).or_insert(0usize) += 1;
        }
        assert_eq!(
            counts.get(&format!("attachments/{}", normal_ref.sha256)),
            Some(&1),
            "普通对象跨轮只下载一次：{counts:?}"
        );
        for reference in &old_refs {
            let key = format!("attachments/{}", reference.sha256);
            let expected = if reference.sha256 == delayed.sha256 {
                2 // 一次远端缺失探测 + 一次补齐成功，不重复下载已验对象
            } else {
                1
            };
            assert_eq!(
                counts.get(&key),
                Some(&expected),
                "恢复原件 {} 读取次数不符合预期：{counts:?}",
                reference.path
            );
        }
    }

    #[test]
    fn shared_sync_budget_caps_two_batches_and_pending_retry_with_fair_progress() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, purged, live, refs) = purged_with_live_fixture(root.path());
        let pending = refs[2].clone();
        let pending_key = format!("{ATTACHMENTS_PREFIX}{}", pending.sha256);
        let parked = root.path().join("parked-pending-fair");
        fs::rename(remote.root().join(&pending_key), &parked).unwrap();
        library
            .sync_pull_with_budget(
                &CountingGetStorage::new(&remote),
                AttachmentBudget::protocol(),
            )
            .unwrap();
        let manifest = peer_manifest(root.path(), &purged);
        let first: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(first["complete"], false);
        fs::rename(&parked, remote.root().join(&pending_key)).unwrap();

        let library_id = library.info().id;
        let mut normal_keys = Vec::new();
        for seq in 2..=5 {
            let normal_payload = vec![b'a'.saturating_add(seq as u8); 20];
            normal_keys.push(add_peer_normal_batch(
                &remote,
                &library_id,
                &live,
                seq,
                &normal_payload,
            ));
        }
        let budget = AttachmentBudget::with_limits(2, 40);
        let mut probes = Vec::new();
        let mut saw_paused_remaining = false;
        for _ in 0..2 {
            let probe = CountingGetStorage::new(&remote);
            let pull = library.sync_pull_with_budget(&probe, budget).unwrap();
            saw_paused_remaining |= pull.remaining_batches > 0 || pull.remaining_recovery > 0;
            let gets = probe.attachment_gets();
            assert!(
                gets.len() <= 2,
                "单次 sync_pull 总对象数不得超过共享上限：{gets:?}"
            );
            assert!(
                probe.attachment_bytes.get() <= 40,
                "单次 sync_pull 总字节不得超过共享上限：{}",
                probe.attachment_bytes.get()
            );
            probes.push(probe);
        }
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(
            record["complete"], true,
            "高负载普通批次持续存在时，已到期待补也必须获得预算推进"
        );
        let pending_hits: usize = probes
            .iter()
            .flat_map(|probe| probe.attachment_gets())
            .filter(|key| key == &pending_key)
            .count();
        assert_eq!(pending_hits, 1, "待补只下载一次，不得重复读取");

        let mut final_report = PullReport::default();
        for _ in 0..4 {
            let status = library.sync_status().unwrap();
            if status.cursors.get("peer_device").copied() == Some(5) {
                break;
            }
            let probe = CountingGetStorage::new(&remote);
            final_report = library.sync_pull_with_budget(&probe, budget).unwrap();
            assert!(probe.attachment_gets().len() <= 2);
            assert!(probe.attachment_bytes.get() <= 40);
            probes.push(probe);
        }
        assert!(saw_paused_remaining, "分批收取未结束时报告必须带剩余任务");
        assert_eq!(final_report.remaining_recovery, 0);
        assert_eq!(
            library
                .sync_pull_with_budget(&CountingGetStorage::new(&remote), budget)
                .unwrap()
                .remaining_batches,
            0,
            "收齐后剩余批次数必须归零"
        );
        assert_eq!(
            library
                .sync_status()
                .unwrap()
                .cursors
                .get("peer_device")
                .copied(),
            Some(5),
            "普通批次最终都应推进"
        );
        let mut counts = BTreeMap::new();
        for key in probes.iter().flat_map(|probe| probe.attachment_gets()) {
            *counts.entry(key).or_insert(0usize) += 1;
        }
        assert_eq!(counts.get(&pending_key), Some(&1), "{counts:?}");
        for key in &normal_keys {
            assert_eq!(counts.get(key), Some(&1), "{key} 不得重复下载：{counts:?}");
        }
    }


    struct DiagnosticStorage<'a> {
        inner: &'a LocalDirStorage,
        diagnostic_body_bytes: u64,
        actual_bytes: std::cell::Cell<u64>,
        gets: std::cell::RefCell<Vec<String>>,
    }

    impl<'a> DiagnosticStorage<'a> {
        fn new(inner: &'a LocalDirStorage, diagnostic_body_bytes: u64) -> Self {
            Self {
                inner,
                diagnostic_body_bytes,
                actual_bytes: std::cell::Cell::new(0),
                gets: std::cell::RefCell::new(Vec::new()),
            }
        }

        fn read_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
            self.gets.borrow_mut().push(key.to_string());
            let inner = self.inner.get_bounded_accounted(key, max_bytes)?;
            match inner.object {
                BoundedObject::Missing => {
                    let read = self.diagnostic_body_bytes.min(max_bytes);
                    self.actual_bytes
                        .set(self.actual_bytes.get() + read);
                    let object = if read < self.diagnostic_body_bytes {
                        BoundedObject::Deferred { bytes_read: read }
                    } else {
                        BoundedObject::Missing
                    };
                    Ok(BoundedRead {
                        object,
                        bytes_read: read,
                    })
                }
                object => {
                    self.actual_bytes
                        .set(self.actual_bytes.get() + inner.bytes_read);
                    Ok(BoundedRead {
                        object,
                        bytes_read: inner.bytes_read,
                    })
                }
            }
        }
    }

    impl SyncStorage for DiagnosticStorage<'_> {
        fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
            self.inner.get(key)
        }
        fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
            Ok(self.read_bounded(key, max_bytes)?.object)
        }
        fn get_bounded_accounted(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
            self.read_bounded(key, max_bytes)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
            self.inner.put(key, bytes)
        }
        fn list(&self, prefix: &str) -> Result<Vec<String>> {
            self.inner.list(prefix)
        }
        fn put_if_version(
            &self,
            key: &str,
            bytes: &[u8],
            expected: Option<&str>,
        ) -> Result<ConditionalPut> {
            self.inner.put_if_version(key, bytes, expected)
        }
    }

    #[test]
    fn diagnostic_body_bytes_share_budget_across_mixed_and_pending_404s() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, purged, live, old_refs, normal_ref, normal_bytes) =
            mixed_batch_fixture(root.path());
        let parked = root.path().join("parked-old-refs");
        fs::create_dir_all(parked.join("attachments")).unwrap();
        for reference in &old_refs {
            let name = format!("{ATTACHMENTS_PREFIX}{}", reference.sha256);
            fs::rename(remote.root().join(&name), parked.join(&name)).unwrap();
        }
        let diagnostic = 40u64;
        let budget = AttachmentBudget::with_limits(16, normal_bytes.len() as u64 + diagnostic);
        let probe = DiagnosticStorage::new(&remote, diagnostic);
        let first = library.sync_pull_with_budget(&probe, budget).unwrap();
        assert_eq!(first.batches, 1);
        assert!(
            probe.actual_bytes.get() <= normal_bytes.len() as u64 + diagnostic,
            "普通附件加多个 404 非空诊断正文不得突破同一共享字节上限：{}",
            probe.actual_bytes.get()
        );
        assert_eq!(
            probe.actual_bytes.get(),
            normal_bytes.len() as u64 + diagnostic
        );
        let live_dir = library.locate(&live).unwrap().dir;
        assert_eq!(
            fs::read(live_dir.join("files/new-object.bin")).unwrap(),
            normal_bytes
        );
        assert!(library.item(&purged).is_err());
        let manifest = peer_manifest(root.path(), &purged);
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], false);

        let pending_budget = AttachmentBudget::with_limits(16, 50);
        let pending_probe = DiagnosticStorage::new(&remote, diagnostic);
        library
            .sync_pull_with_budget(&pending_probe, pending_budget)
            .unwrap();
        assert!(
            pending_probe.actual_bytes.get() <= 50,
            "多个待补 404 诊断正文累计不得突破共享上限：{}",
            pending_probe.actual_bytes.get()
        );
        assert_eq!(pending_probe.actual_bytes.get(), diagnostic);
        assert_eq!(
            pending_probe
                .gets
                .borrow()
                .iter()
                .filter(|key| key.starts_with("attachments/"))
                .count(),
            1
        );

        for reference in &old_refs {
            let name = format!("{ATTACHMENTS_PREFIX}{}", reference.sha256);
            fs::rename(parked.join(&name), remote.root().join(&name)).unwrap();
        }
        let complete_probe = CountingGetStorage::new(&remote);
        library
            .sync_pull_with_budget(
                &complete_probe,
                AttachmentBudget::with_limits(16, old_refs.iter().map(|r| r.bytes).sum()),
            )
            .unwrap();
        let complete: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(complete["complete"], true);
        assert_eq!(
            complete["attachments"].as_array().unwrap().len(),
            old_refs.len()
        );
        assert!(library.item(&purged).is_err());
        assert!(
            !complete_probe
                .attachment_gets()
                .contains(&format!("attachments/{}", normal_ref.sha256))
        );
    }


    #[test]
    fn insufficient_diagnostic_budget_defers_mixed_batch_and_pending_without_misclassification() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, purged, live, old_refs, _normal_ref, normal_bytes) =
            mixed_batch_fixture(root.path());
        let parked = root.path().join("parked-deferred-refs");
        fs::create_dir_all(parked.join("attachments")).unwrap();
        for reference in &old_refs {
            let name = format!("{ATTACHMENTS_PREFIX}{}", reference.sha256);
            fs::rename(remote.root().join(&name), parked.join(&name)).unwrap();
        }
        let diagnostic = 40u64;
        let first_budget = AttachmentBudget::with_limits(
            16,
            normal_bytes.len() as u64 + old_refs[0].bytes,
        );
        let probe = DiagnosticStorage::new(&remote, diagnostic);
        let first = library.sync_pull_with_budget(&probe, first_budget).unwrap();
        assert_eq!(first.batches, 1);
        assert_eq!(
            probe.actual_bytes.get(),
            normal_bytes.len() as u64 + old_refs[0].bytes,
            "诊断正文余额不足时只能用剩余额度，不得超限"
        );
        let manifest = peer_manifest(root.path(), &purged);
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], false);
        let missing = record["missing"].as_array().unwrap();
        assert_eq!(missing.len(), old_refs.len());
        for entry in missing {
            assert_eq!(
                entry["reason"], "pending",
                "余额不足时不得误判为 missing/invalid：{entry}"
            );
        }
        assert!(library.item(&purged).is_err());
        assert_eq!(
            fs::read(library.locate(&live).unwrap().dir.join("files/new-object.bin")).unwrap(),
            normal_bytes
        );

        let pending_budget = AttachmentBudget::with_limits(16, 50);
        let pending_probe = DiagnosticStorage::new(&remote, diagnostic);
        library
            .sync_pull_with_budget(&pending_probe, pending_budget)
            .unwrap();
        assert_eq!(pending_probe.actual_bytes.get(), diagnostic);
        let partial: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(partial["complete"], false);
        assert!(
            partial["missing"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["reason"] == "missing"),
            "下一轮余额足够后应继续完成可靠分类"
        );

        for reference in &old_refs {
            let name = format!("{ATTACHMENTS_PREFIX}{}", reference.sha256);
            fs::rename(parked.join(&name), remote.root().join(&name)).unwrap();
        }
        let complete_probe = CountingGetStorage::new(&remote);
        library
            .sync_pull_with_budget(
                &complete_probe,
                AttachmentBudget::with_limits(16, old_refs.iter().map(|r| r.bytes).sum()),
            )
            .unwrap();
        let complete: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(complete["complete"], true);
        assert_eq!(
            complete["attachments"].as_array().unwrap().len(),
            old_refs.len()
        );
        assert!(library.item(&purged).is_err());
        assert!(
            !complete_probe
                .attachment_gets()
                .iter()
                .any(|key| key.contains(&_normal_ref.sha256))
        );
    }


    fn write_synthetic_pending(
        library: &Fullfold,
        item_id: &str,
        change_id: &str,
        reference: &AttachmentRef,
    ) {
        let archive = library
            .info()
            .root
            .join(".fullfold/sync/purge-recovery");
        fs::create_dir_all(archive.join("manifests")).unwrap();
        fs::create_dir_all(archive.join("retry")).unwrap();
        let stem = format!(
            "{:x}",
            Sha256::digest(format!("{item_id}\n{change_id}"))
        );
        let change = SyncChange {
            change_id: change_id.to_string(),
            item_id: item_id.to_string(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields {
                    deleted_at: Some(FieldChange {
                        value: None,
                        base_version: None,
                    }),
                    ..Default::default()
                },
                base: ChangeBase {
                    recovery_attachments: Some(vec![reference.clone()]),
                    ..Default::default()
                },
                attachments: Vec::new(),
            },
        };
        let manifest = serde_json::json!({
            "change": change,
            "attachments": [],
            "complete": false,
            "missing": [{
                "path": reference.path,
                "sha256": reference.sha256,
                "bytes": reference.bytes,
                "reason": "pending"
            }]
        });
        fs::write(
            archive.join("manifests").join(format!("{stem}.json")),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let marker = serde_json::json!({
            "item_id": item_id,
            "change_id": change_id,
            "plan_complete": true
        });
        fs::write(
            archive.join("retry").join(format!("{stem}.json")),
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PendingStorageMode {
        Permission,
        Auth,
        Success,
    }

    struct PendingStorage<'a> {
        inner: &'a LocalDirStorage,
        mode: std::cell::Cell<PendingStorageMode>,
        calls: std::cell::RefCell<Vec<(String, u64)>>,
        payloads: BTreeMap<String, Vec<u8>>,
    }

    impl<'a> PendingStorage<'a> {
        fn new(inner: &'a LocalDirStorage, mode: PendingStorageMode) -> Self {
            Self {
                inner,
                mode: std::cell::Cell::new(mode),
                calls: std::cell::RefCell::new(Vec::new()),
                payloads: BTreeMap::new(),
            }
        }

        fn with_payload(mut self, reference: &AttachmentRef, bytes: &[u8]) -> Self {
            self.payloads.insert(
                format!("{ATTACHMENTS_PREFIX}{}", reference.sha256),
                bytes.to_vec(),
            );
            self
        }

        fn attempt(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
            self.calls
                .borrow_mut()
                .push((key.to_string(), max_bytes));
            if let Some(bytes) = self.payloads.get(key) {
                return match self.mode.get() {
                    PendingStorageMode::Success => BoundedAttempt {
                        outcome: Ok(BoundedObject::Found(bytes.clone())),
                        bytes_read: bytes.len() as u64,
                    },
                    PendingStorageMode::Auth => BoundedAttempt {
                        outcome: Err(CoreError::cloud_sync_request(
                            "凭据已失效".to_string(),
                            std::io::ErrorKind::PermissionDenied,
                            true,
                            None,
                        )),
                        bytes_read: 5,
                    },
                    PendingStorageMode::Permission => BoundedAttempt {
                        outcome: Err(CoreError::cloud_sync_request(
                            "S3 凭据权限不足".to_string(),
                            std::io::ErrorKind::PermissionDenied,
                            false,
                            None,
                        )),
                        bytes_read: 40,
                    },
                };
            }
            BoundedAttempt {
                outcome: Ok(BoundedObject::Missing),
                bytes_read: 0,
            }
        }
    }

    impl SyncStorage for PendingStorage<'_> {
        fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
            self.inner.get(key)
        }
        fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
            let attempt = self.attempt(key, max_bytes);
            attempt.outcome
        }
        fn get_bounded_accounted(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
            let attempt = self.attempt(key, max_bytes);
            match attempt.outcome {
                Ok(object) => Ok(BoundedRead {
                    object,
                    bytes_read: attempt.bytes_read,
                }),
                Err(error) => Err(error),
            }
        }
        fn get_bounded_with_usage(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
            self.attempt(key, max_bytes)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
            self.inner.put(key, bytes)
        }
        fn list(&self, prefix: &str) -> Result<Vec<String>> {
            self.inner.list(prefix)
        }
        fn put_if_version(
            &self,
            key: &str,
            bytes: &[u8],
            expected: Option<&str>,
        ) -> Result<ConditionalPut> {
            self.inner.put_if_version(key, bytes, expected)
        }
    }

    fn pending_two_task_fixture(
        root: &std::path::Path,
    ) -> (
        Fullfold,
        LocalDirStorage,
        AttachmentRef,
        AttachmentRef,
        Vec<u8>,
        Vec<u8>,
    ) {
        let library = Fullfold::open(&root.join("lib")).unwrap();
        library.sync_enable().unwrap();
        let remote = LocalDirStorage::new(root.join("remote"));
        let header = RemoteLibrary {
            protocol: SYNC_PROTOCOL,
            library_id: library.info().id,
        };
        remote
            .put("library.json", &serde_json::to_vec(&header).unwrap())
            .unwrap();
        let payload_a = vec![b'a'; 16];
        let payload_b = vec![b'b'; 16];
        let ref_a = ref_for("files/a.bin", &payload_a);
        let ref_b = ref_for("files/b.bin", &payload_b);
        write_synthetic_pending(&library, "synthetic_a", "peer_a", &ref_a);
        write_synthetic_pending(&library, "synthetic_b", "peer_b", &ref_b);
        (library, remote, ref_a, ref_b, payload_a, payload_b)
    }

    #[test]
    fn pending_error_bytes_are_charged_before_any_next_request() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, ref_a, ref_b, payload_a, payload_b) =
            pending_two_task_fixture(root.path());
        let storage = PendingStorage::new(&remote, PendingStorageMode::Permission)
            .with_payload(&ref_a, &payload_a)
            .with_payload(&ref_b, &payload_b);
        let error = library
            .sync_pull_with_budget(&storage, AttachmentBudget::with_limits(2, 50))
            .unwrap_err();
        assert!(!error.cloud_sync_auth_failed(), "{error}");
        assert!(error.to_string().contains("权限"), "{error}");
        let calls = storage.calls.borrow();
        assert_eq!(
            calls.len(),
            1,
            "first permission error consumed 40/50 bytes and 1/2 objects; second pending must not be requested: {calls:?}"
        );
        assert!(
            calls[0].0.starts_with("attachments/"),
            "unexpected call {calls:?}"
        );
    }

    #[test]
    fn pending_auth_failure_pauses_all_requests_and_reconnects_later() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, ref_a, ref_b, payload_a, payload_b) =
            pending_two_task_fixture(root.path());
        let storage = PendingStorage::new(&remote, PendingStorageMode::Auth)
            .with_payload(&ref_a, &payload_a)
            .with_payload(&ref_b, &payload_b);
        let error = library
            .sync_pull_with_budget(&storage, AttachmentBudget::with_limits(4, 100))
            .unwrap_err();
        assert!(error.cloud_sync_auth_failed(), "{error}");
        assert_eq!(
            storage.calls.borrow().len(),
            1,
            "authentication failure must pause before the second pending request"
        );

        storage.mode.set(PendingStorageMode::Success);
        library
            .sync_pull_with_budget(&storage, AttachmentBudget::with_limits(4, 100))
            .unwrap();
        let archive = library.info().root.join(".fullfold/sync/purge-recovery");
        let retry_entries = fs::read_dir(archive.join("retry"))
            .map(|entries| entries.filter_map(|entry| entry.ok()).count())
            .unwrap_or(0);
        assert_eq!(retry_entries, 0, "reconnect must finish pending manifests");
        for ref_item in [&ref_a, &ref_b] {
            let manifest_path = archive.join("manifests").join(format!(
                "{:x}.json",
                Sha256::digest(format!(
                    "{}\n{}",
                    if ref_item.sha256 == ref_a.sha256 { "synthetic_a" } else { "synthetic_b" },
                    if ref_item.sha256 == ref_a.sha256 { "peer_a" } else { "peer_b" }
                ))
            ));
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(manifest_path).unwrap()).unwrap();
            assert_eq!(record["complete"], true);
            assert_eq!(record["attachments"].as_array().unwrap().len(), 1);
        }
    }


    fn mixed_incremental_batch_fixture(
        root: &std::path::Path,
    ) -> (
        Fullfold,
        LocalDirStorage,
        String,
        String,
        Vec<AttachmentRef>,
        AttachmentRef,
        Vec<u8>,
    ) {
        let remote = LocalDirStorage::new(root.join("remote"));
        let library = Fullfold::open(&root.join("lib")).unwrap();
        let purged = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(80),
                    filename: "purged.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        let live = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(81),
                    filename: "live.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        library.sync_enable().unwrap();
        library.sync_push(&remote).unwrap();
        library.trash(std::slice::from_ref(&purged)).unwrap();
        library.sync_push(&remote).unwrap();
        assert_eq!(library.empty_trash().unwrap(), vec![purged.clone()]);

        let payloads: [(&str, &[u8]); 4] = [
            ("files/inline/new.png", b"new-inline-bytes"),
            ("files/content.md", b"peer-old-body---"),
            ("files/inline/old.png", b"peer-old-inline-"),
            ("files/cover.png", b"peer-old-cover--"),
        ];
        let mut refs = Vec::new();
        for (path, bytes) in payloads {
            let reference = ref_for(path, bytes);
            remote
                .put(&format!("{ATTACHMENTS_PREFIX}{}", reference.sha256), bytes)
                .unwrap();
            refs.push(reference);
        }
        let normal_bytes = vec![b'n'; 200];
        let normal_ref = ref_for("files/new-object.bin", &normal_bytes);
        remote
            .put(
                &format!("{ATTACHMENTS_PREFIX}{}", normal_ref.sha256),
                &normal_bytes,
            )
            .unwrap();
        let peer = "peer_device";
        let library_id = library.info().id;
        let normal_change = SyncChange {
            change_id: format!("{peer}-2"),
            item_id: live.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase::default(),
                attachments: vec![normal_ref.clone()],
            },
        };
        let purged_change = SyncChange {
            change_id: format!("{peer}-1"),
            item_id: purged.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields {
                    deleted_at: Some(FieldChange {
                        value: None,
                        base_version: None,
                    }),
                    ..Default::default()
                },
                base: ChangeBase {
                    recovery_attachments: Some(refs.clone()),
                    ..Default::default()
                },
                attachments: vec![refs[0].clone()],
            },
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            seq: 1,
            changes: vec![normal_change, purged_change],
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id,
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        (
            library,
            remote,
            purged,
            live,
            refs,
            normal_ref,
            normal_bytes,
        )
    }

    #[test]
    fn mixed_incremental_preflight_deferred_persists_normal_and_hands_off_recovery() {
        let root = tempfile::tempdir().unwrap();
        let (library, remote, purged, live, refs, normal_ref, normal_bytes) =
            mixed_incremental_batch_fixture(root.path());
        let delta = refs[0].clone();
        let delta_key = format!("{ATTACHMENTS_PREFIX}{}", delta.sha256);
        let parked = root.path().join("parked-delta");
        fs::rename(remote.root().join(&delta_key), &parked).unwrap();
        let diagnostic = 40u64;
        let budget = AttachmentBudget::with_limits(8, normal_bytes.len() as u64 + delta.bytes);
        let probe = DiagnosticStorage::new(&remote, diagnostic);
        let first = library.sync_pull_with_budget(&probe, budget).unwrap();
        assert_eq!(first.batches, 1, "普通对象必须先落盘并推进游标");
        assert_eq!(
            library
                .sync_status()
                .unwrap()
                .cursors
                .get("peer_device")
                .copied(),
            Some(1)
        );
        assert_eq!(
            probe.actual_bytes.get(),
            normal_bytes.len() as u64 + delta.bytes,
            "普通大对象 + 截断诊断只能使用本次共享字节上限"
        );
        let live_dir = library.locate(&live).unwrap().dir;
        assert_eq!(
            fs::read(live_dir.join("files/new-object.bin")).unwrap(),
            normal_bytes
        );
        assert!(library.item(&purged).is_err());
        let manifest = peer_manifest(root.path(), &purged);
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(record["complete"], false);
        let missing = record["missing"].as_array().unwrap();
        assert_eq!(missing.len(), refs.len());
        for entry in missing {
            assert_eq!(entry["reason"], "pending", "{entry}");
        }

        drop(library);
        let reopened = Fullfold::open(&root.path().join("lib")).unwrap();
        fs::rename(&parked, remote.root().join(&delta_key)).unwrap();
        let second_probe = CountingGetStorage::new(&remote);
        reopened
            .sync_pull_with_budget(
                &second_probe,
                AttachmentBudget::with_limits(8, refs.iter().map(|r| r.bytes).sum()),
            )
            .unwrap();
        let complete: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(complete["complete"], true);
        assert_eq!(complete["attachments"].as_array().unwrap().len(), refs.len());
        assert!(reopened.item(&purged).is_err());
        assert_eq!(
            fs::read(reopened.locate(&live).unwrap().dir.join("files/new-object.bin")).unwrap(),
            normal_bytes
        );
        assert!(
            !second_probe
                .attachment_gets()
                .contains(&format!("attachments/{}", normal_ref.sha256)),
            "重启后待补不得重复下载已落盘的普通对象"
        );
    }


    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TerminalMode {
        Auth,
        RetryAfter,
        Success,
    }

    struct TerminalPendingStorage<'a> {
        inner: &'a LocalDirStorage,
        mode: std::cell::Cell<TerminalMode>,
        calls: std::cell::RefCell<Vec<String>>,
        payloads: BTreeMap<String, Vec<u8>>,
    }

    impl<'a> TerminalPendingStorage<'a> {
        fn new(inner: &'a LocalDirStorage, mode: TerminalMode) -> Self {
            Self {
                inner,
                mode: std::cell::Cell::new(mode),
                calls: std::cell::RefCell::new(Vec::new()),
                payloads: BTreeMap::new(),
            }
        }
        fn with_payload(mut self, reference: &AttachmentRef, bytes: &[u8]) -> Self {
            self.payloads
                .insert(format!("{ATTACHMENTS_PREFIX}{}", reference.sha256), bytes.to_vec());
            self
        }
        fn bounded(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
            self.calls
                .borrow_mut()
                .push(format!("get_bounded:{key}"));
            if let Some(bytes) = self.payloads.get(key) {
                return match self.mode.get() {
                    TerminalMode::Success => BoundedAttempt {
                        outcome: Ok(BoundedObject::Found(bytes.clone())),
                        bytes_read: bytes.len() as u64,
                    },
                    TerminalMode::Auth => BoundedAttempt {
                        outcome: Err(CoreError::cloud_sync_request(
                            "凭据失效".to_string(),
                            std::io::ErrorKind::PermissionDenied,
                            true,
                            None,
                        )),
                        bytes_read: 5,
                    },
                    TerminalMode::RetryAfter => BoundedAttempt {
                        outcome: Err(CoreError::cloud_sync_request(
                            "请求限流".to_string(),
                            std::io::ErrorKind::WouldBlock,
                            false,
                            Some(std::time::Duration::from_secs(7)),
                        )),
                        bytes_read: 5,
                    },
                };
            }
            self.inner.get_bounded_with_usage(key, max_bytes)
        }
    }

    impl SyncStorage for TerminalPendingStorage<'_> {
        fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
            self.calls.borrow_mut().push(format!("get:{key}"));
            self.inner.get(key)
        }
        fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
            self.bounded(key, max_bytes).outcome
        }
        fn get_bounded_accounted(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
            let attempt = self.bounded(key, max_bytes);
            match attempt.outcome {
                Ok(object) => Ok(BoundedRead {
                    object,
                    bytes_read: attempt.bytes_read,
                }),
                Err(error) => Err(error),
            }
        }
        fn get_bounded_with_usage(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
            self.bounded(key, max_bytes)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
            self.calls.borrow_mut().push(format!("put:{key}"));
            self.inner.put(key, bytes)
        }
        fn list(&self, prefix: &str) -> Result<Vec<String>> {
            self.calls.borrow_mut().push(format!("list:{prefix}"));
            self.inner.list(prefix)
        }
        fn get_with_version(
            &self,
            key: &str,
        ) -> Result<Option<crate::sync::VersionedBytes>> {
            self.calls.borrow_mut().push(format!("version:{key}"));
            self.inner.get_with_version(key)
        }
        fn put_if_version(
            &self,
            key: &str,
            bytes: &[u8],
            expected: Option<&str>,
        ) -> Result<ConditionalPut> {
            self.calls.borrow_mut().push(format!("cas:{key}"));
            self.inner.put_if_version(key, bytes, expected)
        }
    }

    fn pending_terminal_batch_fixture(
        root: &std::path::Path,
    ) -> (
        Fullfold,
        LocalDirStorage,
        String,
        AttachmentRef,
        Vec<u8>,
        AttachmentRef,
        Vec<u8>,
        AttachmentRef,
        Vec<u8>,
    ) {
        let library = Fullfold::open(&root.join("lib")).unwrap();
        let live = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(81),
                    filename: "live.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        library.sync_enable().unwrap();
        let remote = LocalDirStorage::new(root.join("remote"));
        let header = RemoteLibrary {
            protocol: SYNC_PROTOCOL,
            library_id: library.info().id,
        };
        remote
            .put("library.json", &serde_json::to_vec(&header).unwrap())
            .unwrap();
        let normal_bytes = vec![b'n'; 64];
        let normal_ref = ref_for("files/new-object.bin", &normal_bytes);
        remote
            .put(
                &format!("{ATTACHMENTS_PREFIX}{}", normal_ref.sha256),
                &normal_bytes,
            )
            .unwrap();
        let peer = "peer_device";
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library.info().id,
            device_id: peer.to_string(),
            seq: 1,
            changes: vec![SyncChange {
                change_id: format!("{peer}-2"),
                item_id: live.clone(),
                device_version: 1,
                body: ChangeBody::Update {
                    fields: ChangeFields::default(),
                    base: ChangeBase::default(),
                    attachments: vec![normal_ref.clone()],
                },
            }],
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id: library.info().id,
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        let payload_a = vec![b'a'; 16];
        let payload_b = vec![b'b'; 16];
        let ref_a = ref_for("files/pending-a.bin", &payload_a);
        let ref_b = ref_for("files/pending-b.bin", &payload_b);
        write_synthetic_pending(&library, "synthetic_a", "peer_a", &ref_a);
        write_synthetic_pending(&library, "synthetic_b", "peer_b", &ref_b);
        let state = library.info().root.join(".fullfold/sync/state.db");
        let conn = rusqlite::Connection::open(&state).unwrap();
        conn.execute(
            "INSERT INTO meta(key, value) VALUES('sync_pending_first', '1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )
        .unwrap();
        (
            library,
            remote,
            live,
            normal_ref,
            normal_bytes,
            ref_a,
            payload_a,
            ref_b,
            payload_b,
        )
    }

    #[test]
    fn terminal_pending_error_stops_outer_sync_before_ordinary_remote_reads() {
        for mode in [TerminalMode::Auth, TerminalMode::RetryAfter] {
            let root = tempfile::tempdir().unwrap();
            let (
                library,
                remote,
                live,
                normal_ref,
                normal_bytes,
                ref_a,
                payload_a,
                ref_b,
                payload_b,
            ) = pending_terminal_batch_fixture(root.path());
            let storage = TerminalPendingStorage::new(&remote, mode)
                .with_payload(&ref_a, &payload_a)
                .with_payload(&ref_b, &payload_b);
            let error = library.sync_pull(&storage).unwrap_err();
            match mode {
                TerminalMode::Auth => assert!(error.cloud_sync_auth_failed(), "{error}"),
                TerminalMode::RetryAfter => assert_eq!(
                    error.cloud_sync_retry_after(),
                    Some(std::time::Duration::from_secs(7)),
                    "Retry-After 必须原样保留：{error}"
                ),
                TerminalMode::Success => unreachable!(),
            }
            let calls = storage.calls.borrow();
            let pending_key = format!("get_bounded:attachments/{}", ref_a.sha256);
            let terminal_at = calls
                .iter()
                .position(|call| call == &pending_key)
                .unwrap_or_else(|| panic!("未观察到首个待补请求：{calls:?}"));
            assert_eq!(
                terminal_at,
                calls.len() - 1,
                "终止错误后不得再发出任何普通远端 GET/请求：{calls:?}"
            );
            assert_eq!(
                library
                    .sync_status()
                    .unwrap()
                    .cursors
                    .get("peer_device")
                    .copied()
                    .unwrap_or(0),
                0,
                "终止错误后游标不得推进"
            );
            let live_dir = library.locate(&live).unwrap().dir;
            assert!(
                !live_dir.join("files/new-object.bin").exists(),
                "终止错误后普通批次不得落盘"
            );
            drop(calls);

            storage.mode.set(TerminalMode::Success);
            library.sync_pull(&storage).unwrap();
            assert_eq!(
                library
                    .sync_status()
                    .unwrap()
                    .cursors
                    .get("peer_device")
                    .copied(),
                Some(1),
                "重新授权/等待后原顺序应恢复正常"
            );
            assert_eq!(
                fs::read(library.locate(&live).unwrap().dir.join("files/new-object.bin")).unwrap(),
                normal_bytes
            );
            let archive = library.info().root.join(".fullfold/sync/purge-recovery");
            assert_eq!(
                fs::read_dir(archive.join("retry"))
                    .map(|entries| entries.filter_map(|e| e.ok()).count())
                    .unwrap_or(0),
                0
            );
            let normal_key = format!("get_bounded:attachments/{}", normal_ref.sha256);
            assert!(
                storage.calls.borrow().iter().any(|call| call == &normal_key),
                "恢复后普通附件应被正常读取"
            );
        }
    }

    fn scaled_reverse_mixed_fixture(
        root: &std::path::Path,
        purged_first: bool,
    ) -> (
        Fullfold,
        LocalDirStorage,
        String,
        String,
        Vec<AttachmentRef>,
        AttachmentRef,
        Vec<u8>,
        Vec<u8>,
    ) {
        let remote = LocalDirStorage::new(root.join("remote"));
        let library = Fullfold::open(&root.join("lib")).unwrap();
        let purged = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(80),
                    filename: "purged.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        let live = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(81),
                    filename: "live.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        library.sync_enable().unwrap();
        library.sync_push(&remote).unwrap();
        library.trash(std::slice::from_ref(&purged)).unwrap();
        library.sync_push(&remote).unwrap();
        assert_eq!(library.empty_trash().unwrap(), vec![purged.clone()]);

        let normal_bytes = vec![b'n'; 3072];
        let normal_ref = ref_for("files/new-object.bin", &normal_bytes);
        remote
            .put(
                &format!("{ATTACHMENTS_PREFIX}{}", normal_ref.sha256),
                &normal_bytes,
            )
            .unwrap();
        let delta_bytes = vec![b'd'; 1024];
        let delta_ref = ref_for("files/inline/new.png", &delta_bytes);
        // delta intentionally missing from remote to trigger a 2 KiB 404 diagnostic.
        let old1_bytes = vec![b'o'; 256];
        let old2_bytes = vec![b'p'; 256];
        let old1 = ref_for("files/content.md", &old1_bytes);
        let old2 = ref_for("files/cover.png", &old2_bytes);
        for reference in [&old1, &old2] {
            let bytes = if reference.sha256 == old1.sha256 { &old1_bytes } else { &old2_bytes };
            remote
                .put(
                    &format!("{ATTACHMENTS_PREFIX}{}", reference.sha256),
                    bytes,
                )
                .unwrap();
        }
        let refs = vec![delta_ref.clone(), old1, old2];
        let peer = "peer_device";
        let library_id = library.info().id;
        let normal_change = SyncChange {
            change_id: format!("{peer}-2"),
            item_id: live.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase::default(),
                attachments: vec![normal_ref.clone()],
            },
        };
        let purged_change = SyncChange {
            change_id: format!("{peer}-1"),
            item_id: purged.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields {
                    deleted_at: Some(FieldChange {
                        value: None,
                        base_version: None,
                    }),
                    ..Default::default()
                },
                base: ChangeBase {
                    recovery_attachments: Some(refs.clone()),
                    ..Default::default()
                },
                attachments: vec![delta_ref.clone()],
            },
        };
        let changes = if purged_first {
            vec![purged_change, normal_change]
        } else {
            vec![normal_change, purged_change]
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            seq: 1,
            changes,
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id,
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        (
            library,
            remote,
            purged,
            live,
            refs,
            normal_ref,
            normal_bytes,
            delta_bytes,
        )
    }

    #[test]
    fn reverse_mixed_batch_prioritizes_ordinary_object_and_closes_pending_after_restart() {
        for purged_first in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let (library, remote, purged, live, refs, normal_ref, normal_bytes, delta_bytes) =
                scaled_reverse_mixed_fixture(root.path(), purged_first);
            let budget = AttachmentBudget::with_limits(8, 4096);
            let probe = DiagnosticStorage::new(&remote, 2048);
            let first = library.sync_pull_with_budget(&probe, budget).unwrap();
            assert_eq!(
                first.batches, 1,
                "两种条目顺序都必须先落盘普通对象（purged_first={purged_first}）"
            );
            assert_eq!(
                probe.actual_bytes.get(),
                4096,
                "普通3072 + 清空诊断最多只能读取剩余1024 字节（purged_first={purged_first}）"
            );
            assert_eq!(
                library
                    .sync_status()
                    .unwrap()
                    .cursors
                    .get("peer_device")
                    .copied(),
                Some(1)
            );
            assert_eq!(
                fs::read(library.locate(&live).unwrap().dir.join("files/new-object.bin")).unwrap(),
                normal_bytes
            );
            assert!(library.item(&purged).is_err());
            let manifest = peer_manifest(root.path(), &purged);
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            assert_eq!(record["complete"], false);
            assert_eq!(record["missing"].as_array().unwrap().len(), refs.len());
            for entry in record["missing"].as_array().unwrap() {
                assert_eq!(entry["reason"], "pending", "{entry}");
            }

            drop(library);
            let reopened = Fullfold::open(&root.path().join("lib")).unwrap();
            let delta_key = format!("{ATTACHMENTS_PREFIX}{}", refs[0].sha256);
            remote.put(&delta_key, &delta_bytes).unwrap();
            let second_probe = CountingGetStorage::new(&remote);
            reopened
                .sync_pull_with_budget(
                    &second_probe,
                    AttachmentBudget::with_limits(8, refs.iter().map(|r| r.bytes).sum()),
                )
                .unwrap();
            let complete: serde_json::Value =
                serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            assert_eq!(complete["complete"], true);
            assert_eq!(complete["attachments"].as_array().unwrap().len(), refs.len());
            assert!(reopened.item(&purged).is_err());
            assert_eq!(
                fs::read(reopened.locate(&live).unwrap().dir.join("files/new-object.bin")).unwrap(),
                normal_bytes
            );
            assert!(
                !second_probe
                    .attachment_gets()
                    .contains(&format!("attachments/{}", normal_ref.sha256)),
                "重启后待补闭合不得重下普通对象（purged_first={purged_first}）"
            );
        }
    }


    #[test]
    fn shared_hash_between_ordinary_and_purged_is_fetched_once_as_ordinary() {
        let root = tempfile::tempdir().unwrap();
        let remote = LocalDirStorage::new(root.path().join("remote"));
        let library = Fullfold::open(&root.path().join("lib")).unwrap();
        let purged = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(80),
                    filename: "purged.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        let live = library
            .import(
                vec![ImportSource::Bytes {
                    bytes: png(81),
                    filename: "live.png".to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone();
        library.sync_enable().unwrap();
        library.sync_push(&remote).unwrap();
        library.trash(std::slice::from_ref(&purged)).unwrap();
        library.sync_push(&remote).unwrap();
        assert_eq!(library.empty_trash().unwrap(), vec![purged.clone()]);
        let shared_bytes = vec![b's'; 128];
        let shared = ref_for("files/shared.bin", &shared_bytes);
        remote
            .put(
                &format!("{ATTACHMENTS_PREFIX}{}", shared.sha256),
                &shared_bytes,
            )
            .unwrap();
        let peer = "peer_device";
        let library_id = library.info().id;
        let purged_change = SyncChange {
            change_id: format!("{peer}-1"),
            item_id: purged.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields {
                    deleted_at: Some(FieldChange {
                        value: None,
                        base_version: None,
                    }),
                    ..Default::default()
                },
                base: ChangeBase {
                    recovery_attachments: Some(vec![shared.clone()]),
                    ..Default::default()
                },
                attachments: vec![shared.clone()],
            },
        };
        let normal_change = SyncChange {
            change_id: format!("{peer}-2"),
            item_id: live.clone(),
            device_version: 1,
            body: ChangeBody::Update {
                fields: ChangeFields::default(),
                base: ChangeBase::default(),
                attachments: vec![shared.clone()],
            },
        };
        let batch = RemoteBatch {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            seq: 1,
            changes: vec![purged_change, normal_change],
        };
        remote
            .put(&batch_key(peer, 1), &serde_json::to_vec(&batch).unwrap())
            .unwrap();
        let progress = DeviceProgress {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            device_id: peer.to_string(),
            latest_seq: 1,
        };
        remote
            .put(&progress_key(peer), &serde_json::to_vec(&progress).unwrap())
            .unwrap();
        let probe = CountingGetStorage::new(&remote);
        let report = library
            .sync_pull_with_budget(
                &probe,
                AttachmentBudget::with_limits(2, shared_bytes.len() as u64),
            )
            .unwrap();
        assert_eq!(report.batches, 1);
        assert_eq!(
            probe.attachment_gets(),
            vec![format!("attachments/{}", shared.sha256)],
            "同一哈希同时被普通条目与清空条目引用时只能按普通对象下载一次"
        );
        assert_eq!(
            fs::read(library.locate(&live).unwrap().dir.join("files/shared.bin")).unwrap(),
            shared_bytes
        );
        assert!(library.item(&purged).is_err());
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(peer_manifest(root.path(), &purged)).unwrap())
                .unwrap();
        assert_eq!(record["complete"], true);
        assert_eq!(record["attachments"].as_array().unwrap().len(), 1);
    }
}
