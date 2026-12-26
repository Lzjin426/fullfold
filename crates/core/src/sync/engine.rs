//! 云同步引擎：上传/下载/分块续传/头部 CAS/状态缓存/日志/退避。
//!
//! 所有本地图库写入只经 [`apply_to_library`]（沙箱临时文件 + 原子改名）；同步状态、
//! 基线缓存、冲突草稿与首次备份全部位于图库外的 `<config_dir>/sync/`。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub use crate::sync::backoff::BackoffPolicy;
use crate::sync::baseline::{load_baseline_cache, write_baseline_cache};
use crate::sync::merge::{merge_snapshots, MergeContext, MergeReport};
use crate::sync::objects::{self, TransferStats};
use crate::sync::progress::{
    is_paused_error, oversize_notice, NoopSyncControl, ProgressTracker, SkippedOversize,
    SyncControl,
};
use crate::sync::protocol::{sha256_hex, Commit, Head, ObjectKey, ProtocolError, Tree, TreeEntry};
use crate::sync::remote::{HeadRef, RemoteError, RemoteErrorKind, SyncRemote};
use crate::sync::report::{build_summary, count_asset_diff, count_item_diff, recompute_asset_report};
use crate::sync::scope::{reattach_unselected, strip_scope_cow, SyncScope, SyncStartState};
use crate::sync::snapshot::{apply_to_library, Snapshot, SnapshotOptions};
use crate::sync::state::{
    create_first_backup, DeviceIdentity, HistoryEntry, LibrarySyncState, SavedHead, SyncError,
    SyncLogEntry, SyncPaths,
};
use crate::sync::video::{build_apply_target_cow, collect_video_paths};
use crate::util::new_ulid;

/// 头部条件写冲突时单次 `sync_once` 的最大重试次数。
pub const MAX_HEAD_CAS_ATTEMPTS: usize = 5;
/// 头部冲突重试耗尽后的用户文案。
pub(crate) const CONFLICT_EXHAUSTED_MESSAGE: &str = "远端头部持续变化，请稍后重试";

/// 单次同步的结果分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcomeStatus {
    /// 本地与远端一致，无需提交或落盘。
    UpToDate,
    /// 仅本机有改动并已上传新提交。
    Uploaded {
        /// 新提交序号。
        seq: u64,
    },
    /// 拉取并应用了远端更新（未创建新提交）。
    Downloaded {
        /// 当前远端提交序号。
        seq: u64,
    },
    /// 合并了双方改动并上传新提交。
    Merged {
        /// 新提交序号。
        seq: u64,
    },
    /// 恢复到某个历史版本并创建了新提交（历史旧提交保留）。
    Restored {
        /// 恢复产生的新提交序号。
        seq: u64,
    },
    /// 同步开关关闭（零远端请求）。
    Disabled,
    /// 同步已暂停（零远端请求）。
    Paused,
    /// 新连接尚未选择同步范围并明确开始（零远端请求）。
    ScopeNotStarted,
}

/// 一次同步的完整结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    /// 结果分类。
    pub status: SyncOutcomeStatus,
    /// 同步后的远端头部提交哈希。
    pub head_commit: Option<String>,
    /// 同步后的提交序号。
    pub seq: Option<u64>,
    /// 本次上传对象数（含树/提交对象）。
    pub uploaded_objects: usize,
    /// 本次下载对象数。
    pub downloaded_objects: usize,
    /// 本次上传原始字节数。
    pub uploaded_bytes: u64,
    /// 本次下载原始字节数。
    pub downloaded_bytes: u64,
    /// 合并报告（首次推送与无变化时为 `None`）。
    pub report: Option<MergeReport>,
    /// 本次生成并落盘的冲突草稿。
    pub conflicts: Vec<crate::sync::merge::ConflictRecordDraft>,
    /// 面向用户的大白话摘要。
    pub summary: String,
}

/// 云同步引擎：绑定一个图库根目录、库外状态目录与本机设备身份。
pub struct SyncEngine {
    root: PathBuf,
    paths: SyncPaths,
    device: DeviceIdentity,
    library_id: String,
}

pub(crate) struct FinishInfo<'a> {
    pub(crate) head_commit: &'a str,
    pub(crate) seq: u64,
    pub(crate) tree_sha: &'a str,
    pub(crate) snapshot: &'a Snapshot,
    pub(crate) history_commit: &'a Commit,
    pub(crate) summary: &'a str,
    pub(crate) uploaded_items: usize,
    pub(crate) downloaded_items: usize,
    pub(crate) uploaded_files: usize,
    pub(crate) downloaded_files: usize,
    pub(crate) conflicts: usize,
    pub(crate) append_log: bool,
    pub(crate) write_cache: bool,
}

impl SyncEngine {
    /// 打开指定图库的同步引擎。
    ///
    /// 只读取库根 `<meta>/library.json` 取 `library.id`，不向图库目录写任何文件；
    /// 设备身份与状态目录位于 `config_dir` 下。
    pub fn open(root: &Path, config_dir: &Path, device_name: &str) -> Result<Self, SyncError> {
        let library_path = crate::meta_dir(root).join("library.json");
        let bytes = fs::read(&library_path).map_err(|error| {
            SyncError::Io(format!(
                "读取 {} 失败：{error}",
                library_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("library.json")
            ))
        })?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)?;
        let library_id = value
            .get("id")
            .and_then(|id| id.as_str())
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| SyncError::Invalid("library.json 缺少 id".to_string()))?
            .to_string();
        let device = DeviceIdentity::load_or_create(config_dir, device_name)?;
        let paths = SyncPaths::for_library(config_dir, library_id.clone());
        Ok(Self {
            root: root.to_path_buf(),
            paths,
            device,
            library_id,
        })
    }

    /// 图库根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 该图库的库外同步路径集合。
    pub fn paths(&self) -> &SyncPaths {
        &self.paths
    }

    /// 本机设备身份。
    pub fn device(&self) -> &DeviceIdentity {
        &self.device
    }

    /// 所属图库 ID。
    pub fn library_id(&self) -> &str {
        &self.library_id
    }

    /// 读取库外同步状态（不存在时返回默认状态）。
    pub fn load_state(&self) -> Result<LibrarySyncState, SyncError> {
        self.paths.load_state()
    }

    /// 轻量只读检查远端头部：只读取本地状态并调用一次 `remote.get_head()`，
    /// 不做 `Snapshot::from_library` 全库扫描，也不下载/上传任何对象。
    pub fn remote_head(
        &self,
        remote: &dyn SyncRemote,
    ) -> Result<Option<SavedHead>, SyncError> {
        let _state = self.load_state()?;
        if remote.is_cancelled() {
            return Err(SyncError::Remote(RemoteError::new(RemoteErrorKind::Cancelled)));
        }
        let head = remote.get_head()?;
        if remote.is_cancelled() {
            return Err(SyncError::Remote(RemoteError::new(RemoteErrorKind::Cancelled)));
        }
        Ok(head.map(|head_ref| SavedHead {
            commit: head_ref.head.commit,
            seq: head_ref.head.seq,
        }))
    }

    /// 更新并原子保存同步开关（设置页使用）；不改变显式开始状态门。
    pub fn set_options(
        &self,
        sync_enabled: bool,
        paused: bool,
        sync_videos: bool,
    ) -> Result<LibrarySyncState, SyncError> {
        let mut state = self.load_state()?;
        state.sync_enabled = sync_enabled;
        state.paused = paused;
        state.sync_scope.videos = sync_videos;
        self.paths.save_state(&state)?;
        Ok(state)
    }

    /// 保存范围选择与显式开始状态（`Started` 为唯一放行上传的状态）。
    pub fn save_scope(
        &self,
        scope: SyncScope,
        start: SyncStartState,
    ) -> Result<LibrarySyncState, SyncError> {
        let mut state = self.load_state()?;
        state.sync_scope = scope;
        // 空选择永不放行：即使请求 Started 也降级为 NotStarted。
        state.sync_start = if scope.any_selected() {
            start
        } else {
            SyncStartState::NotStarted
        };
        if state.sync_start.is_started() {
            state.sync_enabled = true;
            state.paused = false;
            state.last_error = None;
        }
        self.paths.save_state(&state)?;
        Ok(state)
    }

    /// 明确开始同步：持久化选择与 `Started` 门并清除暂停/错误；空选择拒绝。
    pub fn start_sync_scope(&self, scope: SyncScope) -> Result<LibrarySyncState, SyncError> {
        if !scope.any_selected() {
            return Err(SyncError::Invalid("请至少选择一类内容。".to_string()));
        }
        self.save_scope(scope, SyncStartState::Started)
    }

    /// 「稍后设置」：记住勾选但保持未开始（重启后不自动上传）。
    pub fn defer_sync_scope(&self, scope: SyncScope) -> Result<LibrarySyncState, SyncError> {
        self.save_scope(scope, SyncStartState::Deferred)
    }

    fn empty_outcome(status: SyncOutcomeStatus, summary: &str) -> SyncOutcome {
        SyncOutcome {
            status,
            head_commit: None,
            seq: None,
            uploaded_objects: 0,
            downloaded_objects: 0,
            uploaded_bytes: 0,
            downloaded_bytes: 0,
            report: None,
            conflicts: Vec::new(),
            summary: summary.to_string(),
        }
    }

    pub(crate) fn record_error(
        &self,
        state: &mut LibrarySyncState,
        error: &SyncError,
    ) -> Result<(), SyncError> {
        state.last_error = Some(error.human_message());
        self.paths.save_state(state)
    }

    /// 执行一次同步。
    ///
    /// 关闭或暂停时零远端请求；首次同步前先做本机元数据备份；头部条件写冲突时
    /// 重读远端并重新合并（最多 [`MAX_HEAD_CAS_ATTEMPTS`] 次）。
    pub fn sync_once(
        &self,
        remote: &dyn SyncRemote,
        now_ms: i64,
    ) -> Result<SyncOutcome, SyncError> {
        self.sync_once_with(remote, now_ms, &NoopSyncControl)
    }

    /// 带暂停控制与真实进度回调的同步入口。
    ///
    /// - 暂停在对象/分块安全边界生效，返回 [`SyncOutcomeStatus::Paused`] 并保留断点进度；
    /// - 进度与已完成对象键节流落盘到库外 `sync-progress.json`；
    /// - 成功完成后清理断点进度；损坏/缺失的进度文件按不存在处理。
    pub fn sync_once_with(
        &self,
        remote: &dyn SyncRemote,
        now_ms: i64,
        control: &dyn SyncControl,
    ) -> Result<SyncOutcome, SyncError> {
        let mut state = self.load_state()?;
        if !state.sync_enabled {
            return Ok(Self::empty_outcome(
                SyncOutcomeStatus::Disabled,
                "同步已关闭",
            ));
        }
        if state.paused || control.is_paused() || remote.is_paused() {
            return Ok(Self::empty_outcome(
                SyncOutcomeStatus::Paused,
                "同步已暂停，已保留上传进度。",
            ));
        }
        if !state.sync_started() || !state.sync_scope.any_selected() {
            return Ok(Self::empty_outcome(
                SyncOutcomeStatus::ScopeNotStarted,
                "尚未选择同步范围并开始同步，未上传任何内容。",
            ));
        }
        if remote.is_cancelled() {
            return Err(SyncError::Remote(RemoteError::new(RemoteErrorKind::Cancelled)));
        }
        self.paths.ensure_dirs()?;
        if !state.backup_done {
            match create_first_backup(&self.root, &self.paths, now_ms) {
                Ok(_) => {
                    state.backup_done = true;
                    self.paths.save_state(&state)?;
                }
                Err(error) => {
                    if !is_cancelled_error(&error) {
                        let _ = self.record_error(&mut state, &error);
                    }
                    return Err(error);
                }
            }
        }
        let tracker = ProgressTracker::new(&self.paths, &self.library_id, control, now_ms);
        let mut stats = TransferStats::default();
        for _ in 0..MAX_HEAD_CAS_ATTEMPTS {
            match self.run_attempt(remote, now_ms, &state, &mut stats, &tracker, control) {
                Ok(outcome) => {
                    if outcome.status == SyncOutcomeStatus::Paused {
                        tracker.flush(true);
                        return Ok(outcome);
                    }
                    tracker.finish_clear();
                    // 主同步成功后尽力发布 catalog；内部吞掉一切失败，绝不影响本次结果。
                    if !(control.is_paused() || remote.is_paused()) {
                        crate::sync::catalog::publish::publish_catalog_best_effort(
                            &self.root,
                            &self.library_id,
                            &self.paths,
                            remote,
                            now_ms,
                            &state.sync_scope,
                        );
                    }
                    return Ok(outcome);
                }
                // 仅显式暂停哨兵走 Paused 分支：并发按下暂停时到达的真远端错误
                //（429/5xx 等）仍按失败记录并保留错误分类，不被暂停吞掉。
                Err(error) if is_paused_error(&error) => {
                    tracker.flush(true);
                    let skipped = tracker.skipped_oversize();
                    let summary = if skipped.is_empty() {
                        "同步已暂停，已保留上传进度。".to_string()
                    } else {
                        format!(
                            "同步已暂停，已保留上传进度；{}",
                            oversize_notice(skipped.len())
                        )
                    };
                    return Ok(Self::paused_outcome(&stats, &summary));
                }
                Err(error) if is_head_conflict(&error) => continue,
                Err(error) => {
                    if !is_cancelled_error(&error) {
                        tracker.flush(true);
                        let _ = self.record_error(&mut state, &error);
                    }
                    return Err(error);
                }
            }
        }
        tracker.flush(true);
        state.last_error = Some(CONFLICT_EXHAUSTED_MESSAGE.to_string());
        let _ = self.paths.save_state(&state);
        Err(SyncError::Conflict(CONFLICT_EXHAUSTED_MESSAGE.to_string()))
    }

    fn paused_outcome(stats: &TransferStats, summary: &str) -> SyncOutcome {
        SyncOutcome {
            status: SyncOutcomeStatus::Paused,
            head_commit: None,
            seq: None,
            uploaded_objects: stats.uploaded_objects,
            downloaded_objects: stats.downloaded_objects,
            uploaded_bytes: stats.uploaded_bytes,
            downloaded_bytes: stats.downloaded_bytes,
            report: None,
            conflicts: Vec::new(),
            summary: summary.to_string(),
        }
    }

    fn run_attempt(
        &self,
        remote: &dyn SyncRemote,
        now_ms: i64,
        state: &LibrarySyncState,
        stats: &mut TransferStats,
        tracker: &ProgressTracker<'_>,
        control: &dyn SyncControl,
    ) -> Result<SyncOutcome, SyncError> {
        if remote.is_cancelled() {
            return Err(SyncError::Remote(RemoteError::new(RemoteErrorKind::Cancelled)));
        }
        if control.is_paused() || remote.is_paused() {
            return Err(SyncError::Paused);
        }
        tracker.begin_scan();
        let scope = state.sync_scope;
        let local = Snapshot::from_library_with_progress(
            &self.root,
            &SnapshotOptions {
                scope,
                tombstones: state.tombstones.clone(),
            },
            &mut |items, files, bytes| {
                if control.is_paused() || remote.is_paused() {
                    return Err(SyncError::Paused);
                }
                tracker.scan_update(items, files, bytes);
                Ok(())
            },
        )?;
        tracker.flush(true);
        if control.is_paused() || remote.is_paused() {
            return Err(SyncError::Paused);
        }
        let head_ref = remote.get_head()?;
        let Some(head_ref) = head_ref else {
            return self.initial_push(remote, now_ms, state, local, stats, tracker, control);
        };

        let commit_key = ObjectKey::Commit(head_ref.head.commit.clone());
        let commit_bytes = objects::get_untracked(remote, &commit_key)?.ok_or_else(|| {
            SyncError::Protocol(ProtocolError::InvalidField(format!(
                "远端缺少提交对象 m/{}",
                head_ref.head.commit
            )))
        })?;
        let commit = Commit::parse(&commit_bytes)?;
        if commit.sha() != head_ref.head.commit {
            return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                expected: head_ref.head.commit.clone(),
                actual: commit.sha(),
            }));
        }
        let tree_key = ObjectKey::Tree(commit.tree.clone());
        let tree_bytes = objects::get_untracked(remote, &tree_key)?.ok_or_else(|| {
            SyncError::Protocol(ProtocolError::InvalidField(format!(
                "远端缺少树对象 t/{}",
                commit.tree
            )))
        })?;
        let tree = Tree::parse(&tree_bytes)?;
        if tree.sha() != commit.tree {
            return Err(SyncError::Protocol(ProtocolError::HashMismatch {
                expected: commit.tree.clone(),
                actual: tree.sha(),
            }));
        }

        // 无变化快速路径：本地树已与远端一致，不重建远端快照、不写本地库。
        if local.tree_sha == commit.tree {
            let summary = if local.skipped_oversize.is_empty() {
                "已是最新".to_string()
            } else {
                format!(
                    "其余内容已是最新；{}",
                    oversize_notice(local.skipped_oversize.len())
                )
            };
            let status = SyncOutcomeStatus::UpToDate;
            let needs_baseline = state.baseline_commit.as_deref()
                != Some(head_ref.head.commit.as_str())
                || state.baseline_tree.as_deref() != Some(commit.tree.as_str());
            let cache_missing = !self.paths.cache_dir().join("baseline.json").is_file();
            self.finish_success(
                state,
                now_ms,
                FinishInfo {
                    head_commit: &head_ref.head.commit,
                    seq: head_ref.head.seq,
                    tree_sha: &commit.tree,
                    snapshot: &local,
                    history_commit: &commit,
                    summary: &summary,
                    uploaded_items: 0,
                    downloaded_items: 0,
                    uploaded_files: 0,
                    downloaded_files: 0,
                    conflicts: 0,
                    append_log: false,
                    write_cache: needs_baseline || cache_missing,
                },
            )?;
            return Ok(SyncOutcome {
                status,
                head_commit: Some(head_ref.head.commit),
                seq: Some(head_ref.head.seq),
                uploaded_objects: 0,
                downloaded_objects: 0,
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                report: None,
                conflicts: Vec::new(),
                summary,
            });
        }

        // 远端头部仍等于上次基线且基线缓存完好时，直接复用缓存快照，避免重复下载。
        let base_is_head = state.baseline_commit.as_deref()
            == Some(head_ref.head.commit.as_str());
        let cached_head = if base_is_head {
            load_baseline_cache(
                &self.paths,
                &head_ref.head.commit,
                Some(commit.tree.as_str()),
            )
            .filter(|snapshot| snapshot.tree_sha == commit.tree)
        } else {
            None
        };
        let theirs_from_cache = cached_head.is_some();
        tracker.begin_download();

        // 远端已前进时先尝试读取上次基线缓存：命中则传给远端快照重建复用未变更的
        // 条目/正文对象，避免将全部 item.json 与 content.md 重新 GET 一遍。
        // 缓存缺失/损坏不在 UpToDate 判定前触发远端重建，保持原错误顺序不变。
        let mut base_owned: Option<Snapshot> = None;
        let mut base_needs_rebuild = false;
        if !base_is_head {
            if let Some(baseline_commit) = state.baseline_commit.as_deref() {
                match load_baseline_cache(
                    &self.paths,
                    baseline_commit,
                    state.baseline_tree.as_deref(),
                ) {
                    Some(cached) => base_owned = Some(cached),
                    None => base_needs_rebuild = true,
                }
            }
        }

        let mut theirs = match cached_head {
            Some(snapshot) => snapshot,
            None => objects::build_remote_snapshot_with_base(
                remote,
                &tree,
                &commit.tree,
                stats,
                base_owned.as_ref(),
            )?,
        };
        theirs.skipped_oversize = local.skipped_oversize.clone();
        let mut video_paths = collect_video_paths(&local, Some(&self.root));
        video_paths.extend(collect_video_paths(&theirs, None));

        // 未选分类与视频关闭时本地树天然不含对应内容：对远端做同样的剥离后再比较，
        // 命中即 UpToDate；用完整远端快照写 baseline 缓存/状态，不落盘、不追加日志。
        if !scope.videos {
            let theirs_for_compare = strip_scope_cow(&theirs, &scope, &video_paths, true)?;
            if local.tree_sha == theirs_for_compare.tree_sha {
                let summary = if local.skipped_oversize.is_empty() {
                    "已是最新".to_string()
                } else {
                    format!(
                        "其余内容已是最新；{}",
                        oversize_notice(local.skipped_oversize.len())
                    )
                };
                let status = SyncOutcomeStatus::UpToDate;
                let needs_baseline = state.baseline_commit.as_deref()
                    != Some(head_ref.head.commit.as_str())
                    || state.baseline_tree.as_deref() != Some(commit.tree.as_str());
                let cache_missing = !self.paths.cache_dir().join("baseline.json").is_file();
                self.finish_success(
                    state,
                    now_ms,
                    FinishInfo {
                        head_commit: &head_ref.head.commit,
                        seq: head_ref.head.seq,
                        tree_sha: &commit.tree,
                        snapshot: &theirs,
                        history_commit: &commit,
                        summary: &summary,
                        uploaded_items: 0,
                        downloaded_items: 0,
                        uploaded_files: 0,
                        downloaded_files: 0,
                        conflicts: 0,
                        append_log: false,
                        write_cache: needs_baseline || cache_missing || !theirs_from_cache,
                    },
                )?;
                return Ok(SyncOutcome {
                    status,
                    head_commit: Some(head_ref.head.commit),
                    seq: Some(head_ref.head.seq),
                    uploaded_objects: 0,
                    downloaded_objects: 0,
                    uploaded_bytes: 0,
                    downloaded_bytes: 0,
                    report: None,
                    conflicts: Vec::new(),
                    summary,
                });
            }
        }

        let mut base_missing_note = false;
        if base_needs_rebuild {
            let baseline_commit = state
                .baseline_commit
                .as_deref()
                .expect("base_needs_rebuild 仅在存在基线提交时置位");
            match objects::rebuild_baseline_from_remote(remote, baseline_commit, stats) {
                Ok(snapshot) => base_owned = Some(snapshot),
                Err(error) if is_baseline_missing_or_corrupt(&error) => {
                    base_missing_note = true;
                }
                Err(error) => return Err(error),
            }
        }
        // 基线提交与远端头相同时直接借用同一份远端快照，避免整库深拷贝。
        let base: Option<&Snapshot> = if base_is_head {
            Some(&theirs)
        } else {
            base_owned.as_ref()
        };

        // ---------------- 视频原文件保护 ----------------
        if let Some(base) = base {
            video_paths.extend(collect_video_paths(base, None));
        }
        let theirs_m = strip_scope_cow(&theirs, &scope, &video_paths, true)?;
        let base_m = match base {
            Some(base) if !base_is_head => {
                Some(strip_scope_cow(base, &scope, &video_paths, true)?)
            }
            _ => None,
        };
        let base_m_for_merge: Option<&Snapshot> = if base_is_head {
            Some(theirs_m.as_ref())
        } else {
            base_m.as_ref().map(|cow| cow.as_ref())
        };
        let mut active_devices: BTreeSet<String> = BTreeSet::new();
        active_devices.insert(self.device.id.clone());
        if !commit.device.trim().is_empty() {
            active_devices.insert(commit.device.clone());
        }
        for entry in &state.history {
            if !entry.device.trim().is_empty() {
                active_devices.insert(entry.device.clone());
            }
        }
        for tombstone in &state.tombstones {
            if !tombstone.device.trim().is_empty() {
                active_devices.insert(tombstone.device.clone());
            }
            for seen in &tombstone.seen_by {
                if !seen.trim().is_empty() {
                    active_devices.insert(seen.clone());
                }
            }
        }
        let theirs_device = if commit.device.trim().is_empty() {
            crate::sync::merge::DEFAULT_THEIRS_DEVICE.to_string()
        } else {
            commit.device.clone()
        };
        let ctx = MergeContext::new(
            now_ms,
            self.device.id.clone(),
            theirs_device,
            active_devices.into_iter().collect(),
        );
        let merged0 = merge_snapshots(base_m_for_merge, &local, theirs_m.as_ref(), &ctx)?;
        let mut merged_snap = merged0.snapshot;
        // 超限跳过文件不参与本地删除语义：保留远端已有版本（不覆盖本地原件）。
        for skipped in &local.skipped_oversize {
            let existing = theirs
                .assets
                .get(&skipped.path)
                .or_else(|| base.and_then(|base| base.assets.get(&skipped.path)))
                .or_else(|| local.assets.get(&skipped.path));
            if let Some(entry) = existing {
                merged_snap.assets.insert(skipped.path.clone(), entry.clone());
            }
        }
        // 还原远端已有的未选分类内容（未选 ≠ 删除）与视频原文件；视频开启时本地优先。
        if scope.videos {
            for path in &video_paths {
                let chosen = local
                    .assets
                    .get(path)
                    .or_else(|| theirs.assets.get(path))
                    .or_else(|| base.and_then(|base| base.assets.get(path)));
                if let Some(entry) = chosen {
                    merged_snap.assets.insert(path.clone(), entry.clone());
                }
            }
            merged_snap.rebuild_tree()?;
        }
        reattach_unselected(&mut merged_snap, &theirs, &scope, &video_paths)?;
        // 落盘/上传只针对所选范围；远端已有未选内容保留在树中但从不上传也不下载。
        // 全选范围时 strip_scope_cow 直接借用 merged_snap，不再复制整库快照。
        let upload_view = strip_scope_cow(&merged_snap, &scope, &video_paths, false)?;
        let mut apply_target = build_apply_target_cow(
            upload_view.as_ref(),
            &local,
            &video_paths,
            scope.videos,
            &self.root,
        )?;
        if local
            .excluded_scope_paths
            .iter()
            .any(|path| !apply_target.excluded_scope_paths.contains(path))
        {
            apply_target
                .to_mut()
                .excluded_scope_paths
                .extend(local.excluded_scope_paths.iter().cloned());
        }
        let mut report = merged0.report;
        // 报告按实际落盘目标统计；未选分类/未下载视频不列入资产变更。
        // 超限跳过文件：本地原件绝不覆盖/删除，也不计入本轮资产变更。
        if local.skipped_oversize.is_empty() {
            recompute_asset_report(&mut report, &local, apply_target.as_ref());
        } else {
            let target_mut = apply_target.to_mut();
            for skipped in &local.skipped_oversize {
                target_mut.assets.remove(&skipped.path);
                target_mut.content_files.remove(&skipped.path);
            }
            let mut report_view = apply_target.as_ref().clone();
            for skipped in &local.skipped_oversize {
                report_view.assets.remove(&skipped.path);
            }
            recompute_asset_report(&mut report, &local, &report_view);
        }

        let mut conflicts = Vec::new();
        for draft in &report.conflicts {
            self.paths.write_conflict_json(&draft.id, draft)?;
            conflicts.push(draft.clone());
        }

        let remote_changed = match base {
            Some(base) => base.tree_sha != commit.tree,
            None => !theirs.items.is_empty() || !theirs.assets.is_empty(),
        };
        let mut new_commit: Option<Commit> = None;
        let final_head_ref: HeadRef;
        let status: SyncOutcomeStatus;
        if merged_snap.tree_sha != commit.tree {
            let seq = head_ref.head.seq.saturating_add(1);
            let message = format!("同步 {} 个条目", upload_view.items.len());
            let new = Commit::new(
                seq,
                merged_snap.tree_sha.clone(),
                vec![head_ref.head.commit.clone()],
                self.device.id.clone(),
                self.device.name.clone(),
                now_ms,
                message,
            );
            let batch = objects::upload_snapshot_objects(
                remote,
                &self.root,
                upload_view.as_ref(),
                tracker,
                control,
            );
            stats.uploaded_objects += batch.uploaded_objects;
            stats.uploaded_bytes = stats.uploaded_bytes.saturating_add(batch.uploaded_bytes);
            batch.result?;
            if control.is_paused() || remote.is_paused() {
                return Err(SyncError::Paused);
            }
            tracker.begin_finalizing();
            objects::upload_tree_object(remote, &merged_snap.tree, stats)?;
            if control.is_paused() || remote.is_paused() {
                return Err(SyncError::Paused);
            }
            objects::upload_commit_object(remote, &new, stats)?;
            if control.is_paused() || remote.is_paused() {
                return Err(SyncError::Paused);
            }
            let new_head = Head::new(
                seq,
                new.sha(),
                format!("head-{}", new_ulid()),
                now_ms,
                self.device.id.clone(),
            );
            let returned = remote.put_head(Some(&head_ref), &new_head)?;
            final_head_ref = returned;
            status = if remote_changed {
                SyncOutcomeStatus::Merged { seq }
            } else {
                SyncOutcomeStatus::Uploaded { seq }
            };
            new_commit = Some(new);
        } else {
            final_head_ref = head_ref;
            status = SyncOutcomeStatus::Downloaded {
                seq: final_head_ref.head.seq,
            };
        }

        // ---------------- 应用本地 ----------------
        let staging = objects::staging_path(&self.root, &new_ulid());
        let apply_result = {
            let content_files = &merged_snap.content_files;
            let mut fetch = |entry: &TreeEntry, dest: &Path| -> Result<(), SyncError> {
                if entry.path.ends_with("/files/content.md") {
                    if let Some(bytes) = content_files.get(&entry.path) {
                        if bytes.len() as u64 == entry.size && sha256_hex(bytes) == entry.sha {
                            return objects::install_bytes(dest, bytes, &staging);
                        }
                    }
                }
                objects::download_entry_to_file(remote, entry, dest, &staging, stats)
            };
            apply_to_library(&self.root, apply_target.as_ref(), &local, &mut fetch)
        };
        objects::cleanup_staging(&staging);
        let apply_report = apply_result?;

        let (uploaded_items, uploaded_files) = if new_commit.is_some() {
            (
                count_item_diff(&merged_snap, &theirs),
                count_asset_diff(&merged_snap, &theirs),
            )
        } else {
            (0, 0)
        };
        let downloaded_items = count_item_diff(upload_view.as_ref(), &local);
        let downloaded_files = apply_report.written_assets;
        let summary = append_oversize_note(
            build_summary(
                &status,
                now_ms,
                &commit.device_name,
                &report,
                uploaded_items,
                uploaded_files,
                downloaded_items,
                downloaded_files,
                base_missing_note,
            ),
            &local.skipped_oversize,
        );
        let history_commit = new_commit.as_ref().unwrap_or(&commit);
        self.finish_success(
            state,
            now_ms,
            FinishInfo {
                head_commit: &final_head_ref.head.commit,
                seq: final_head_ref.head.seq,
                tree_sha: &merged_snap.tree_sha,
                snapshot: &merged_snap,
                history_commit,
                summary: &summary,
                uploaded_items,
                downloaded_items,
                uploaded_files,
                downloaded_files,
                conflicts: report.conflicts.len(),
                append_log: true,
                write_cache: true,
            },
        )?;
        Ok(SyncOutcome {
            status,
            head_commit: Some(final_head_ref.head.commit),
            seq: Some(final_head_ref.head.seq),
            uploaded_objects: stats.uploaded_objects,
            downloaded_objects: stats.downloaded_objects,
            uploaded_bytes: stats.uploaded_bytes,
            downloaded_bytes: stats.downloaded_bytes,
            report: Some(report),
            conflicts,
            summary,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn initial_push(
        &self,
        remote: &dyn SyncRemote,
        now_ms: i64,
        state: &LibrarySyncState,
        local: Snapshot,
        stats: &mut TransferStats,
        tracker: &ProgressTracker<'_>,
        control: &dyn SyncControl,
    ) -> Result<SyncOutcome, SyncError> {
        let message = format!("首次同步 {} 个条目", local.items.len());
        let commit = Commit::new(
            1,
            local.tree_sha.clone(),
            Vec::new(),
            self.device.id.clone(),
            self.device.name.clone(),
            now_ms,
            message,
        );
        let batch = objects::upload_snapshot_objects(remote, &self.root, &local, tracker, control);
        stats.uploaded_objects += batch.uploaded_objects;
        stats.uploaded_bytes = stats.uploaded_bytes.saturating_add(batch.uploaded_bytes);
        batch.result?;
        if control.is_paused() || remote.is_paused() {
            return Err(SyncError::Paused);
        }
        tracker.begin_finalizing();
        objects::upload_tree_object(remote, &local.tree, stats)?;
        if control.is_paused() || remote.is_paused() {
            return Err(SyncError::Paused);
        }
        objects::upload_commit_object(remote, &commit, stats)?;
        if control.is_paused() || remote.is_paused() {
            return Err(SyncError::Paused);
        }
        let head = Head::new(
            1,
            commit.sha(),
            format!("head-{}", new_ulid()),
            now_ms,
            self.device.id.clone(),
        );
        let returned = remote.put_head(None, &head)?;
        let uploaded_items = local.items.len();
        let uploaded_files = local.assets.len();
        let status = SyncOutcomeStatus::Uploaded { seq: 1 };
        let summary = append_oversize_note(
            build_summary(
                &status,
                now_ms,
                &self.device.name,
                &MergeReport::default(),
                uploaded_items,
                uploaded_files,
                0,
                0,
                false,
            ),
            &local.skipped_oversize,
        );
        self.finish_success(
            state,
            now_ms,
            FinishInfo {
                head_commit: &returned.head.commit,
                seq: returned.head.seq,
                tree_sha: &local.tree_sha,
                snapshot: &local,
                history_commit: &commit,
                summary: &summary,
                uploaded_items,
                downloaded_items: 0,
                uploaded_files,
                downloaded_files: 0,
                conflicts: 0,
                append_log: true,
                write_cache: true,
            },
        )?;
        Ok(SyncOutcome {
            status,
            head_commit: Some(returned.head.commit),
            seq: Some(returned.head.seq),
            uploaded_objects: stats.uploaded_objects,
            downloaded_objects: stats.downloaded_objects,
            uploaded_bytes: stats.uploaded_bytes,
            downloaded_bytes: stats.downloaded_bytes,
            report: None,
            conflicts: Vec::new(),
            summary,
        })
    }

    pub(crate) fn finish_success(
        &self,
        state: &LibrarySyncState,
        now_ms: i64,
        info: FinishInfo<'_>,
    ) -> Result<(), SyncError> {
        let mut next = state.clone();
        next.last_head = Some(SavedHead {
            commit: info.head_commit.to_string(),
            seq: info.seq,
        });
        next.baseline_commit = Some(info.head_commit.to_string());
        next.baseline_tree = Some(info.tree_sha.to_string());
        let mut next_tombstones = info.snapshot.tombstones.clone();
        // 未选分类/未知 fail-safe 墓碑只保留在本机状态，不上传、不丢失。
        for tombstone in &state.tombstones {
            if crate::sync::scope::tombstone_is_unselected_or_unsafe(tombstone, &state.sync_scope) {
                next_tombstones.entry(tombstone.id.clone()).or_insert_with(|| tombstone.clone());
            }
        }
        next.tombstones = next_tombstones.values().cloned().collect();
        next.skipped_oversize = info.snapshot.skipped_oversize.clone();
        if info.write_cache {
            let _ = write_baseline_cache(&self.paths, info.head_commit, info.snapshot);
        }
        next.last_sync_ms = Some(now_ms);
        next.last_error = None;
        next.backup_done = true;
        let already_recorded = next
            .history
            .iter()
            .any(|entry| entry.commit == info.head_commit);
        if !already_recorded {
            next.record_history(
                HistoryEntry {
                    commit: info.head_commit.to_string(),
                    tree: info.tree_sha.to_string(),
                    parents: info.history_commit.parents.clone(),
                    time_ms: info.history_commit.time_ms,
                    device: info.history_commit.device.clone(),
                    device_name: info.history_commit.device_name.clone(),
                    message: info.history_commit.message.clone(),
                    summary: info.summary.to_string(),
                },
                now_ms,
            );
        } else {
            next.prune_history(now_ms);
        }
        if info.append_log {
            next.push_log(SyncLogEntry {
                at_ms: now_ms,
                summary: info.summary.to_string(),
                uploaded_items: info.uploaded_items,
                downloaded_items: info.downloaded_items,
                uploaded_files: info.uploaded_files,
                downloaded_files: info.downloaded_files,
                conflicts: info.conflicts,
            });
        }
        next.last_sync_summary = Some(info.summary.to_string());
        self.paths.save_state(&next)
    }
}

fn append_oversize_note(summary: String, skipped: &[SkippedOversize]) -> String {
    if skipped.is_empty() {
        return summary;
    }
    let note = oversize_notice(skipped.len());
    if summary.trim().is_empty() {
        note
    } else {
        format!("{summary}；{note}")
    }
}

/// 取消不是同步失败：不写入 `last_error`、不触发退避。
pub(crate) fn is_cancelled_error(error: &SyncError) -> bool {
    matches!(
        error,
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::Cancelled
        })
    )
}

fn is_head_conflict(error: &SyncError) -> bool {
    matches!(
        error,
        SyncError::Remote(RemoteError {
            kind: RemoteErrorKind::Conflict { .. }
        })
    )
}

/// 基线重建仅在基线对象确实缺失或内容损坏时降级 `base=None`；瞬时远端/本地
/// IO 错误必须透传，避免按首次合并把已删条目复活。
fn is_baseline_missing_or_corrupt(error: &SyncError) -> bool {
    match error {
        SyncError::Protocol(_) | SyncError::Json(_) | SyncError::Invalid(_) => true,
        SyncError::Remote(remote) => matches!(remote.kind, RemoteErrorKind::Protocol(_)),
        _ => false,
    }
}

