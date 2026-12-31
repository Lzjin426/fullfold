//! 云同步独立后台线程：网络操作不占用通用 `fullfold-bg` 队列，按库代次取消旧任务，
//! 自动同步显式启用后响应启动、回前台、本地变更和后台进度轻查。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fullfold_core::{CloudSyncAction, CloudSyncProgress, CloudSyncTarget};

use super::*;
use crate::state::cloud_sync::CloudSyncRetryInfo;

use super::cloud_sync_helpers::{AutoSchedule, AutoWork, CloudSyncTiming};
pub(super) use super::cloud_sync_triggers::job_marks_local_change;

#[path = "cloud_sync_auto.rs"]
mod auto;
use auto::run_auto_once;

#[derive(Clone)]
struct SessionState {
    target: CloudSyncTarget,
    auth_paused: bool,
}

struct SharedState {
    backend: Option<SharedBackend>,
    stamp: String,
    epoch: u64,
    auto_epoch: u64,
    manual_queued: usize,
    session: Option<SessionState>,
    auto_change_version: u64,
    active: Option<ActiveTask>,
    merge_cancel_pending: bool,
}

impl SharedState {
    fn cancel_active(&self, only_auto: bool) {
        if let Some(task) = self.active.as_ref()
            && (!only_auto || task.auto)
        {
            task.cancel.store(true, Ordering::SeqCst);
        }
    }

    fn auto_ready(&self, stamp: &str) -> bool {
        self.stamp == stamp
            && self.backend.is_some()
            && self.session.as_ref().is_some_and(|session| !session.auth_paused)
    }

    fn bind_schedule(&self, schedule: &mut AutoSchedule, now: Instant) {
        schedule.discard_stale_manual(&self.stamp, self.epoch);
        let session = self.session.as_ref().filter(|_| self.auto_ready(&self.stamp));
        schedule.bind(session.map(|session| (self.auto_epoch, self.stamp.as_str(), &session.target)), now);
    }

    fn invalidate_connection(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.auto_epoch = self.auto_epoch.wrapping_add(1);
        self.manual_queued = 0;
        self.session = None;
        self.auto_change_version = 0;
    }
}

struct ActiveTask {
    id: u64,
    cancel: Arc<AtomicBool>,
    auto: bool,
    probe: bool,
}

struct CloudSyncShared {
    state: Mutex<SharedState>,
    task_seq: AtomicU64,
    shutdown: AtomicBool,
}

impl CloudSyncShared {
    fn new() -> Self {
        Self {
            state: Mutex::new(SharedState {
                backend: None,
                stamp: String::new(),
                epoch: 0,
                auto_epoch: 0,
                manual_queued: 0,
                session: None,
                auto_change_version: 0,
                active: None,
                merge_cancel_pending: false,
            }),
            task_seq: AtomicU64::new(1),
            shutdown: AtomicBool::new(false),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn snapshot_backend(&self, stamp: &str) -> Option<SharedBackend> {
        let state = self.state();
        if state.stamp != stamp {
            return None;
        }
        state.backend.clone()
    }

    fn begin_task(&self, state: &mut SharedState, auto: bool, probe: bool) -> Option<(u64, Arc<AtomicBool>)> {
        if self.shutdown.load(Ordering::SeqCst) || (auto && state.manual_queued > 0) {
            return None;
        }
        let id = self.task_seq.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        state.cancel_active(false);
        state.active = Some(ActiveTask { id, cancel: cancel.clone(), auto, probe });
        Some((id, cancel))
    }

    fn finish_task(&self, id: u64) {
        let mut state = self.state();
        if state.active.as_ref().is_some_and(|task| task.id == id) {
            state.active = None;
        }
    }
}

pub(super) struct ManualRun {
    request_id: u64,
    library_stamp: String,
    epoch: u64,
    action: CloudSyncAction,
    pub(super) target: CloudSyncTarget,
}

impl ManualRun {
    pub(super) fn matches(&self, stamp: &str, epoch: u64) -> bool {
        self.library_stamp == stamp && self.epoch == epoch
    }
}

enum CloudSyncCommand {
    /// 会话配置变化：`schedule` 为真表示这是显式启用/启动检查，立即安排一轮同步。
    Wake { stamp: String, epoch: u64, schedule: bool },
    Foreground { stamp: String, epoch: u64 },
    LocalChange { stamp: String, epoch: u64 },
    Test {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
    },
    Status {
        request_id: u64,
        library_stamp: String,
    },
    Run(ManualRun),
    Conflicts {
        request_id: u64,
        library_stamp: String,
    },
    ReadConflictBody {
        request_id: u64,
        library_stamp: String,
        path: std::path::PathBuf,
    },
    ResolveTitle {
        request_id: u64,
        library_stamp: String,
        item_id: ItemId,
        title: String,
    },
    Inspect {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
    },
    Pending {
        request_id: u64,
        library_stamp: String,
        limit: usize,
    },
    MergePreview {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
        dest_root: std::path::PathBuf,
        dest_name: String,
    },
    MergeApply {
        request_id: u64,
        library_stamp: String,
        dest_root: std::path::PathBuf,
    },
    MergeDiscard {
        dest_root: std::path::PathBuf,
    },
    Shutdown,
}

pub(super) struct CloudSyncRuntime {
    tx: Sender<CloudSyncCommand>,
    shared: Arc<CloudSyncShared>,
    handle: Option<thread::JoinHandle<()>>,
}

impl CloudSyncRuntime {
    pub(super) fn new(msg: MsgSink) -> Self {
        Self::new_with_timing(msg, CloudSyncTiming::default())
    }

    fn new_with_timing(msg: MsgSink, timing: CloudSyncTiming) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(CloudSyncShared::new());
        let thread_shared = shared.clone();
        let thread_timing = timing;
        let handle = thread::Builder::new()
            .name("fullfold-cloud-sync".into())
            .spawn(move || thread_main(msg, rx, thread_shared, thread_timing))
            .ok();
        Self { tx, shared, handle }
    }

    pub(super) fn set_backend(&self, backend: Option<SharedBackend>) {
        let stamp = backend
            .as_ref()
            .map(backend_library_stamp)
            .unwrap_or_default();
        let epoch = {
            let mut state = self.shared.state();
            state.cancel_active(false);
            state.backend = backend;
            state.stamp = stamp.clone();
            state.invalidate_connection();
            state.auto_epoch
        };
        let _ = self.tx.send(CloudSyncCommand::Wake { stamp, epoch, schedule: false });
    }

    pub(super) fn try_handle(&self, job: Job) -> std::result::Result<(), Job> {
        match job {
            Job::CloudSync(job) => {
                match job {
                    CloudJob::Status {
                        request_id,
                        library_stamp,
                    } => {
                        self.send(CloudSyncCommand::Status {
                            request_id,
                            library_stamp,
                        });
                    }
                    CloudJob::Test {
                        request_id,
                        library_stamp,
                        target,
                    } => {
                        self.send(CloudSyncCommand::Test {
                            request_id,
                            library_stamp,
                            target,
                        });
                    }
                    CloudJob::Run {
                        request_id,
                        library_stamp,
                        action,
                        target,
                    } => {
                        let epoch = {
                            let mut state = self.shared.state();
                            if state.stamp != library_stamp {
                                return Ok(());
                            }
                            state.manual_queued += 1;
                            if let Some(task) = state.active.as_ref().filter(|task| task.probe) {
                                task.cancel.store(true, Ordering::SeqCst);
                            }
                            state.epoch
                        };
                        self.send(CloudSyncCommand::Run(ManualRun {
                            request_id,
                            library_stamp,
                            epoch,
                            action,
                            target,
                        }));
                    }
                    CloudJob::Inspect {
                        request_id,
                        library_stamp,
                        target,
                    } => {
                        self.send(CloudSyncCommand::Inspect {
                            request_id,
                            library_stamp,
                            target,
                        });
                    }
                    CloudJob::Pending {
                        request_id,
                        library_stamp,
                        limit,
                    } => {
                        self.send(CloudSyncCommand::Pending {
                            request_id,
                            library_stamp,
                            limit,
                        });
                    }
                    CloudJob::MergePreview {
                        request_id,
                        library_stamp,
                        target,
                        dest_root,
                        dest_name,
                    } => {
                        self.send(CloudSyncCommand::MergePreview {
                            request_id,
                            library_stamp,
                            target,
                            dest_root,
                            dest_name,
                        });
                    }
                    CloudJob::MergeApply {
                        request_id,
                        library_stamp,
                        dest_root,
                    } => {
                        self.send(CloudSyncCommand::MergeApply {
                            request_id,
                            library_stamp,
                            dest_root,
                        });
                    }
                    CloudJob::MergeCancel => {
                        let mut state = self.shared.state();
                        state.merge_cancel_pending = true;
                        if let Some(task) = state.active.as_ref() {
                            task.cancel.store(true, Ordering::SeqCst);
                        }
                    }
                    CloudJob::MergeDiscard { dest_root } => {
                        self.send(CloudSyncCommand::MergeDiscard { dest_root });
                    }
                    CloudJob::Conflicts {
                        request_id,
                        library_stamp,
                    } => {
                        self.send(CloudSyncCommand::Conflicts {
                            request_id,
                            library_stamp,
                        });
                    }
                    CloudJob::ReadConflictBody {
                        request_id,
                        library_stamp,
                        path,
                    } => {
                        self.send(CloudSyncCommand::ReadConflictBody {
                            request_id,
                            library_stamp,
                            path,
                        });
                    }
                    CloudJob::ResolveTitle {
                        request_id,
                        library_stamp,
                        item_id,
                        title,
                    } => {
                        self.send(CloudSyncCommand::ResolveTitle {
                            request_id,
                            library_stamp,
                            item_id,
                            title,
                        });
                    }
                    CloudJob::UpdateSession {
                        library_stamp,
                        target,
                        auto_sync,
                        trigger,
                    } => {
                        let (ready, epoch) = {
                            let mut state = self.shared.state();
                            if state.stamp != library_stamp {
                                return Ok(());
                            }
                            let target = target.filter(|_| auto_sync);
                            if state.session.as_ref().map(|session| &session.target) != target.as_ref() || trigger {
                                state.cancel_active(true);
                                state.auto_epoch = state.auto_epoch.wrapping_add(1);
                                state.auto_change_version = 0;
                                state.session = target.map(|target| SessionState {
                                    target,
                                    auth_paused: false,
                                });
                            }
                            (state.auto_ready(&library_stamp), state.auto_epoch)
                        };
                        self.send(CloudSyncCommand::Wake {
                            stamp: library_stamp,
                            epoch,
                            schedule: ready && trigger,
                        });
                    }
                    CloudJob::LocalChange { library_stamp } => {
                        self.notify_local_change_for(Some(&library_stamp));
                    }
                    CloudJob::Foreground { library_stamp } => {
                        let epoch = {
                            let state = self.shared.state();
                            if !state.auto_ready(&library_stamp)
                                || state.manual_queued > 0
                                || state.active.as_ref().is_some_and(|task| !task.probe)
                            {
                                return Ok(());
                            }
                            state.auto_epoch
                        };
                        self.send(CloudSyncCommand::Foreground { stamp: library_stamp, epoch });
                    }
                    CloudJob::Disconnect { library_stamp } => {
                        let epoch = {
                            let mut state = self.shared.state();
                            if state.stamp != library_stamp {
                                return Ok(());
                            }
                            state.invalidate_connection();
                            state.cancel_active(false);
                            state.auto_epoch
                        };
                        self.send(CloudSyncCommand::Wake {
                            stamp: library_stamp,
                            epoch,
                            schedule: false,
                        });
                    }
                    CloudJob::Shutdown => self.shutdown(),
                }
                Ok(())
            }
            other => Err(other),
        }
    }

    fn send(&self, command: CloudSyncCommand) {
        if self.shared.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let _ = self.tx.send(command);
    }

    pub(super) fn notify_local_change(&self) {
        self.notify_local_change_for(None);
    }

    fn notify_local_change_for(&self, library_stamp: Option<&str>) {
        let (stamp, epoch) = {
            let mut state = self.shared.state();
            if !state.auto_ready(library_stamp.unwrap_or(&state.stamp)) {
                return;
            }
            state.auto_change_version = state.auto_change_version.wrapping_add(1);
            (state.stamp.clone(), state.auto_epoch)
        };
        self.send(CloudSyncCommand::LocalChange { stamp, epoch });
    }

    pub(super) fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.state().cancel_active(false);
        let _ = self.tx.send(CloudSyncCommand::Shutdown);
    }
}

impl Drop for CloudSyncRuntime {
    fn drop(&mut self) {
        self.shutdown();
        // 不阻塞退出等待网络线程；线程在取消令牌/关闭标志下自行退出。
        let _ = self.handle.take();
    }
}

fn thread_main(
    tx: MsgSink,
    rx: Receiver<CloudSyncCommand>,
    shared: Arc<CloudSyncShared>,
    timing: CloudSyncTiming,
) {
    let mut schedule = AutoSchedule::default();
    while !shared.shutdown.load(Ordering::SeqCst) {
        let now = Instant::now();
        shared.state().bind_schedule(&mut schedule, now);
        // 已排队的手动等命令优先于到期轻查；网络阶段也会再次检查代次和手动队列。
        let command = match rx.try_recv() {
            Ok(command) => command,
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {
                if let Some(run) = schedule.take_due_manual(now) {
                    run_manual(run, &tx, &shared, &mut schedule, now);
                    continue;
                }
                if let Some((epoch, work)) = schedule.take_due(now) {
                    run_auto_once(&tx, &shared, &timing, &mut schedule, epoch, work);
                    continue;
                }
                let result = match schedule.wait(now) {
                    Some(wait) => rx.recv_timeout(wait.min(Duration::from_secs(3600))),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match result {
                    Ok(command) => command,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        handle_command(command, &tx, &shared, &timing, &mut schedule, Instant::now());
    }
}

fn handle_command(
    command: CloudSyncCommand,
    tx: &MsgSink,
    shared: &CloudSyncShared,
    timing: &CloudSyncTiming,
    schedule: &mut AutoSchedule,
    now: Instant,
) {
    match command {
        CloudSyncCommand::Wake { stamp, epoch, schedule: trigger } => {
            let state = shared.state();
            state.bind_schedule(schedule, now);
            if state.auto_epoch == epoch && trigger && state.auto_ready(&stamp) {
                schedule.request_sync(now);
            }
        }
        CloudSyncCommand::Foreground { stamp, epoch } => {
            let state = shared.state();
            state.bind_schedule(schedule, now);
            if state.auto_epoch == epoch && state.auto_ready(&stamp) {
                schedule.request_sync(now);
            }
        }
        CloudSyncCommand::LocalChange { stamp, epoch } => {
            let state = shared.state();
            state.bind_schedule(schedule, now);
            if state.auto_epoch == epoch && state.auto_ready(&stamp) {
                schedule.request_sync(now + timing.debounce);
            }
        }
        CloudSyncCommand::Test {
            request_id,
            library_stamp,
            target,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let wait = schedule.retry_wait(&target, now);
            let result = if wait.is_zero() {
                let result = backend.cloud_sync_test(&target);
                if let Err(error) = &result {
                    schedule.record_retry_after(&target, Instant::now().max(now), error);
                }
                result.map_err(|error| error.to_string())
            } else {
                Err(format!("远端暂时限流，请在 {} 秒后重试", wait.as_secs().saturating_add(1)))
            };
            let _ = tx.send(Msg::CloudSyncTestDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::Status {
            request_id,
            library_stamp,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let result = backend
                .cloud_sync_status()
                .map_err(|error| error.to_string());
            let _ = tx.send(Msg::CloudSyncStatusDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::Run(run) => {
            {
                let mut state = shared.state();
                if !run.matches(&state.stamp, state.epoch) {
                    return;
                }
                state.manual_queued = state.manual_queued.saturating_sub(1);
            }
            run_manual(run, tx, shared, schedule, now);
        }
        CloudSyncCommand::Inspect {
            request_id,
            library_stamp,
            target,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let result = (|| -> std::result::Result<_, String> {
                let inspection = backend
                    .cloud_sync_inspect(&target)
                    .map_err(|error| error.to_string())?;
                let local = backend
                    .cloud_sync_local_summary()
                    .map_err(|error| error.to_string())?;
                Ok((inspection, local))
            })();
            let _ = tx.send(Msg::CloudSyncInspectDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::Pending {
            request_id,
            library_stamp,
            limit,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let result = backend
                .cloud_sync_pending_items(limit)
                .map_err(|error| error.to_string());
            let _ = tx.send(Msg::CloudSyncPendingDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::MergePreview {
            request_id,
            library_stamp,
            target,
            dest_root,
            dest_name,
        } => {
            let (backend, task_id, cancel, pre_cancel) = {
                let mut state = shared.state();
                if state.stamp != library_stamp {
                    return;
                }
                let Some(backend) = state.backend.clone() else {
                    return;
                };
                let pre_cancel = state.merge_cancel_pending;
                let Some((task_id, cancel)) = shared.begin_task(&mut state, false, false) else {
                    return;
                };
                state.merge_cancel_pending = false;
                (backend, task_id, cancel, pre_cancel)
            };
            if pre_cancel {
                cancel.store(true, Ordering::SeqCst);
            }
            let mut on_progress = |progress: fullfold_core::CloudSyncMergeProgress| {
                let _ = tx.send(Msg::CloudSyncMergeProgress {
                    request_id,
                    library_stamp: library_stamp.clone(),
                    progress,
                });
            };
            let result = backend
                .cloud_sync_merge_preview(&target, &dest_root, &dest_name, &cancel, &mut on_progress)
                .map_err(|error| error.to_string());
            shared.finish_task(task_id);
            let _ = tx.send(Msg::CloudSyncMergePreviewDone {
                request_id,
                library_stamp,
                dest_root,
                dest_name,
                result,
            });
        }
        CloudSyncCommand::MergeApply {
            request_id,
            library_stamp,
            dest_root,
        } => {
            let (backend, task_id, cancel, pre_cancel) = {
                let mut state = shared.state();
                if state.stamp != library_stamp {
                    return;
                }
                let Some(backend) = state.backend.clone() else {
                    return;
                };
                let pre_cancel = state.merge_cancel_pending;
                let Some((task_id, cancel)) = shared.begin_task(&mut state, false, false) else {
                    return;
                };
                state.merge_cancel_pending = false;
                (backend, task_id, cancel, pre_cancel)
            };
            if pre_cancel {
                cancel.store(true, Ordering::SeqCst);
            }
            let mut on_progress = |progress: fullfold_core::CloudSyncMergeProgress| {
                let _ = tx.send(Msg::CloudSyncMergeProgress {
                    request_id,
                    library_stamp: library_stamp.clone(),
                    progress,
                });
            };
            let result = backend
                .cloud_sync_merge_apply(&dest_root, &cancel, &mut on_progress)
                .map_err(|error| error.to_string());
            shared.finish_task(task_id);
            let _ = tx.send(Msg::CloudSyncMergeApplyDone {
                request_id,
                library_stamp,
                dest_root,
                result,
            });
        }
        CloudSyncCommand::MergeDiscard { dest_root } => {
            let _ = fullfold_core::sync::merge_join::discard_merge_staging(&dest_root);
        }
        CloudSyncCommand::Conflicts {
            request_id,
            library_stamp,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let result = backend
                .cloud_sync_conflicts()
                .map_err(|error| error.to_string());
            let _ = tx.send(Msg::CloudSyncConflictsDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::ReadConflictBody {
            request_id,
            library_stamp,
            path,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let result = crate::state::cloud_credentials::read_conflict_body_text(
                &backend.info().root,
                &path,
            );
            let _ = tx.send(Msg::CloudSyncConflictBodyDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::ResolveTitle {
            request_id,
            library_stamp,
            item_id,
            title,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                return;
            };
            let result = backend
                .cloud_sync_resolve_title(&item_id, &title)
                .map_err(|error| error.to_string());
            let resolved = result.is_ok();
            let _ = tx.send(Msg::CloudSyncResolveTitleDone {
                request_id,
                library_stamp: library_stamp.clone(),
                item_id,
                result,
            });
            if resolved {
                let state = shared.state();
                state.bind_schedule(schedule, now);
                if state.auto_ready(&library_stamp) && !shared.shutdown.load(Ordering::SeqCst) {
                    schedule.request_sync(now + timing.debounce);
                }
            }
        }
        CloudSyncCommand::Shutdown => {}
    }
}

fn run_manual(
    run: ManualRun,
    tx: &MsgSink,
    shared: &CloudSyncShared,
    schedule: &mut AutoSchedule,
    now: Instant,
) {
    {
        let state = shared.state();
        if !run.matches(&state.stamp, state.epoch) || shared.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if !schedule.retry_wait(&run.target, now).is_zero() {
            schedule.defer_manual(run);
            return;
        }
    }
    let ManualRun { request_id, library_stamp, epoch, action, target } = run;
    let (backend, task_id, cancel) = {
        let mut state = shared.state();
        if state.stamp != library_stamp || state.epoch != epoch {
            return;
        }
        let Some(backend) = state.backend.clone() else {
            return;
        };
        let Some((task_id, cancel)) = shared.begin_task(&mut state, false, false) else {
            return;
        };
        (backend, task_id, cancel)
    };
    schedule.manual_started(&target, now);
    let mut on_progress = |progress: CloudSyncProgress| {
        let _ = tx.send(Msg::CloudSyncProgress {
            library_stamp: library_stamp.clone(),
            request_id: Some(request_id),
            auto: false,
            progress,
        });
    };
    let result = backend.cloud_sync_run(&target, action, &cancel, &mut on_progress);
    if let Err(error) = &result {
        schedule.record_retry_after(&target, Instant::now().max(now), error);
    }
    {
        let mut state = shared.state();
        if !cancel.load(Ordering::SeqCst) && state.epoch == epoch
            && let Some(session) = state.session.as_mut().filter(|session| session.target == target)
        {
            if result.is_ok() {
                session.auth_paused = false;
            } else if result.as_ref().is_err_and(|error| error.cloud_sync_auth_failed()) {
                session.auth_paused = true;
            }
        }
    }
    let auth_failed = result.as_ref().is_err_and(|error| error.cloud_sync_auth_failed());
    let error_kind = result
        .as_ref()
        .err()
        .map(fullfold_core::classify_cloud_sync_error);
    let retry_after_ms = result
        .as_ref()
        .err()
        .and_then(|error| error.cloud_sync_retry_after())
        .map(|delay| delay.as_millis().min(u128::from(u64::MAX)) as u64);
    let result = result.map_err(|error| error.to_string());
    shared.finish_task(task_id);
    let library_id = backend.info().id;
    // 加入远端图库会采用远端图库 ID（即使后续拉取失败也已完成采用）：
    // 同步更新内部代次，界面按完成回包里的 library_id 跟进新身份。
    let adopted = backend_library_stamp(&backend);
    if adopted != library_stamp {
        let mut state = shared.state();
        if state.stamp == library_stamp
            && state.backend.as_ref().is_some_and(|current| Arc::ptr_eq(current, &backend))
        {
            state.stamp = adopted;
            state.invalidate_connection();
        }
    }
    if !shared.shutdown.load(Ordering::SeqCst) {
        let _ = tx.send(Msg::CloudSyncRunDone {
            request_id: Some(request_id),
            library_stamp,
            library_id: Some(library_id),
            action,
            auto: false,
            retry: None,
            auth_failed,
            error_kind,
            retry_after_ms,
            result,
        });
    }
}

// 供测试显式等待后台线程退出；生产关闭只发取消/关闭信号，不阻塞 UI。
#[cfg(test)]
impl CloudSyncRuntime {
    fn wait_shutdown(mut self) {
        self.shutdown();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cloud_sync_ops_tests.rs"]
mod tests;
