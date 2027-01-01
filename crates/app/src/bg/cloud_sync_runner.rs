//! 云同步线程命令与主循环（从 `cloud_sync_ops.rs` 拆出保持体量红线）。

use std::time::{Duration, Instant};

use super::*;

pub(super) enum CloudSyncCommand {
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
    ListLibraries {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
        scope: String,
    },
    LocalSummary {
        request_id: u64,
        library_stamp: String,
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
        expected_library_id: Option<String>,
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
    RetryFloor {
        library_stamp: String,
        target: CloudSyncTarget,
        delay_ms: u64,
    },
    Shutdown,
}

pub(super) fn thread_main(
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

pub(super) fn handle_command(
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
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncTestDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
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
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncStatusDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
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
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncInspectDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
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
        CloudSyncCommand::ListLibraries {
            request_id,
            library_stamp,
            target,
            scope,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncLibraryListDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
                return;
            };
            let (task_id, cancel) = {
                let mut state = shared.state();
                if state.stamp != library_stamp
                    || state
                        .canceled_lists
                        .get(&library_stamp)
                        .is_some_and(|canceled| *canceled >= request_id)
                {
                    return;
                }
                if state.active.is_some() {
                    drop(state);
                    let _ = tx.send(Msg::CloudSyncLibraryListDone {
                        request_id,
                        library_stamp,
                        result: Err("当前有其他同步任务进行中，请稍后重试".to_string()),
                    });
                    return;
                }
                let Some((task_id, cancel)) = shared.begin_task(&mut state, false, false) else {
                    return;
                };
                if let Some(task) = state.active.as_mut() {
                    task.listing = Some((library_stamp.clone(), request_id));
                }
                (task_id, cancel)
            };
            let result = backend
                .cloud_sync_list_libraries(&target, &scope, &cancel)
                .map_err(|error| error.to_string());
            shared.finish_task(task_id);
            let _ = tx.send(Msg::CloudSyncLibraryListDone {
                request_id,
                library_stamp,
                result,
            });
        }
        CloudSyncCommand::LocalSummary {
            request_id,
            library_stamp,
        } => {
            let Some(backend) = shared.snapshot_backend(&library_stamp) else {
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncLocalSummaryDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
                return;
            };
            let result = backend
                .cloud_sync_local_summary()
                .map_err(|error| error.to_string());
            let _ = tx.send(Msg::CloudSyncLocalSummaryDone {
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
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncPendingDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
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
            expected_library_id,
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
                .cloud_sync_merge_preview_expected_library(
                    &target,
                    &dest_root,
                    &dest_name,
                    expected_library_id.as_deref(),
                    &cancel,
                    &mut on_progress,
                )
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
                if shared.state().stamp == library_stamp {
                    let _ = tx.send(Msg::CloudSyncConflictsDone {
                        request_id,
                        library_stamp,
                        result: Err("当前图库尚未就绪，请稍后重试".to_string()),
                    });
                }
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
        CloudSyncCommand::RetryFloor {
            library_stamp,
            target,
            delay_ms,
        } => {
            let state = shared.state();
            if state.stamp == library_stamp {
                schedule.record_service_floor(
                    &target,
                    now,
                    Duration::from_millis(delay_ms),
                );
            }
        }
        CloudSyncCommand::Shutdown => {}
    }
}

pub(super) fn run_manual(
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
        let delay = schedule.retry_wait(&run.target, now);
        if !delay.is_zero() {
            let _ = tx.send(Msg::CloudSyncProgress {
                library_stamp: run.library_stamp.clone(),
                request_id: Some(run.request_id),
                auto: false,
                progress: CloudSyncProgress::WaitingForRateLimit { delay },
                at: now,
            });
            schedule.defer_manual(run);
            return;
        }
    }
    let ManualRun {
        request_id,
        library_stamp,
        epoch,
        action,
        target,
        expected_library_id,
    } = run;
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
    let mut throttle = ProgressThrottle::default();
    let mut on_progress = |progress: CloudSyncProgress| {
        let at = Instant::now();
        if !throttle.should_send(progress, at) {
            return;
        }
        let _ = tx.send(Msg::CloudSyncProgress {
            library_stamp: library_stamp.clone(),
            request_id: Some(request_id),
            auto: false,
            progress,
            at,
        });
    };
    let result = backend.cloud_sync_run_expected_library(
        &target,
        action,
        expected_library_id.as_deref(),
        &cancel,
        &mut on_progress,
    );
    if let Err(error) = &result {
        schedule.record_retry_after(&target, Instant::now().max(now), error);
    }
    let error_kind = result
        .as_ref()
        .err()
        .map(super::cloud_sync_helpers::classify_sync_error);
    let auth_failed =
        error_kind == Some(fullfold_core::CloudSyncErrorKind::NeedsAuth);
    {
        let mut state = shared.state();
        if !cancel.load(Ordering::SeqCst) && state.epoch == epoch
            && let Some(session) = state.session.as_mut().filter(|session| session.target == target)
        {
            if result.is_ok() {
                session.auth_paused = false;
            } else if auth_failed {
                session.auth_paused = true;
            }
        }
    }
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
