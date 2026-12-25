//! 云同步进度回调（节流 ≤2 次/秒）与引擎控制适配（暂停令牌 + 进度上报）。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fullfold_core::sync::{SyncControl, SyncProgress};

use super::cloud_sync_runtime::CloudMsgSink;
use super::cloud_sync_msgs::CloudSyncMsg;
use super::Msg;

/// 进度消息最小间隔（500 ms → 节流 ≤2 次/秒）。
pub(super) const PROGRESS_MIN_INTERVAL_MS: u64 = 500;

/// 创建带 ≤2 次/秒节流的进度回调（取消后不再投递；首个事件立即投递）。
pub(super) fn progress_emitter(
    sink: &CloudMsgSink,
    library_gen: u64,
    cancel: &Arc<AtomicBool>,
) -> Arc<dyn Fn(SyncProgress) + Send + Sync> {
    let sink = sink.clone();
    let cancel = cancel.clone();
    let last_emit: Mutex<Option<Instant>> = Mutex::new(None);
    Arc::new(move |progress: SyncProgress| {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut last = last_emit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let now = Instant::now();
            if let Some(prev) = *last {
                if now.saturating_duration_since(prev)
                    < Duration::from_millis(PROGRESS_MIN_INTERVAL_MS)
                {
                    return;
                }
            }
            *last = Some(now);
        }
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncProgress {
            library_gen,
            progress,
        }));
    })
}

/// 同步引擎控制：独立暂停令牌 + 进度回调。
pub(super) struct EngineControl<'a> {
    pub(super) pause: &'a Arc<AtomicBool>,
    pub(super) progress: Option<Arc<dyn Fn(SyncProgress) + Send + Sync>>,
}

impl SyncControl for EngineControl<'_> {
    fn is_paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    fn on_progress(&self, progress: &SyncProgress) {
        if let Some(callback) = &self.progress {
            callback(progress.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bg::cloud_sync_msgs::CloudSyncMsg;
    use crate::bg::Msg;
    use fullfold_core::sync::SyncPhase;
    use std::time::Duration;

    #[test]
    fn progress_emitter_throttles_to_two_per_second_and_stops_when_cancelled() {
        let received: Arc<Mutex<Vec<(Instant, SyncProgress)>>> = Arc::new(Mutex::new(Vec::new()));
        let out = received.clone();
        let sink: CloudMsgSink = Arc::new(move |msg| {
            if let Msg::CloudSync(CloudSyncMsg::CloudSyncProgress {
                library_gen,
                progress,
            }) = msg
            {
                assert_eq!(library_gen, 7);
                out.lock().unwrap().push((Instant::now(), progress));
            }
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let emitter = progress_emitter(&sink, 7, &cancel);
        let progress = |done: usize| SyncProgress {
            phase: SyncPhase::Uploading,
            objects_done: done,
            objects_total: Some(10),
            ..Default::default()
        };
        for done in 0..5 {
            emitter(progress(done));
        }
        assert_eq!(received.lock().unwrap().len(), 1, "首个事件立即投递，500ms 内其余事件被节流");
        std::thread::sleep(Duration::from_millis(520));
        emitter(progress(5));
        emitter(progress(6));
        let events = received.lock().unwrap().clone();
        assert_eq!(events.len(), 2);
        assert!(
            events[1].0.saturating_duration_since(events[0].0)
                >= Duration::from_millis(PROGRESS_MIN_INTERVAL_MS),
            "不得高于 2 次/秒"
        );
        assert_eq!(events[1].1.objects_done, 5);

        cancel.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(520));
        emitter(progress(7));
        assert_eq!(received.lock().unwrap().len(), 2, "取消后不再投递进度");
    }
}
