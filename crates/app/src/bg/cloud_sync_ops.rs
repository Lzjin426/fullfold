//! 云同步独立后台线程：网络操作不占用通用 `fullfold-bg` 队列，按库代次取消旧任务，
//! 自动同步显式启用后响应启动、回前台、本地变更和后台进度轻查。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fullfold_core::{CloudSyncAction, CloudSyncProgress, CloudSyncTarget};

use super::*;
use crate::state::cloud_sync::CloudSyncRetryInfo;

use super::cloud_sync_helpers::{AutoSchedule, AutoWork, CloudSyncTiming, ProgressThrottle};
pub(super) use super::cloud_sync_triggers::job_marks_local_change;

#[path = "cloud_sync_auto.rs"]
mod auto;
use auto::{auto_action_after_probe, run_auto_once};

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
    canceled_lists: HashMap<String, u64>,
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
    listing: Option<(String, u64)>,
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
                canceled_lists: HashMap::new(),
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
        state.active = Some(ActiveTask {
            id,
            cancel: cancel.clone(),
            auto,
            probe,
            listing: None,
        });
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
    expected_library_id: Option<String>,
}

impl ManualRun {
    pub(super) fn matches(&self, stamp: &str, epoch: u64) -> bool {
        self.library_stamp == stamp && self.epoch == epoch
    }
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
                        expected_library_id,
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
                            expected_library_id,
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
                    CloudJob::ListLibraries {
                        request_id,
                        library_stamp,
                        target,
                        scope,
                    } => {
                        {
                            let mut state = self.shared.state();
                            if state.stamp != library_stamp {
                                return Ok(());
                            }
                            if state
                                .canceled_lists
                                .get(&library_stamp)
                                .is_some_and(|canceled| *canceled >= request_id)
                            {
                                return Ok(());
                            }
                            // 仅取消同一图库尚未结束的列表任务；正在写入的同步任务绝不受影响。
                            if let Some(task) = state.active.as_ref()
                                && task
                                    .listing
                                    .as_ref()
                                    .is_some_and(|(stamp, _)| stamp == &library_stamp)
                            {
                                task.cancel.store(true, Ordering::SeqCst);
                            }
                        }
                        self.send(CloudSyncCommand::ListLibraries {
                            request_id,
                            library_stamp,
                            target,
                            scope,
                        });
                    }
                    CloudJob::CancelLibraryList {
                        library_stamp,
                        request_id,
                    } => {
                        let mut state = self.shared.state();
                        if state.stamp != library_stamp {
                            return Ok(());
                        }
                        // 尚未开始的列表请求也据此作废；进入工作线程前会再次检查该标记。
                        state
                            .canceled_lists
                            .entry(library_stamp.clone())
                            .and_modify(|canceled| {
                                if request_id > *canceled {
                                    *canceled = request_id;
                                }
                            })
                            .or_insert(request_id);
                        // 列表网络请求可能正阻塞在工作线程内：仅匹配图库 + 请求号时置位取消令牌。
                        if let Some(task) = state.active.as_ref()
                            && task.listing.as_ref().is_some_and(|(stamp, id)| {
                                stamp == &library_stamp && *id == request_id
                            })
                        {
                            task.cancel.store(true, Ordering::SeqCst);
                        }
                    }
                    CloudJob::LocalSummary {
                        request_id,
                        library_stamp,
                    } => {
                        self.send(CloudSyncCommand::LocalSummary {
                            request_id,
                            library_stamp,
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
                        expected_library_id,
                        dest_root,
                        dest_name,
                    } => {
                        self.send(CloudSyncCommand::MergePreview {
                            request_id,
                            library_stamp,
                            target,
                            expected_library_id,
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
                    CloudJob::RetryFloor {
                        library_stamp,
                        target,
                        retry_after_until_ms,
                    } => {
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|duration| duration.as_millis() as i64)
                            .unwrap_or(0);
                        if retry_after_until_ms > now_ms {
                            self.send(CloudSyncCommand::RetryFloor {
                                library_stamp,
                                target,
                                delay_ms: (retry_after_until_ms - now_ms) as u64,
                            });
                        }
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

#[path = "cloud_sync_runner.rs"]
mod runner;
use runner::{CloudSyncCommand, handle_command, run_manual, thread_main};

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
