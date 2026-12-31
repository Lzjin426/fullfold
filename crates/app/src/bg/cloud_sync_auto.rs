//! 在现有同步线程内执行一轮合并同步或只读进度检查。

use super::*;

pub(super) fn run_auto_once(
    tx: &MsgSink,
    shared: &CloudSyncShared,
    timing: &CloudSyncTiming,
    schedule: &mut AutoSchedule,
    epoch: u64,
    work: AutoWork,
) {
    let (backend, target, stamp, start_version, task_id, cancel) = {
        let mut state = shared.state();
        if state.auto_epoch != epoch || !state.auto_ready(&state.stamp) {
            return;
        }
        let (Some(backend), Some(session)) = (state.backend.clone(), state.session.as_ref()) else {
            return;
        };
        let target = session.target.clone();
        let Some((task_id, cancel)) = shared.begin_task(&mut state, true, work == AutoWork::Probe)
        else {
            return;
        };
        (
            backend,
            target,
            state.stamp.clone(),
            state.auto_change_version,
            task_id,
            cancel,
        )
    };
    let mut retry_work = work;
    let result = (|| {
        if work == AutoWork::Probe {
            if !backend.cloud_sync_probe(&target, &cancel)? {
                return Ok(None);
            }
            let mut state = shared.state();
            if cancel.load(Ordering::SeqCst)
                || shared.shutdown.load(Ordering::SeqCst)
                || state.auto_epoch != epoch
                || !state.auto_ready(&stamp)
                || state.manual_queued > 0
            {
                return Err(fullfold_core::CoreError::Canceled);
            }
            if let Some(task) = state.active.as_mut().filter(|task| task.id == task_id) {
                task.probe = false;
            }
        }

        retry_work = AutoWork::Sync;
        let mut on_progress = |progress: CloudSyncProgress| {
            let state = shared.state();
            if state.auto_epoch == epoch
                && state.auto_ready(&stamp)
                && !cancel.load(Ordering::SeqCst)
                && !shared.shutdown.load(Ordering::SeqCst)
            {
                let _ = tx.send(Msg::CloudSyncProgress {
                    library_stamp: stamp.clone(),
                    request_id: None,
                    auto: true,
                    progress,
                });
            }
        };
        backend
            .cloud_sync_run(&target, CloudSyncAction::SyncNow, &cancel, &mut on_progress)
            .map(Some)
    })();
    shared.finish_task(task_id);
    let now = Instant::now();
    if let Err(error) = &result {
        schedule.record_retry_after(&target, now, error);
    }
    let library_id = backend.info().id;
    let mut state = shared.state();
    if shared.shutdown.load(Ordering::SeqCst)
        || cancel.load(Ordering::SeqCst)
        || state.auto_epoch != epoch
        || !state.auto_ready(&stamp)
    {
        return;
    }

    let (result, retry, auth_failed) = match result {
        Ok(summary) => {
            schedule.succeeded();
            if state.auto_change_version != start_version {
                schedule.request_sync(now + timing.debounce);
            }
            let Some(summary) = summary else { return };
            (Ok(summary), None, false)
        }
        Err(fullfold_core::CoreError::Canceled) => return,
        Err(error) => {
            let auth_failed = error.cloud_sync_auth_failed();
            if auth_failed && let Some(session) = state.session.as_mut() {
                session.auth_paused = true;
            }
            let retry = schedule
                .failed(retry_work, now, timing, &error)
                .map(|(attempt, delay)| CloudSyncRetryInfo {
                    attempt,
                    max_attempts: timing.max_auto_retries,
                    delay_ms: delay.as_millis().min(u128::from(u64::MAX)) as u64,
                });
            let denied = matches!(
                &error,
                fullfold_core::CoreError::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied
            );
            if retry_work == AutoWork::Probe && !denied {
                return;
            }
            (Err(error.to_string()), retry, auth_failed)
        }
    };
    let _ = tx.send(Msg::CloudSyncRunDone {
        request_id: None,
        library_stamp: stamp,
        library_id: Some(library_id),
        action: CloudSyncAction::SyncNow,
        auto: true,
        retry,
        auth_failed,
        result,
    });
}
