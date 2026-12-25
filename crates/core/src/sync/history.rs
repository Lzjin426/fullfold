//! 版本历史回溯与恢复：沿远端提交父链读取历史，恢复到旧树时写新提交而不改写历史。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::sync::conflict::VersionEntry;
use crate::sync::engine::{
    CONFLICT_EXHAUSTED_MESSAGE, FinishInfo, MAX_HEAD_CAS_ATTEMPTS, SyncEngine, SyncOutcome,
    SyncOutcomeStatus,
};
use crate::sync::objects::{self, TransferStats};
use crate::sync::protocol::{Commit, Head, ObjectKey, ProtocolError, Tree, is_valid_sha256_hex};
use crate::sync::remote::{RemoteErrorKind, SyncRemote};
use crate::sync::report::{count_item_diff, format_hhmm};
use crate::sync::scope::strip_scope;
use crate::sync::snapshot::{Snapshot, SnapshotOptions, apply_to_library};
use crate::sync::state::{LibrarySyncState, SyncError, VERSION_HISTORY_RETENTION_DAYS};
use crate::sync::video::{build_apply_target, collect_video_paths};
use crate::util::new_ulid;

/// 版本历史最多返回条数。
const MAX_VERSION_ENTRIES: usize = 200;
/// 回溯父链时最多读取的提交数（防止异常环路或超长历史）。
const MAX_SCANNED_COMMITS: usize = 1000;

/// 某历史版本里一篇文章的只读预览。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionPreview {
    /// 目标版本 `files/content.md` 的全文。
    pub content_md: String,
    /// 目标版本 `item.json` 的标题（缺失或损坏时为 `None`）。
    pub title: Option<String>,
}

fn short_commit(commit: &str) -> String {
    commit.chars().take(8).collect()
}

fn load_commit(remote: &dyn SyncRemote, commit_sha: &str) -> Result<Commit, SyncError> {
    if !is_valid_sha256_hex(commit_sha) {
        return Err(SyncError::Protocol(ProtocolError::InvalidSha256(
            commit_sha.to_string(),
        )));
    }
    let key = ObjectKey::Commit(commit_sha.to_string());
    let bytes = objects::get_untracked(remote, &key)?.ok_or_else(|| {
        SyncError::Protocol(ProtocolError::InvalidField(format!(
            "远端缺少提交对象 m/{commit_sha}"
        )))
    })?;
    let commit = Commit::parse(&bytes)?;
    if commit.sha() != commit_sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: commit_sha.to_string(),
            actual: commit.sha(),
        }));
    }
    Ok(commit)
}

fn load_tree(remote: &dyn SyncRemote, tree_sha: &str) -> Result<Tree, SyncError> {
    if !is_valid_sha256_hex(tree_sha) {
        return Err(SyncError::Protocol(ProtocolError::InvalidSha256(
            tree_sha.to_string(),
        )));
    }
    let key = ObjectKey::Tree(tree_sha.to_string());
    let bytes = objects::get_untracked(remote, &key)?.ok_or_else(|| {
        SyncError::Protocol(ProtocolError::InvalidField(format!(
            "远端缺少树对象 t/{tree_sha}"
        )))
    })?;
    let tree = Tree::parse(&bytes)?;
    if tree.sha() != tree_sha {
        return Err(SyncError::Protocol(ProtocolError::HashMismatch {
            expected: tree_sha.to_string(),
            actual: tree.sha(),
        }));
    }
    Ok(tree)
}

impl SyncEngine {
    /// 列出远端版本历史（沿父链回溯，保留近 30 天内最多 200 条，按时间倒序）。
    ///
    /// 当前远端头部指向的提交始终包含并标记 `current=true`；网络或对象缺失返回明确错误。
    pub fn version_history(
        &self,
        remote: &dyn SyncRemote,
        now_ms: i64,
    ) -> Result<Vec<VersionEntry>, SyncError> {
        let Some(head_ref) = remote.get_head()? else {
            return Ok(Vec::new());
        };
        let state = self.load_state()?;
        let history_map: BTreeMap<&str, &crate::sync::state::HistoryEntry> = state
            .history
            .iter()
            .map(|entry| (entry.commit.as_str(), entry))
            .collect();
        let retention_ms = VERSION_HISTORY_RETENTION_DAYS as i64 * 86_400_000;
        let cutoff = now_ms.saturating_sub(retention_ms);
        let head_commit_sha = head_ref.head.commit.clone();

        let mut entries: Vec<VersionEntry> = Vec::new();
        let mut visited: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        queue.push_back(head_commit_sha.clone());
        let mut scanned = 0usize;
        while let Some(commit_sha) = queue.pop_front() {
            if !visited.insert(commit_sha.clone()) {
                continue;
            }
            if scanned >= MAX_SCANNED_COMMITS {
                break;
            }
            scanned += 1;
            let commit = load_commit(remote, &commit_sha)?;
            let is_current = commit_sha == head_commit_sha;
            if is_current || commit.time_ms >= cutoff {
                let hist = history_map.get(commit_sha.as_str());
                let summary = hist
                    .map(|entry| entry.summary.clone())
                    .filter(|summary| !summary.trim().is_empty())
                    .unwrap_or_else(|| commit.message.clone());
                let device_name = if commit.device_name.trim().is_empty() {
                    hist.map(|entry| entry.device_name.clone())
                        .unwrap_or_default()
                } else {
                    commit.device_name.clone()
                };
                entries.push(VersionEntry {
                    commit: commit_sha.clone(),
                    tree: commit.tree.clone(),
                    time_ms: commit.time_ms,
                    device: commit.device.clone(),
                    device_name,
                    message: commit.message.clone(),
                    summary,
                    current: is_current,
                });
            }
            for parent in &commit.parents {
                if !visited.contains(parent) {
                    queue.push_back(parent.clone());
                }
            }
        }
        entries.sort_by(|a, b| {
            b.time_ms
                .cmp(&a.time_ms)
                .then_with(|| b.commit.cmp(&a.commit))
        });
        if entries.len() > MAX_VERSION_ENTRIES {
            let current = entries.iter().find(|entry| entry.current).cloned();
            entries.truncate(MAX_VERSION_ENTRIES);
            if let Some(current) = current {
                if !entries.iter().any(|entry| entry.current) {
                    entries.pop();
                    entries.push(current);
                }
            }
        }
        Ok(entries)
    }

    /// 恢复到指定历史版本：校验提交与树对象后，以头部 CAS 创建新提交（父为当前头部），
    /// 再把目标树快照按同步规则落盘到本地；旧提交与历史全部保留。
    pub fn restore_version(
        &self,
        remote: &dyn SyncRemote,
        commit: &str,
        now_ms: i64,
    ) -> Result<SyncOutcome, SyncError> {
        let mut state = self.load_state()?;
        let result = self.restore_version_inner(remote, commit, now_ms, &mut state);
        if let Err(error) = &result {
            if !super::engine::is_cancelled_error(error) {
                let _ = self.record_error(&mut state, error);
            }
        }
        result
    }

    /// 只读预览某历史提交里一篇文章的标题与正文（不写盘、不改同步状态）。
    ///
    /// 沿 `commit -> tree` 定位该条目 `<dir>/files/content.md` 并按树条目校验 SHA-256；
    /// 本地找不到该条目或目标树无正文返回 `Ok(None)`。`item.json` 可读时附带标题，
    /// 缺失或损坏时仅省略标题，不影响正文预览。
    pub fn version_article_preview(
        &self,
        remote: &dyn SyncRemote,
        commit_sha: &str,
        item_id: &str,
        now_ms: i64,
    ) -> Result<Option<VersionPreview>, SyncError> {
        let _ = now_ms;
        let Some((dir, _)) = super::conflict::find_item_dir(self.root(), item_id)? else {
            return Ok(None);
        };
        let commit = load_commit(remote, commit_sha)?;
        let tree = load_tree(remote, &commit.tree)?;
        let content_path = format!("{dir}/files/content.md");
        let Some(content_entry) = tree
            .entries
            .iter()
            .find(|entry| entry.path == content_path)
        else {
            return Ok(None);
        };
        let mut stats = TransferStats::default();
        let bytes = objects::download_entry_bytes(remote, content_entry, &mut stats)?;
        let content_md = String::from_utf8_lossy(&bytes).into_owned();
        let title = tree
            .entries
            .iter()
            .find(|entry| entry.path == format!("{dir}/item.json"))
            .and_then(|entry| {
                objects::download_entry_bytes(remote, entry, &mut stats)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                    .and_then(|value| value.get("title").and_then(|t| t.as_str()).map(str::to_string))
                    .filter(|title| !title.trim().is_empty())
            });
        Ok(Some(VersionPreview { content_md, title }))
    }

    fn restore_version_inner(
        &self,
        remote: &dyn SyncRemote,
        commit_sha: &str,
        now_ms: i64,
        state: &mut LibrarySyncState,
    ) -> Result<SyncOutcome, SyncError> {
        if !state.sync_started() || !state.sync_scope.any_selected() {
            return Ok(SyncOutcome {
                status: SyncOutcomeStatus::ScopeNotStarted,
                head_commit: None,
                seq: None,
                uploaded_objects: 0,
                downloaded_objects: 0,
                uploaded_bytes: 0,
                downloaded_bytes: 0,
                report: None,
                conflicts: Vec::new(),
                summary: "尚未选择同步范围并开始同步，未上传任何内容。".to_string(),
            });
        }
        let target_commit = load_commit(remote, commit_sha)?;
        let target_tree_sha = target_commit.tree.clone();
        let target_tree = load_tree(remote, &target_tree_sha)?;
        let mut stats = TransferStats::default();

        // 头部 CAS：冲突重读当前头重试，最多 MAX_HEAD_CAS_ATTEMPTS 次。
        let mut created: Option<(Commit, crate::sync::remote::HeadRef)> = None;
        for _ in 0..MAX_HEAD_CAS_ATTEMPTS {
            let Some(head_ref) = remote.get_head()? else {
                return Err(SyncError::Invalid(
                    "远端还没有同步历史，无法恢复版本".to_string(),
                ));
            };
            let head_commit = load_commit(remote, &head_ref.head.commit)?;
            if head_commit.tree == target_tree_sha {
                state.last_error = None;
                self.paths().save_state(state)?;
                return Ok(SyncOutcome {
                    status: SyncOutcomeStatus::UpToDate,
                    head_commit: Some(head_ref.head.commit.clone()),
                    seq: Some(head_ref.head.seq),
                    uploaded_objects: 0,
                    downloaded_objects: 0,
                    uploaded_bytes: 0,
                    downloaded_bytes: 0,
                    report: None,
                    conflicts: Vec::new(),
                    summary: "已是最新".to_string(),
                });
            }
            let seq = head_ref.head.seq.saturating_add(1);
            let message = format!("恢复版本 {}", short_commit(commit_sha));
            let new_commit = Commit::new(
                seq,
                target_tree_sha.clone(),
                vec![head_ref.head.commit.clone()],
                self.device().id.clone(),
                self.device().name.clone(),
                now_ms,
                message,
            );
            objects::upload_commit_object(remote, &new_commit, &mut stats)?;
            let new_head = Head::new(
                seq,
                new_commit.sha(),
                format!("head-{}", new_ulid()),
                now_ms,
                self.device().id.clone(),
            );
            match remote.put_head(Some(&head_ref), &new_head) {
                Ok(returned) => {
                    created = Some((new_commit, returned));
                    break;
                }
                Err(error) if matches!(error.kind, RemoteErrorKind::Conflict { .. }) => {
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let (new_commit, returned_head) =
            created.ok_or_else(|| SyncError::Conflict(CONFLICT_EXHAUSTED_MESSAGE.to_string()))?;

        // 重建目标树快照并只落盘所选范围（未选分类绝不下载/覆盖本地）。
        let scope = state.sync_scope;
        let local = Snapshot::from_library(
            self.root(),
            &SnapshotOptions {
                scope,
                tombstones: state.tombstones.clone(),
            },
        )?;
        let target =
            objects::build_remote_snapshot(remote, &target_tree, &target_tree_sha, &mut stats)?;
        let mut video_paths = collect_video_paths(&local, Some(self.root()));
        video_paths.extend(collect_video_paths(&target, None));
        let mut merged_snap = strip_scope(&target, &scope, &video_paths, false)?;
        if scope.videos {
            for path in &video_paths {
                let chosen = local
                    .assets
                    .get(path)
                    .or_else(|| target.assets.get(path))
                    .or_else(|| local.assets.get(path));
                if let Some(entry) = chosen {
                    merged_snap.assets.insert(path.clone(), entry.clone());
                }
            }
            merged_snap.rebuild_tree()?;
        }
        let apply_target = build_apply_target(
            &merged_snap,
            &local,
            &video_paths,
            scope.videos,
            self.root(),
        )?;

        let staging = objects::staging_path(self.root(), &new_ulid());
        let apply_result = {
            let content_files = &merged_snap.content_files;
            let mut fetch = |entry: &crate::sync::protocol::TreeEntry, dest: &std::path::Path| {
                if entry.path.ends_with("/files/content.md") {
                    if let Some(bytes) = content_files.get(&entry.path) {
                        if bytes.len() as u64 == entry.size
                            && crate::sync::protocol::sha256_hex(bytes) == entry.sha
                        {
                            return objects::install_bytes(dest, bytes, &staging);
                        }
                    }
                }
                objects::download_entry_to_file(remote, entry, dest, &staging, &mut stats)
            };
            apply_to_library(self.root(), &apply_target, &local, &mut fetch)
        };
        objects::cleanup_staging(&staging);
        let apply_report = apply_result?;

        let summary = format!(
            "{} 已恢复到版本 {}",
            format_hhmm(now_ms),
            short_commit(commit_sha)
        );
        let downloaded_items = count_item_diff(&merged_snap, &local);
        let downloaded_files = apply_report.written_assets;
        self.finish_success(
            state,
            now_ms,
            FinishInfo {
                head_commit: &returned_head.head.commit,
                seq: returned_head.head.seq,
                tree_sha: &target_tree_sha,
                snapshot: &target,
                history_commit: &new_commit,
                summary: &summary,
                uploaded_items: 0,
                downloaded_items,
                uploaded_files: 0,
                downloaded_files,
                conflicts: 0,
                append_log: true,
                write_cache: true,
            },
        )?;
        Ok(SyncOutcome {
            status: SyncOutcomeStatus::Restored {
                seq: returned_head.head.seq,
            },
            head_commit: Some(returned_head.head.commit.clone()),
            seq: Some(returned_head.head.seq),
            uploaded_objects: stats.uploaded_objects,
            downloaded_objects: stats.downloaded_objects,
            uploaded_bytes: stats.uploaded_bytes,
            downloaded_bytes: stats.downloaded_bytes,
            report: None,
            conflicts: Vec::new(),
            summary,
        })
    }
}
