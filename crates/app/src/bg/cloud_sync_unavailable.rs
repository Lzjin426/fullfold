//! 后台运行环境不可用时的消息兜底（`cloud_sync_runtime` 的细分模块）。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::AtomicBool;

use fullfold_core::sync::SyncProgress;

use super::cloud_sync;
use super::cloud_sync_runtime::{send_if_current, send_update, CloudMsgSink};
use super::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use crate::state::cloud_sync::{
    CloudFailure, CloudLibraryTarget, CloudSyncSnapshot, CloudSyncTrigger, CloudSyncUpdate,
};
use crate::{Msg,};
use fullfold_core::sync::{DeployCheckpoint, HealthInfo, PairingCode, VersionEntry, VersionPreview, ConflictDetail, ConflictResolution};
use crate::state::cloud_sync::CloudSecret;

fn unavailable_update(
    target: &CloudLibraryTarget,
    trigger: CloudSyncTrigger,
    message: String,
) -> CloudSyncUpdate {
    CloudSyncUpdate {
        snapshot: CloudSyncSnapshot {
            library_gen: target.library_gen,
            library_id: target.library_id.clone(),
            connection: None,
            key_hint: None,
            enabled: false,
            paused: false,
            sync_videos: false,
            sync_scope: fullfold_core::sync::SyncScope::default(),
            sync_start: fullfold_core::sync::SyncStartState::NotStarted,
            last_sync_ms: None,
            last_sync_summary: None,
            last_error: Some(message.clone()),
            recent_log: Vec::new(),
            open_conflicts: Vec::new(),
            syncing: false,
            last_failure: Some(CloudFailure::other(message)),
            backoff_until_ms: None,
            backoff_attempts: 0,
            skipped_oversize: Vec::new(),
        },
        outcome: None,
        trigger,
    }
}

/// 运行环境不可用（配置目录缺失等）时，按任务类型回复对应失败，避免界面卡在加载/同步中。
pub(super) fn send_unavailable(
    cancel: &AtomicBool,
    sink: &CloudMsgSink,
    job: &CloudSyncJob,
    message: String,
) {
    let target = job.target();
    let generation = target.library_gen;
    let send_snapshot = |trigger: CloudSyncTrigger, message: String| {
        send_update(
            cancel,
            sink,
            unavailable_update(target, trigger, message),
        );
    };
    match job {
        CloudSyncJob::CloudSyncStop { .. } => {}
        CloudSyncJob::CloudSyncTest { .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                    library_gen: generation,
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncHistory { remote, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncHistory {
                    library_gen: generation,
                    remote: *remote,
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncVersionPreview { commit, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncVersionPreview {
                    library_gen: generation,
                    commit: commit.clone(),
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncDownloadVideo { item_id, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncVideoDownload {
                    library_gen: generation,
                    item_id: item_id.clone(),
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncResolveConflict { id, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncResolveResult {
                    library_gen: generation,
                    id: id.clone(),
                    result: Err(message.clone()),
                }),
            );
            send_snapshot(CloudSyncTrigger::ResolveConflict, message);
        }
        CloudSyncJob::CloudSyncUndoResolution { token, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncUndoResult {
                    library_gen: generation,
                    token: token.clone(),
                    result: Err(message.clone()),
                }),
            );
            send_snapshot(CloudSyncTrigger::UndoResolution, message);
        }
        CloudSyncJob::CloudSyncRestoreVersion { commit, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncRestoreResult {
                    library_gen: generation,
                    commit: commit.clone(),
                    result: Err(message.clone()),
                }),
            );
            send_snapshot(CloudSyncTrigger::RestoreVersion, message);
        }
        CloudSyncJob::CloudSyncSaveConnection { .. } => {
            send_snapshot(CloudSyncTrigger::SaveConnection, message.clone());
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                    library_gen: generation,
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncRefresh { .. } => {
            send_snapshot(CloudSyncTrigger::Refresh, message);
        }
        CloudSyncJob::CloudSyncSyncNow { .. } => {
            send_snapshot(CloudSyncTrigger::ManualSync, message);
        }
        CloudSyncJob::CloudSyncTick { .. } | CloudSyncJob::CloudSyncAutoTick { .. } => {
            send_snapshot(CloudSyncTrigger::AutoSync, message);
        }
        CloudSyncJob::CloudSyncStartScope { .. }
        | CloudSyncJob::CloudSyncDeferScope { .. }
        | CloudSyncJob::CloudSyncSetOptions { .. } => {
            send_snapshot(CloudSyncTrigger::SetOptions, message);
        }
        CloudSyncJob::CloudSyncCapacity { .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncCapacity {
                    library_gen: generation,
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncDisconnect { .. } => {
            send_snapshot(CloudSyncTrigger::Disconnect, message);
        }
        CloudSyncJob::CloudSyncConflicts { .. } => {
            send_snapshot(CloudSyncTrigger::Conflicts, message);
        }
        CloudSyncJob::CloudSyncConflictDetail { id, .. } => {
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncConflictDetail {
                    library_gen: generation,
                    id: id.clone(),
                    result: Err(message),
                }),
            );
        }
        CloudSyncJob::CloudSyncSelfHostedHealth { .. }
        | CloudSyncJob::CloudSyncSelfHostedPair { .. }
        | CloudSyncJob::CloudSyncSelfHostedSetup { .. }
        | CloudSyncJob::CloudSyncCreatePairingCode { .. }
        | CloudSyncJob::CloudSyncRevealConnectionKey { .. } => {
            if let Some(msg) = cloud_sync::selfhost_unavailable_msg(job, generation, message) {
                send_if_current(cancel, sink, Msg::CloudSync(msg));
            }
        }
        CloudSyncJob::CloudSyncDeployStart { .. }
        | CloudSyncJob::CloudSyncDeployPause { .. }
        | CloudSyncJob::CloudSyncDeployResume { .. }
        | CloudSyncJob::CloudSyncDeployCancel { .. }
        | CloudSyncJob::CloudSyncDeployClearToken { .. }
        | CloudSyncJob::CloudSyncDeployLoad { .. } => {}
    }
}

