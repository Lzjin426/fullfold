//! 云同步独立后台线程：网络操作不占用通用 `fullfold-bg` 队列，按库代次取消旧任务，
//! 自动同步只在显式启用后由启动/回前台/实际变更触发，并对断线做有界重试。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fullfold_core::{CloudSyncAction, CloudSyncProgress, CloudSyncTarget};

use super::*;
use crate::state::cloud_sync::CloudSyncRetryInfo;

pub(super) use super::cloud_sync_helpers::{CloudSyncTiming, is_retryable_auto_error};
pub(super) use super::cloud_sync_triggers::job_marks_local_change;

#[derive(Clone)]
struct SessionState {
    target: CloudSyncTarget,
    auto_sync: bool,
}

struct SharedState {
    backend: Option<SharedBackend>,
    stamp: String,
    epoch: u64,
    session: Option<SessionState>,
    auto_change_version: u64,
}

struct ActiveTask {
    id: u64,
    cancel: Arc<AtomicBool>,
    auto: bool,
    stamp: String,
}

struct CloudSyncShared {
    state: Mutex<SharedState>,
    active: Mutex<Option<ActiveTask>>,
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
                session: None,
                auto_change_version: 0,
            }),
            active: Mutex::new(None),
            task_seq: AtomicU64::new(1),
            shutdown: AtomicBool::new(false),
        }
    }

    fn snapshot_backend(&self, stamp: &str) -> Option<SharedBackend> {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.stamp != stamp {
            return None;
        }
        state.backend.clone()
    }

    fn begin_task(&self, stamp: Option<&str>, auto: bool) -> Option<(u64, Arc<AtomicBool>)> {
        if self.shutdown.load(Ordering::SeqCst) {
            return None;
        }
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(stamp) = stamp
            && state.stamp != stamp
        {
            return None;
        }
        if state.backend.is_none() {
            return None;
        }
        let id = self.task_seq.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(previous) = active.replace(ActiveTask {
            id,
            cancel: cancel.clone(),
            auto,
            stamp: state.stamp.clone(),
        }) {
            previous.cancel.store(true, Ordering::SeqCst);
        }
        Some((id, cancel))
    }

    fn finish_task(&self, id: u64) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.as_ref().is_some_and(|task| task.id == id) {
            *active = None;
        }
    }

    fn cancel_active(&self, stamp: Option<&str>, only_auto: bool) {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(task) = active.as_ref() {
            let stamp_matches = stamp.is_none_or(|stamp| task.stamp == stamp);
            if stamp_matches && (!only_auto || task.auto) {
                task.cancel.store(true, Ordering::SeqCst);
            }
        }
    }

    fn auto_ready(&self, stamp: &str) -> bool {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.stamp == stamp
            && state.backend.is_some()
            && state
                .session
                .as_ref()
                .is_some_and(|session| session.auto_sync)
            && !self.shutdown.load(Ordering::SeqCst)
    }
}

enum CloudSyncCommand {
    /// 会话配置变化：`schedule` 为真表示这是显式启用/启动检查，立即安排一轮同步。
    Wake {
        stamp: String,
        schedule: bool,
    },
    Foreground {
        stamp: String,
    },
    LocalChange {
        stamp: String,
    },
    Test {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
    },
    Status {
        request_id: u64,
        library_stamp: String,
    },
    Run {
        request_id: u64,
        library_stamp: String,
        action: CloudSyncAction,
        target: CloudSyncTarget,
    },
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
        {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            state.backend = backend;
            state.stamp = stamp.clone();
            state.epoch = state.epoch.wrapping_add(1);
            state.session = None;
            state.auto_change_version = 0;
        }
        self.shared.cancel_active(None, false);
        let _ = self.tx.send(CloudSyncCommand::Wake {
            stamp,
            schedule: false,
        });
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
                        self.send(CloudSyncCommand::Run {
                            request_id,
                            library_stamp,
                            action,
                            target,
                        });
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
                        let ready = {
                            let mut state = self
                                .shared
                                .state
                                .lock()
                                .unwrap_or_else(|error| error.into_inner());
                            if state.stamp != library_stamp {
                                return Ok(());
                            }
                            state.session =
                                target.filter(|_| auto_sync).map(|target| SessionState {
                                    target,
                                    auto_sync: true,
                                });
                            state.session.is_some()
                        };
                        if !ready {
                            self.shared.cancel_active(Some(&library_stamp), true);
                        }
                        self.send(CloudSyncCommand::Wake {
                            stamp: library_stamp,
                            schedule: ready && trigger,
                        });
                    }
                    CloudJob::Foreground { library_stamp } => {
                        self.send(CloudSyncCommand::Foreground {
                            stamp: library_stamp,
                        });
                    }
                    CloudJob::Disconnect { library_stamp } => {
                        {
                            let mut state = self
                                .shared
                                .state
                                .lock()
                                .unwrap_or_else(|error| error.into_inner());
                            if state.stamp == library_stamp {
                                state.session = None;
                            }
                        }
                        self.shared.cancel_active(Some(&library_stamp), false);
                        self.send(CloudSyncCommand::Wake {
                            stamp: library_stamp,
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
        let stamp = {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if state.backend.is_none()
                || !state
                    .session
                    .as_ref()
                    .is_some_and(|session| session.auto_sync)
            {
                return;
            }
            state.auto_change_version = state.auto_change_version.wrapping_add(1);
            state.stamp.clone()
        };
        self.send(CloudSyncCommand::LocalChange { stamp });
    }

    pub(super) fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.cancel_active(None, false);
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
    let mut pending: Option<(Instant, u64)> = None;
    let mut retry_attempt = 0u32;
    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        let now = Instant::now();
        if let Some((deadline, epoch)) = pending {
            if now >= deadline {
                pending = None;
                let current_epoch = shared
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .epoch;
                if epoch == current_epoch {
                    run_auto_once(&tx, &shared, &timing, &mut retry_attempt, &mut pending);
                }
                continue;
            }
        }
        let received = match pending {
            Some((deadline, _)) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                rx.recv_timeout(wait).map_err(|error| match error {
                    RecvTimeoutError::Timeout => RecvTimeoutError::Timeout,
                    RecvTimeoutError::Disconnected => RecvTimeoutError::Disconnected,
                })
            }
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let command = match received {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        handle_command(
            command,
            &tx,
            &shared,
            &timing,
            &mut pending,
            &mut retry_attempt,
        );
    }
}

fn current_epoch(shared: &CloudSyncShared) -> u64 {
    shared
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .epoch
}

fn handle_command(
    command: CloudSyncCommand,
    tx: &MsgSink,
    shared: &Arc<CloudSyncShared>,
    timing: &CloudSyncTiming,
    pending: &mut Option<(Instant, u64)>,
    retry_attempt: &mut u32,
) {
    match command {
        CloudSyncCommand::Wake { stamp, schedule } => {
            let state = shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let ready = state.stamp == stamp
                && state.backend.is_some()
                && state
                    .session
                    .as_ref()
                    .is_some_and(|session| session.auto_sync);
            let epoch = state.epoch;
            drop(state);
            if !ready {
                *pending = None;
                *retry_attempt = 0;
                return;
            }
            if pending.is_some_and(|(_, pending_epoch)| pending_epoch != epoch) {
                *pending = None;
                *retry_attempt = 0;
            }
            if schedule {
                *pending = Some((Instant::now(), epoch));
                *retry_attempt = 0;
            }
        }
        CloudSyncCommand::Foreground { stamp } => {
            if shared.auto_ready(&stamp) && pending.is_none() {
                *pending = Some((Instant::now(), current_epoch(shared)));
            }
        }
        CloudSyncCommand::LocalChange { stamp } => {
            if !shared.auto_ready(&stamp) {
                return;
            }
            if pending.is_none() {
                *retry_attempt = 0;
                *pending = Some((Instant::now() + timing.debounce, current_epoch(shared)));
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
            let result = backend
                .cloud_sync_test(&target)
                .map_err(|error| error.to_string());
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
        CloudSyncCommand::Run {
            request_id,
            library_stamp,
            action,
            target,
        } => {
            let Some((task_id, cancel)) = shared.begin_task(Some(&library_stamp), false) else {
                return;
            };
            *pending = None;
            *retry_attempt = 0;
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                shared.finish_task(task_id);
                return;
            };
            let mut on_progress = |progress: CloudSyncProgress| {
                let _ = tx.send(Msg::CloudSyncProgress {
                    library_stamp: library_stamp.clone(),
                    request_id: Some(request_id),
                    auto: false,
                    progress,
                });
            };
            let result = backend
                .cloud_sync_run(&target, action, &cancel, &mut on_progress)
                .map_err(|error| error.to_string());
            shared.finish_task(task_id);
            let library_id = backend.info().id;
            // 加入远端图库会采用远端图库 ID（即使后续拉取失败也已完成采用）：
            // 同步更新内部代次，界面按完成回包里的 library_id 跟进新身份。
            let adopted = backend_library_stamp(&backend);
            if adopted != library_stamp {
                let mut state = shared
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if state.stamp == library_stamp {
                    state.stamp = adopted;
                    state.session = None;
                    state.auto_change_version = 0;
                    state.epoch = state.epoch.wrapping_add(1);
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
                    result,
                });
            }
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
            if resolved
                && pending.is_none()
                && shared.auto_ready(&library_stamp)
                && !shared.shutdown.load(Ordering::SeqCst)
            {
                *retry_attempt = 0;
                *pending = Some((Instant::now() + timing.debounce, current_epoch(shared)));
            }
        }
        CloudSyncCommand::Shutdown => {}
    }
}

fn run_auto_once(
    tx: &MsgSink,
    shared: &Arc<CloudSyncShared>,
    timing: &CloudSyncTiming,
    retry_attempt: &mut u32,
    pending: &mut Option<(Instant, u64)>,
) {
    let prepared = {
        let state = shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let backend = state.backend.clone();
        let session = state.session.clone();
        let stamp = state.stamp.clone();
        let epoch = state.epoch;
        match (backend, session) {
            (Some(backend), Some(session)) if session.auto_sync && !stamp.is_empty() => Some((
                backend,
                session.target,
                stamp,
                epoch,
                state.auto_change_version,
            )),
            _ => None,
        }
    };
    let Some((backend, target, stamp, epoch, start_version)) = prepared else {
        return;
    };
    let Some((task_id, cancel)) = shared.begin_task(Some(&stamp), true) else {
        return;
    };
    let mut on_progress = |progress: CloudSyncProgress| {
        let _ = tx.send(Msg::CloudSyncProgress {
            library_stamp: stamp.clone(),
            request_id: None,
            auto: true,
            progress,
        });
    };
    let result =
        backend.cloud_sync_run(&target, CloudSyncAction::SyncNow, &cancel, &mut on_progress);
    shared.finish_task(task_id);
    if shared.shutdown.load(Ordering::SeqCst) || cancel.load(Ordering::SeqCst) {
        return;
    }
    let still_current = {
        let state = shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.epoch == epoch && state.stamp == stamp && state.session.is_some()
    };
    if !still_current {
        return;
    }
    let library_id = Some(backend.info().id);
    match result {
        Ok(summary) => {
            *retry_attempt = 0;
            let _ = tx.send(Msg::CloudSyncRunDone {
                request_id: None,
                library_stamp: stamp.clone(),
                library_id,
                action: CloudSyncAction::SyncNow,
                auto: true,
                retry: None,
                result: Ok(summary),
            });
            let version_now = shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .auto_change_version;
            if version_now != start_version {
                *pending = Some((Instant::now() + timing.debounce, epoch));
            }
        }
        Err(error) => {
            let message = error.to_string();
            let retryable = is_retryable_auto_error(&error);
            let retry = if retryable && *retry_attempt < timing.max_auto_retries {
                *retry_attempt += 1;
                let delay = timing.retry_delay(*retry_attempt);
                *pending = Some((Instant::now() + delay, epoch));
                Some(CloudSyncRetryInfo {
                    attempt: *retry_attempt,
                    max_attempts: timing.max_auto_retries,
                    delay_ms: delay.as_millis() as u64,
                })
            } else {
                *retry_attempt = 0;
                None
            };
            let _ = tx.send(Msg::CloudSyncRunDone {
                request_id: None,
                library_stamp: stamp,
                library_id,
                action: CloudSyncAction::SyncNow,
                auto: true,
                retry,
                result: Err(message),
            });
        }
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
