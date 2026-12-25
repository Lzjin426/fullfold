//! 云同步独立代次执行器：每个图库代次一条专属串行线程与取消令牌。
//!
//! - 切库/退出/断开连接会置位旧令牌并丢弃旧队列，旧任务在每次远端操作前后检查取消，
//!   新库使用全新线程，不会被旧库阻塞中的网络请求占住；
//! - 回传消息在发送前再次检查取消，界面层仍按代次丢弃旧回包；
//! - 退出时取消全部线程并有界等待（`shutdown(wait)`），超时后分离线程而不无限阻塞。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fullfold_core::sync::{SyncOutcome, SyncOutcomeStatus, SyncRemote};

#[path = "cloud_sync_runtime_catalog.rs"]
mod catalog_remote;

use super::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use super::cloud_sync_progress::progress_emitter;
pub(super) use super::cloud_sync_cancellable::wrap_cancellable;
use super::{cloud_sync, Msg};
use crate::state::cloud_sync::{
    cloud_now_ms, CloudFailure, CloudLibraryTarget, CloudSyncOutcomeKind, CloudSyncOutcomeSummary,
    CloudSyncSnapshot, CloudSyncTrigger, CloudSyncUpdate, CANCELLED_MESSAGE,
};
use cloud_sync::CloudSyncContext;

/// 后台线程上下文构造器（生产解析配置目录与系统凭据；测试注入临时目录）。
pub type CloudContextFactory =
    Arc<dyn Fn(CloudLibraryTarget) -> Result<CloudSyncContext, String> + Send + Sync>;
/// 后台消息出口（生产写入 `MsgSink`；测试收集到通道）。
pub type CloudMsgSink = Arc<dyn Fn(Msg) + Send + Sync>;
/// 退出时等待云同步线程结束的有界时长。
pub const CLOUD_SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

/// 关闭/暂停等零网络结果摘要。
pub(super) fn no_network_outcome(
    kind: CloudSyncOutcomeKind,
    summary: &str,
) -> CloudSyncOutcomeSummary {
    CloudSyncOutcomeSummary {
        kind,
        summary: summary.to_string(),
        seq: None,
        conflicts: 0,
    }
}

/// 同步结果摘要构造（供执行器与冲突/历史模块复用）。
pub(super) fn outcome_summary(
    status: &SyncOutcomeStatus,
    outcome: &SyncOutcome,
) -> CloudSyncOutcomeSummary {
    let kind = match status {
        SyncOutcomeStatus::UpToDate => CloudSyncOutcomeKind::UpToDate,
        SyncOutcomeStatus::Uploaded { .. } => CloudSyncOutcomeKind::Uploaded,
        SyncOutcomeStatus::Downloaded { .. } => CloudSyncOutcomeKind::Downloaded,
        SyncOutcomeStatus::Merged { .. } => CloudSyncOutcomeKind::Merged,
        SyncOutcomeStatus::Restored { .. } => CloudSyncOutcomeKind::Restored,
        SyncOutcomeStatus::Disabled => CloudSyncOutcomeKind::Disabled,
        SyncOutcomeStatus::Paused => CloudSyncOutcomeKind::Paused,
    };
    CloudSyncOutcomeSummary {
        kind,
        summary: outcome.summary.clone(),
        seq: outcome.seq,
        conflicts: outcome.conflicts.len(),
    }
}

struct Lane {
    generation: u64,
    tx: Option<mpsc::Sender<CloudSyncJob>>,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    done_rx: mpsc::Receiver<()>,
    handle: Option<JoinHandle<()>>,
}

/// 每个图库代次独立线程的云同步调度器。
pub struct CloudScheduler {
    factory: CloudContextFactory,
    sink: CloudMsgSink,
    lane: Option<Lane>,
    retired: Vec<Lane>,
    deploy: super::cloud_sync_deploy::DeployRuntime,
    shutdown_wait: Duration,
    /// 自部署控制类轻任务（显示密钥/生成配对码/健康/配对）独立取消令牌，不占同步 lane。
    control_cancel: Arc<AtomicBool>,
    control_gen: Option<u64>,
}

impl CloudScheduler {
    /// 构造调度器；首个任务提交时按需启动线程。
    pub fn new(factory: CloudContextFactory, sink: CloudMsgSink) -> Self {
        let deploy = super::cloud_sync_deploy::DeployRuntime::new(factory.clone());
        Self {
            factory,
            sink,
            lane: None,
            retired: Vec::new(),
            deploy,
            shutdown_wait: CLOUD_SHUTDOWN_WAIT,
            control_cancel: Arc::new(AtomicBool::new(false)),
            control_gen: None,
        }
    }

    /// 覆盖退出等待时长（测试使用更短上限）。
    pub fn with_shutdown_wait(mut self, wait: Duration) -> Self {
        self.shutdown_wait = wait;
        self
    }

    /// 当前活跃图库代次（诊断/测试）。
    pub fn active_generation(&self) -> Option<u64> {
        self.lane.as_ref().map(|lane| lane.generation)
    }

    /// 提交任务：新代次替换旧线程并取消旧任务；断开连接会取消同库在飞任务。
    pub fn submit(&mut self, job: CloudSyncJob) {
        self.reap_retired();
        if job.is_deploy() {
            self.deploy.handle(job, &self.sink);
            return;
        }
        self.deploy.on_sync_target(job.target());
        if matches!(job, CloudSyncJob::CloudSyncStop { .. }) {
            self.shutdown(self.shutdown_wait);
            return;
        }
        let generation = job.target().library_gen;
        if self.control_gen.is_some_and(|g| g != generation)
            || matches!(job, CloudSyncJob::CloudSyncDisconnect { .. })
        {
            self.control_cancel.store(true, Ordering::SeqCst);
            self.control_gen = None;
        }
        if job.is_selfhost_control() {
            self.submit_selfhost_control(job, generation);
            return;
        }
        let replace = match &self.lane {
            Some(lane) => {
                lane.generation != generation
                    || matches!(job, CloudSyncJob::CloudSyncDisconnect { .. })
            }
            None => true,
        };
        if replace {
            if let Some(mut old) = self.lane.take() {
                retire_lane(&mut old);
                self.retired.push(old);
            }
            self.lane = Some(self.spawn_lane(generation));
        }
        if let Some(lane) = &self.lane {
            // 暂停必须立即生效（不等队列）：正在进行的同步在下一个安全边界停下。
            if let CloudSyncJob::CloudSyncSetOptions {
                target,
                paused: true,
                ..
            } = &job
            {
                if lane.generation == target.library_gen {
                    lane.pause.store(true, Ordering::SeqCst);
                }
            }
            if let Some(tx) = lane.tx.as_ref() {
                let _ = tx.send(job);
            }
        }
    }

    /// 自部署控制类任务：独立短线程直接执行，不与长同步串行排队。
    fn submit_selfhost_control(&mut self, job: CloudSyncJob, generation: u64) {
        if self.control_gen != Some(generation) {
            self.control_cancel.store(true, Ordering::SeqCst);
            self.control_cancel = Arc::new(AtomicBool::new(false));
            self.control_gen = Some(generation);
        }
        super::cloud_sync_control::spawn(
            self.factory.clone(),
            self.sink.clone(),
            self.control_cancel.clone(),
            job,
            generation,
        );
    }

    /// 取消全部任务并有界等待线程结束；超时线程会被分离（取消标记已置位，稍后自行退出）。
    pub fn shutdown(&mut self, wait: Duration) {
        self.control_cancel.store(true, Ordering::SeqCst);
        self.control_gen = None;
        self.deploy.shutdown(wait);
        let mut lanes = Vec::new();
        if let Some(mut lane) = self.lane.take() {
            retire_lane(&mut lane);
            lanes.push(lane);
        }
        for mut lane in self.retired.drain(..) {
            retire_lane(&mut lane);
            lanes.push(lane);
        }
        let deadline = Instant::now() + wait;
        for lane in &mut lanes {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let done = if remaining.is_zero() {
                false
            } else {
                match lane.done_rx.recv_timeout(remaining) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => true,
                    Err(RecvTimeoutError::Timeout) => false,
                }
            };
            if done {
                if let Some(handle) = lane.handle.take() {
                    let _ = handle.join();
                }
            }
        }
    }

    fn spawn_lane(&self, generation: u64) -> Lane {
        let (tx, rx) = mpsc::channel::<CloudSyncJob>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let cancel = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let thread_cancel = cancel.clone();
        let thread_pause = pause.clone();
        let factory = self.factory.clone();
        let sink = self.sink.clone();
        let handle = std::thread::Builder::new()
            .name(format!("fullfold-cloud-sync-{generation}"))
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if thread_cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    execute_job(&factory, &sink, &thread_cancel, &thread_pause, job);
                    if thread_cancel.load(Ordering::SeqCst) {
                        break;
                    }
                }
                let _ = done_tx.send(());
            })
            .ok();
        Lane {
            generation,
            tx: Some(tx),
            cancel,
            pause,
            done_rx,
            handle,
        }
    }

    fn reap_retired(&mut self) {
        let mut keep = Vec::new();
        for mut lane in self.retired.drain(..) {
            let done = match lane.done_rx.try_recv() {
                Ok(()) | Err(TryRecvError::Disconnected) => true,
                Err(TryRecvError::Empty) => false,
            };
            if done {
                if let Some(handle) = lane.handle.take() {
                    let _ = handle.join();
                }
            } else {
                keep.push(lane);
            }
        }
        self.retired = keep;
    }
}

impl Drop for CloudScheduler {
    fn drop(&mut self) {
        self.shutdown(self.shutdown_wait);
    }
}

fn retire_lane(lane: &mut Lane) {
    lane.cancel.store(true, Ordering::SeqCst);
    lane.tx.take();
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::SeqCst)
}

/// 任务结果是否是本机取消：取消结果整体丢弃，不回传界面、不触发失败状态。
fn is_cancelled_result<T>(result: &Result<T, String>) -> bool {
    result
        .as_ref()
        .err()
        .is_some_and(|message| message == CANCELLED_MESSAGE)
}

fn send_if_current(cancel: &AtomicBool, sink: &CloudMsgSink, msg: Msg) {
    if !is_cancelled(cancel) {
        (sink)(msg);
    }
}

fn send_update(cancel: &AtomicBool, sink: &CloudMsgSink, update: CloudSyncUpdate) {
    send_if_current(
        cancel,
        sink,
        Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)),
    );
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
            key_hint: None,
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
            skipped_oversize: Vec::new(),
        },
        outcome: None,
        trigger,
    }
}

/// 运行环境不可用（配置目录缺失等）时，按任务类型回复对应失败，避免界面卡在加载/同步中。
fn send_unavailable(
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
        CloudSyncJob::CloudSyncSetOptions { .. } => {
            send_snapshot(CloudSyncTrigger::SetOptions, message);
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

fn execute_job(
    factory: &CloudContextFactory,
    sink: &CloudMsgSink,
    cancel: &Arc<AtomicBool>,
    pause: &Arc<AtomicBool>,
    job: CloudSyncJob,
) {
    if is_cancelled(cancel) {
        return;
    }
    match &job {
        // 恢复只在轮到本任务执行时清暂停；保存新连接/部署后 force_full 追赶同步清旧暂停位，
        // 与持久化 state.paused=false 对齐（用户若仍暂停由引擎按 state.paused 零网络拦截）。
        CloudSyncJob::CloudSyncSetOptions { paused, .. } => pause.store(*paused, Ordering::SeqCst),
        CloudSyncJob::CloudSyncSaveConnection { .. }
        | CloudSyncJob::CloudSyncAutoTick { force_full: true, .. } => {
            pause.store(false, Ordering::SeqCst)
        }
        _ => {}
    }
    let target = job.target().clone();
    let ctx = match factory(target.clone()) {
        Ok(ctx) => ctx
            .with_cancel(cancel.clone())
            .with_pause(pause.clone())
            .with_progress(progress_emitter(sink, target.library_gen, cancel)),
        Err(message) => {
            send_unavailable(cancel.as_ref(), sink, &job, message);
            return;
        }
    };
    if is_cancelled(cancel) {
        return;
    }
    let generation = target.library_gen;
    let cancel = cancel.as_ref();
    match job {
        CloudSyncJob::CloudSyncStop { .. } => {}
        CloudSyncJob::CloudSyncRefresh { .. } => {
            let update = cloud_sync::refresh(&ctx, cloud_now_ms());
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncTest { config, secret, .. } => {
            let result = cloud_sync::test_connection(&ctx, &config, &secret);
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                    library_gen: generation,
                    result,
                }),
            );
        }
        CloudSyncJob::CloudSyncSaveConnection {
            config,
            secret,
            sync_videos,
            ..
        } => match cloud_sync::save_connection_and_sync(
            &ctx,
            &config,
            &secret,
            sync_videos,
            cloud_now_ms(),
        ) {
            Ok(update) => send_update(cancel, sink, update),
            Err(message) => {
                let update = cloud_sync::refresh_with_trigger(
                    &ctx,
                    CloudSyncTrigger::SaveConnection,
                    cloud_now_ms(),
                );
                send_update(cancel, sink, update);
                send_if_current(
                    cancel,
                    sink,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult {
                        library_gen: generation,
                        result: Err(message),
                    }),
                );
            }
        },
        CloudSyncJob::CloudSyncSyncNow { .. } => {
            let update =
                cloud_sync::sync_now(&ctx, true, CloudSyncTrigger::ManualSync, cloud_now_ms());
            if ctx.is_cancelled() {
                return;
            }
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncTick { foreground, .. } => {
            let _ = foreground;
            let update = cloud_sync::tick(&ctx, false, false, cloud_now_ms());
            if ctx.is_cancelled() {
                return;
            }
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncAutoTick {
            foreground,
            pending_local_change,
            force_full,
            ..
        } => {
            let _ = foreground;
            let update =
                cloud_sync::tick(&ctx, pending_local_change, force_full, cloud_now_ms());
            if ctx.is_cancelled() {
                return;
            }
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncSetOptions {
            enabled,
            paused,
            sync_videos,
            ..
        } => {
            let update = cloud_sync::set_options(
                &ctx,
                enabled,
                paused,
                sync_videos,
                cloud_now_ms(),
            );
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncDisconnect { .. } => {
            let update = cloud_sync::disconnect(&ctx, cloud_now_ms());
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncConflicts { .. } => {
            let update = cloud_sync::refresh_with_trigger(
                &ctx,
                CloudSyncTrigger::Conflicts,
                cloud_now_ms(),
            );
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncConflictDetail { id, .. } => {
            let result = cloud_sync::conflict_detail(&ctx, &id);
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncConflictDetail {
                    library_gen: generation,
                    id,
                    result,
                }),
            );
        }
        CloudSyncJob::CloudSyncResolveConflict { id, choice, .. } => {
            // 解决只写本机与库外记录，不直接发起网络同步；下一次自动同步会收敛。
            let now_ms = cloud_now_ms();
            let result = cloud_sync::resolve_conflict(&ctx, &id, choice, now_ms);
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            let ok = result.is_ok();
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncResolveResult {
                    library_gen: generation,
                    id,
                    result,
                }),
            );
            if ok {
                let update = cloud_sync::refresh_with_trigger(
                    &ctx,
                    CloudSyncTrigger::ResolveConflict,
                    now_ms,
                );
                send_update(cancel, sink, update);
            }
        }
        CloudSyncJob::CloudSyncUndoResolution { token, .. } => {
            let (result, update) =
                cloud_sync::undo_resolution_and_refresh(&ctx, &token, cloud_now_ms());
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncUndoResult {
                    library_gen: generation,
                    token,
                    result,
                }),
            );
            if let Some(update) = update {
                send_update(cancel, sink, update);
            }
        }
        CloudSyncJob::CloudSyncHistory { remote, .. } => {
            let result = cloud_sync::history(&ctx, remote, cloud_now_ms());
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncHistory {
                    library_gen: generation,
                    remote,
                    result,
                }),
            );
        }
        CloudSyncJob::CloudSyncVersionPreview {
            commit, item_id, ..
        } => {
            let result =
                cloud_sync::version_article_preview(&ctx, &commit, &item_id, cloud_now_ms());
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncVersionPreview {
                    library_gen: generation,
                    commit,
                    result,
                }),
            );
        }
        CloudSyncJob::CloudSyncRestoreVersion { commit, .. } => {
            let (update, result) =
                cloud_sync::restore_version(&ctx, &commit, cloud_now_ms());
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncRestoreResult {
                    library_gen: generation,
                    commit,
                    result,
                }),
            );
            send_update(cancel, sink, update);
        }
        CloudSyncJob::CloudSyncDownloadVideo { item_id, .. } => {
            let result = cloud_sync::download_video(&ctx, &item_id, cloud_now_ms());
            if is_cancelled_result(&result) || ctx.is_cancelled() {
                return;
            }
            send_if_current(
                cancel,
                sink,
                Msg::CloudSync(CloudSyncMsg::CloudSyncVideoDownload {
                    library_gen: generation,
                    item_id,
                    result,
                }),
            );
        }
        job @ (CloudSyncJob::CloudSyncSelfHostedHealth { .. }
        | CloudSyncJob::CloudSyncSelfHostedPair { .. }
        | CloudSyncJob::CloudSyncSelfHostedSetup { .. }
        | CloudSyncJob::CloudSyncCreatePairingCode { .. }
        | CloudSyncJob::CloudSyncRevealConnectionKey { .. }
        | CloudSyncJob::CloudSyncDeployStart { .. }
        | CloudSyncJob::CloudSyncDeployPause { .. }
        | CloudSyncJob::CloudSyncDeployResume { .. }
        | CloudSyncJob::CloudSyncDeployCancel { .. }
        | CloudSyncJob::CloudSyncDeployClearToken { .. }
        | CloudSyncJob::CloudSyncDeployLoad { .. }) => {
            if let Some(msg) = cloud_sync::execute_selfhost_job(&ctx, &job) {
                send_if_current(cancel, sink, Msg::CloudSync(msg));
            }
        }
    }
}
