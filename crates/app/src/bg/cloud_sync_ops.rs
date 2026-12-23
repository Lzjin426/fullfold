//! 云同步后台运行时：单线程串行执行（与主 `bg` 线程解耦，网络不阻塞列表/缩略图），
//! 通过 `Msg::CloudSync*` 回传快照与结果；按界面代次丢弃旧库任务与迟到回包。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

use fullfold_core::sync::ConflictChoice;

use super::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use super::{cloud_sync, Job, Msg, MsgSink, Worker};
use crate::state::cloud_sync::{
    cloud_now_ms, CloudConnectionConfig, CloudFailure, CloudLibraryTarget, CloudSecret,
    CloudSyncSnapshot, CloudSyncTrigger, CloudSyncUpdate,
};
use cloud_sync::CloudSyncContext;

pub(super) struct CloudRuntime {
    tx: Option<mpsc::Sender<CloudTask>>,
    active_gen: Arc<AtomicU64>,
}

enum CloudTask {
    Refresh(CloudSyncContext),
    Test(CloudSyncContext, CloudConnectionConfig, CloudSecret),
    SaveConnection(CloudSyncContext, CloudConnectionConfig, CloudSecret, bool),
    SyncNow(CloudSyncContext),
    Tick(CloudSyncContext, bool),
    SetOptions(CloudSyncContext, bool, bool, bool),
    Disconnect(CloudSyncContext),
    Conflicts(CloudSyncContext),
    ConflictDetail(CloudSyncContext, String),
    ResolveConflict(CloudSyncContext, String, ConflictChoice),
    UndoResolution(CloudSyncContext, String),
    History(CloudSyncContext, bool),
    RestoreVersion(CloudSyncContext, String),
    DownloadVideo(CloudSyncContext, String),
}

impl CloudTask {
    fn library_gen(&self) -> u64 {
        match self {
            Self::Refresh(ctx)
            | Self::Test(ctx, ..)
            | Self::SaveConnection(ctx, ..)
            | Self::SyncNow(ctx)
            | Self::Tick(ctx, _)
            | Self::SetOptions(ctx, ..)
            | Self::Disconnect(ctx)
            | Self::Conflicts(ctx)
            | Self::ConflictDetail(ctx, ..)
            | Self::ResolveConflict(ctx, ..)
            | Self::UndoResolution(ctx, ..)
            | Self::History(ctx, _)
            | Self::RestoreVersion(ctx, ..)
            | Self::DownloadVideo(ctx, ..) => ctx.library_gen,
        }
    }
}

impl CloudRuntime {
    pub(super) fn new() -> Self {
        Self {
            tx: None,
            active_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    /// 把云同步任务转发到串行云同步线程；真实远端构造前不会联网。
    pub(super) fn forward(&mut self, sink: MsgSink, job: CloudSyncJob) {
        let target = job.target().clone();
        let generation = target.library_gen;
        self.active_gen.store(generation, Ordering::SeqCst);
        let ctx = match CloudSyncContext::production(target.clone()) {
            Ok(ctx) => ctx,
            Err(message) => {
                send_unavailable(&sink, &job, message);
                return;
            }
        };
        let task = match job {
            CloudSyncJob::CloudSyncRefresh { .. } => CloudTask::Refresh(ctx),
            CloudSyncJob::CloudSyncTest { config, secret, .. } => CloudTask::Test(ctx, config, secret),
            CloudSyncJob::CloudSyncSaveConnection {
                config,
                secret,
                sync_videos,
                ..
            } => CloudTask::SaveConnection(ctx, config, secret, sync_videos),
            CloudSyncJob::CloudSyncSyncNow { .. } => CloudTask::SyncNow(ctx),
            CloudSyncJob::CloudSyncTick { foreground, .. } => CloudTask::Tick(ctx, foreground),
            CloudSyncJob::CloudSyncSetOptions {
                enabled,
                paused,
                sync_videos,
                ..
            } => CloudTask::SetOptions(ctx, enabled, paused, sync_videos),
            CloudSyncJob::CloudSyncDisconnect { .. } => CloudTask::Disconnect(ctx),
            CloudSyncJob::CloudSyncConflicts { .. } => CloudTask::Conflicts(ctx),
            CloudSyncJob::CloudSyncConflictDetail { id, .. } => CloudTask::ConflictDetail(ctx, id),
            CloudSyncJob::CloudSyncResolveConflict { id, choice, .. } => {
                CloudTask::ResolveConflict(ctx, id, choice)
            }
            CloudSyncJob::CloudSyncUndoResolution { token, .. } => CloudTask::UndoResolution(ctx, token),
            CloudSyncJob::CloudSyncHistory { remote, .. } => CloudTask::History(ctx, remote),
            CloudSyncJob::CloudSyncRestoreVersion { commit, .. } => CloudTask::RestoreVersion(ctx, commit),
            CloudSyncJob::CloudSyncDownloadVideo { item_id, .. } => CloudTask::DownloadVideo(ctx, item_id),
        };
        let tx = self.tx.get_or_insert_with(|| {
            spawn_cloud_thread(sink, self.active_gen.clone())
        });
        let _ = tx.send(task);
    }
}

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
            enabled: false,
            paused: false,
            sync_videos: false,
            last_sync_ms: None,
            last_sync_summary: None,
            last_error: Some(message.clone()),
            recent_log: Vec::new(),
            open_conflicts: Vec::new(),
            syncing: false,
            last_failure: Some(CloudFailure::other(message)),
            backoff_until_ms: None,
            backoff_attempts: 0,
        },
        outcome: None,
        trigger,
    }
}

/// 运行环境不可用（配置目录缺失等）时，按任务类型回复对应失败，避免界面卡在加载/同步中。
fn send_unavailable(sink: &MsgSink, job: &CloudSyncJob, message: String) {
    let target = job.target();
    let generation = target.library_gen;
    let send_snapshot = |trigger: CloudSyncTrigger, message: String| {
        let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(unavailable_update(
            target, trigger, message,
        ))));
    };
    match job {
        CloudSyncJob::CloudSyncTest { .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                library_gen: generation,
                result: Err(message),
            }));
        }
        CloudSyncJob::CloudSyncHistory { remote, .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncHistory {
                library_gen: generation,
                remote: *remote,
                result: Err(message),
            }));
        }
        CloudSyncJob::CloudSyncDownloadVideo { item_id, .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncVideoDownload {
                library_gen: generation,
                item_id: item_id.clone(),
                result: Err(message),
            }));
        }
        CloudSyncJob::CloudSyncResolveConflict { id, .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncResolveResult {
                library_gen: generation,
                id: id.clone(),
                result: Err(message.clone()),
            }));
            send_snapshot(CloudSyncTrigger::ResolveConflict, message);
        }
        CloudSyncJob::CloudSyncUndoResolution { token, .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncUndoResult {
                library_gen: generation,
                token: token.clone(),
                result: Err(message.clone()),
            }));
            send_snapshot(CloudSyncTrigger::UndoResolution, message);
        }
        CloudSyncJob::CloudSyncRestoreVersion { commit, .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncRestoreResult {
                library_gen: generation,
                commit: commit.clone(),
                result: Err(message.clone()),
            }));
            send_snapshot(CloudSyncTrigger::RestoreVersion, message);
        }
        CloudSyncJob::CloudSyncSaveConnection { .. } => {
            send_snapshot(CloudSyncTrigger::SaveConnection, message.clone());
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                library_gen: generation,
                result: Err(message),
            }));
        }
        CloudSyncJob::CloudSyncRefresh { .. } => send_snapshot(CloudSyncTrigger::Refresh, message),
        CloudSyncJob::CloudSyncSyncNow { .. } => send_snapshot(CloudSyncTrigger::ManualSync, message),
        CloudSyncJob::CloudSyncTick { .. } => send_snapshot(CloudSyncTrigger::AutoSync, message),
        CloudSyncJob::CloudSyncSetOptions { .. } => send_snapshot(CloudSyncTrigger::SetOptions, message),
        CloudSyncJob::CloudSyncDisconnect { .. } => send_snapshot(CloudSyncTrigger::Disconnect, message),
        CloudSyncJob::CloudSyncConflicts { .. } => send_snapshot(CloudSyncTrigger::Conflicts, message),
        CloudSyncJob::CloudSyncConflictDetail { id, .. } => {
            let _ = sink.send(Msg::CloudSync(CloudSyncMsg::CloudSyncConflictDetail {
                library_gen: generation,
                id: id.clone(),
                result: Err(message),
            }));
        }
    }
}

fn spawn_cloud_thread(
    sink: MsgSink,
    active_gen: Arc<AtomicU64>,
) -> mpsc::Sender<CloudTask> {
    let (tx, rx) = mpsc::channel::<CloudTask>();
    let _ = std::thread::Builder::new()
        .name("fullfold-cloud-sync".into())
        .spawn(move || {
            while let Ok(task) = rx.recv() {
                let generation = task.library_gen();
                if generation != active_gen.load(Ordering::SeqCst) {
                    continue;
                }
                execute_task(&sink, &active_gen, task);
            }
        });
    tx
}

fn send_if_current(active: &AtomicU64, generation: u64, sink: &MsgSink, msg: Msg) {
    if generation == active.load(Ordering::SeqCst) {
        let _ = sink.send(msg);
    }
}

fn send_update(active: &AtomicU64, generation: u64, sink: &MsgSink, update: CloudSyncUpdate) {
    send_if_current(active, generation, sink, Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)));
}

fn execute_task(sink: &MsgSink, active: &AtomicU64, task: CloudTask) {
    let generation = task.library_gen();
    match task {
        CloudTask::Refresh(ctx) => {
            let update = cloud_sync::refresh(&ctx, cloud_now_ms());
            send_update(active, generation, sink, update);
        }
        CloudTask::Test(ctx, config, secret) => {
            let result = cloud_sync::test_connection(&ctx, &config, &secret);
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                    library_gen: generation,
                    result,
                }),
            );
        }
        CloudTask::SaveConnection(ctx, config, secret, sync_videos) => {
            match cloud_sync::save_connection_and_sync(
                &ctx,
                &config,
                &secret,
                sync_videos,
                cloud_now_ms(),
            ) {
                Ok(update) => send_update(active, generation, sink, update),
                Err(message) => {
                    // 先回刷新快照结束 Syncing，再回失败反馈（人话）。
                    let update = cloud_sync::refresh_with_trigger(
                        &ctx,
                        CloudSyncTrigger::SaveConnection,
                        cloud_now_ms(),
                    );
                    send_update(active, generation, sink, update);
                    send_if_current(
                        active,
                        generation,
                        sink,
                        Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                            library_gen: generation,
                            result: Err(message),
                        }),
                    );
                }
            }
        }
        CloudTask::SyncNow(ctx) => {
            let update = cloud_sync::sync_now(
                &ctx,
                true,
                CloudSyncTrigger::ManualSync,
                cloud_now_ms(),
            );
            send_update(active, generation, sink, update);
        }
        CloudTask::Tick(ctx, _foreground) => {
            let update = cloud_sync::sync_now(
                &ctx,
                false,
                CloudSyncTrigger::AutoSync,
                cloud_now_ms(),
            );
            send_update(active, generation, sink, update);
        }
        CloudTask::SetOptions(ctx, enabled, paused, sync_videos) => {
            let update = cloud_sync::set_options(
                &ctx,
                enabled,
                paused,
                sync_videos,
                cloud_now_ms(),
            );
            send_update(active, generation, sink, update);
        }
        CloudTask::Disconnect(ctx) => {
            let update = cloud_sync::disconnect(&ctx, cloud_now_ms());
            send_update(active, generation, sink, update);
        }
        CloudTask::Conflicts(ctx) => {
            let update = cloud_sync::refresh_with_trigger(
                &ctx,
                CloudSyncTrigger::Conflicts,
                cloud_now_ms(),
            );
            send_update(active, generation, sink, update);
        }
        CloudTask::ConflictDetail(ctx, id) => {
            let result = cloud_sync::conflict_detail(&ctx, &id);
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncConflictDetail {
                    library_gen: generation,
                    id,
                    result,
                }),
            );
        }
        CloudTask::ResolveConflict(ctx, id, choice) => {
            let (result, update) =
                cloud_sync::resolve_conflict_and_sync(&ctx, &id, choice, cloud_now_ms());
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncResolveResult {
                    library_gen: generation,
                    id,
                    result,
                }),
            );
            if let Some(update) = update {
                send_update(active, generation, sink, update);
            }
        }
        CloudTask::UndoResolution(ctx, token) => {
            let (result, update) =
                cloud_sync::undo_resolution_and_refresh(&ctx, &token, cloud_now_ms());
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncUndoResult {
                    library_gen: generation,
                    token,
                    result,
                }),
            );
            if let Some(update) = update {
                send_update(active, generation, sink, update);
            }
        }
        CloudTask::History(ctx, remote) => {
            let result = cloud_sync::history(&ctx, remote, cloud_now_ms());
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncHistory {
                    library_gen: generation,
                    remote,
                    result,
                }),
            );
        }
        CloudTask::RestoreVersion(ctx, commit) => {
            let (update, result) =
                cloud_sync::restore_version(&ctx, &commit, cloud_now_ms());
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncRestoreResult {
                    library_gen: generation,
                    commit,
                    result,
                }),
            );
            send_update(active, generation, sink, update);
        }
        CloudTask::DownloadVideo(ctx, item_id) => {
            let result = cloud_sync::download_video(&ctx, &item_id, cloud_now_ms());
            send_if_current(
                active,
                generation,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncVideoDownload {
                    library_gen: generation,
                    item_id,
                    result,
                }),
            );
        }
    }
}

impl Worker {
    pub(super) fn run_cloud_sync(&mut self, job: Job) {
        if let Job::CloudSync(job) = job {
            let sink = self.tx.clone();
            self.cloud_runtime.forward(sink, job);
        }
    }
}
