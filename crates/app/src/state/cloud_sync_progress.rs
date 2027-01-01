//! Monotonic clock and measured upload rate for a single cloud sync run.

use std::time::Duration;

use fullfold_core::{
    CloudSyncAction, CloudSyncProgress, CloudSyncPushPhase, CloudSyncPushProgress,
};
use web_time::Instant;

use super::CloudSyncRunUi;

const RATE_SAMPLE_INTERVAL: Duration = Duration::from_millis(300);
const RATE_MAX_AGE: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(crate) struct CloudSyncProgressView {
    pub step: CloudSyncProgress,
    pub started_at: Instant,
    changed_at: Instant,
    sample_at: Instant,
    sample_bytes: u64,
    last_upload_at: Option<Instant>,
    rate: Option<f64>,
    upload_samples: u8,
}

fn attachment_transfer(step: CloudSyncProgress) -> Option<CloudSyncPushProgress> {
    match step {
        CloudSyncProgress::Pushing(push) if push.phase == CloudSyncPushPhase::Attachments => {
            Some(push)
        }
        _ => None,
    }
}

impl CloudSyncProgressView {
    pub fn new(step: CloudSyncProgress, at: Instant) -> Self {
        Self {
            step,
            started_at: at,
            changed_at: at,
            sample_at: at,
            sample_bytes: attachment_transfer(step).map_or(0, |p| p.run_attachment_bytes_uploaded),
            last_upload_at: None,
            rate: None,
            upload_samples: 0,
        }
    }

    pub fn update(&mut self, step: CloudSyncProgress, at: Instant) {
        let previous = attachment_transfer(self.step);
        self.step = step;
        self.changed_at = at;
        let Some(current) = attachment_transfer(step) else {
            return;
        };
        let bytes = current.run_attachment_bytes_uploaded;
        let Some(previous) = previous.filter(|p| p.batch == current.batch) else {
            self.sample_at = at;
            self.sample_bytes = bytes;
            self.last_upload_at = None;
            self.rate = None;
            self.upload_samples = 0;
            return;
        };
        if bytes <= previous.run_attachment_bytes_uploaded {
            return;
        }
        if self
            .last_upload_at
            .is_some_and(|last| at.saturating_duration_since(last) > RATE_MAX_AGE)
        {
            // 空闲超过一个采样窗口后重新计时，避免把停顿算进上传速度。
            self.rate = None;
            self.upload_samples = 0;
            self.sample_at = at;
            self.sample_bytes = bytes;
            self.last_upload_at = Some(at);
            return;
        }
        self.last_upload_at = Some(at);
        self.upload_samples = self.upload_samples.saturating_add(1);
        let window = at.saturating_duration_since(self.sample_at);
        if window >= RATE_SAMPLE_INTERVAL && bytes > self.sample_bytes {
            let measured = (bytes - self.sample_bytes) as f64 / window.as_secs_f64();
            self.rate = Some(
                self.rate
                    .map_or(measured, |rate| 0.7 * rate + 0.3 * measured),
            );
            self.sample_at = at;
            self.sample_bytes = bytes;
        }
    }

    pub fn waiting_for_rate_limit(&self, now: Instant) -> Option<Duration> {
        match self.step {
            CloudSyncProgress::WaitingForRateLimit { delay } => {
                Some(delay.saturating_sub(now.saturating_duration_since(self.changed_at)))
            }
            _ => None,
        }
    }

    pub fn rate(&self, now: Instant) -> Option<f64> {
        let current = attachment_transfer(self.step)?;
        if current.attachments_ready >= current.attachments_total
            || now.saturating_duration_since(self.last_upload_at?) > RATE_MAX_AGE
        {
            return None;
        }
        self.rate
    }

    pub fn eta(&self, now: Instant) -> Option<Duration> {
        let current = attachment_transfer(self.step)?;
        if self.upload_samples < 2
            || current.attachment_bytes_ready >= current.attachment_bytes_total
        {
            return None;
        }
        let remaining = (current.attachment_bytes_total - current.attachment_bytes_ready) as f64;
        Duration::try_from_secs_f64(remaining / self.rate(now)?).ok()
    }
}

impl CloudSyncRunUi {
    /// 返回是否接受这条进度，以及它是否开启了新一轮自动同步。
    pub(crate) fn receive_progress(
        &mut self,
        request_id: Option<u64>,
        auto: bool,
        progress: CloudSyncProgress,
        at: web_time::Instant,
    ) -> Option<bool> {
        let fresh_auto = auto && !self.pending;
        if auto {
            if request_id.is_some() || (self.pending && !self.auto) {
                return None;
            }
            self.auto = true;
            self.action = Some(CloudSyncAction::SyncNow);
            self.error = None;
        } else if !self.pending || self.auto || request_id != Some(self.request_id) {
            return None;
        }
        if fresh_auto {
            self.progress = None;
            self.clock_scheduled = false;
        }
        self.pending = true;
        self.retry = None;
        if let Some(view) = &mut self.progress {
            view.update(progress, at);
        } else {
            self.progress = Some(CloudSyncProgressView::new(progress, at));
        }
        Some(fresh_auto)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::{CloudSyncPushPhase, CloudSyncPushProgress};

    fn push(
        batch: usize,
        ready: usize,
        uploaded: u64,
        run_uploaded: u64,
    ) -> CloudSyncProgress {
        CloudSyncProgress::Pushing(CloudSyncPushProgress {
            batch,
            phase: CloudSyncPushPhase::Attachments,
            items_total: 6,
            items_ready: ready,
            run_items_committed: 0,
            attachments_total: 6,
            attachments_ready: ready,
            attachment_bytes_total: 6_000_000,
            attachment_bytes_ready: uploaded,
            attachment_bytes_uploaded: uploaded,
            run_attachment_bytes_uploaded: run_uploaded,
        })
    }

    #[test]
    fn rate_and_eta_use_measured_uploaded_bytes_and_reset_after_idle() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut view = CloudSyncProgressView::new(push(1, 0, 0, 0), t0);
        assert!(view.rate(t0).is_none());
        assert!(view.eta(t0).is_none());

        view.update(push(1, 1, 1_000_000, 1_000_000), at(500));
        let rate = view.rate(at(500)).unwrap();
        assert!((rate - 2_000_000.).abs() < 1.0, "rate={rate}");
        assert!(view.eta(at(500)).is_none(), "单个样本不估算剩余时间");

        view.update(push(1, 2, 2_000_000, 2_000_000), at(1_000));
        let eta = view.eta(at(1_000)).unwrap();
        assert!((eta.as_secs_f64() - 2.0).abs() < 0.05, "eta={eta:?}");

        assert!(view.rate(at(7_000)).is_none(), "空闲超过 5 秒不再显示旧速度");
        assert!(view.eta(at(7_000)).is_none());

        view.update(push(1, 3, 3_000_000, 3_000_000), at(7_000));
        assert!(view.rate(at(7_000)).is_none(), "长空闲后的首个增量不造假速度");
        assert!(view.eta(at(7_000)).is_none());

        view.update(push(1, 4, 4_000_000, 4_000_000), at(7_500));
        let rate = view.rate(at(7_500)).unwrap();
        assert!((rate - 2_000_000.).abs() < 1.0, "停顿后重新采样 rate={rate}");
        assert!(view.eta(at(7_500)).is_none());

        view.update(push(1, 5, 5_000_000, 5_000_000), at(8_000));
        let eta = view.eta(at(8_000)).unwrap();
        assert!((eta.as_secs_f64() - 0.5).abs() < 0.05, "eta={eta:?}");

        view.update(push(2, 1, 5_500_000, 6_500_000), at(8_500));
        assert!(view.rate(at(8_500)).is_none(), "新批次重新采样");
        assert!(view.eta(at(8_500)).is_none());

        let mut done = CloudSyncProgressView::new(push(1, 6, 6_000_000, 6_000_000), t0);
        done.update(push(1, 6, 6_000_000, 6_000_000), at(1_000));
        assert!(done.rate(at(1_000)).is_none());
        assert!(done.eta(at(1_000)).is_none());
    }

    #[test]
    fn reused_attachments_do_not_create_upload_speed_or_eta() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut view = CloudSyncProgressView::new(push(1, 0, 0, 1_000), t0);
        view.update(push(1, 1, 1_000_000, 1_000), at(600));
        view.update(push(1, 2, 2_000_000, 1_000), at(1_200));
        assert!(view.rate(at(1_200)).is_none());
        assert!(view.eta(at(1_200)).is_none());
    }

    #[test]
    fn waiting_for_rate_limit_counts_down_from_event_time() {
        let t0 = Instant::now();
        let view = CloudSyncProgressView::new(
            CloudSyncProgress::WaitingForRateLimit {
                delay: Duration::from_secs(5),
            },
            t0,
        );
        assert_eq!(
            view.waiting_for_rate_limit(t0 + Duration::from_secs(2)),
            Some(Duration::from_secs(3))
        );
        assert_eq!(
            view.waiting_for_rate_limit(t0 + Duration::from_secs(9)),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn manual_and_auto_progress_are_admitted_only_for_active_matching_runs() {
        let t0 = Instant::now();
        let mut manual = CloudSyncRunUi::default();
        assert_eq!(
            manual.receive_progress(Some(1), false, CloudSyncProgress::Connecting, t0),
            None
        );

        manual.pending = true;
        manual.request_id = 7;
        manual.retry = Some(crate::state::cloud_sync::CloudSyncRetryInfo {
            attempt: 1,
            max_attempts: 3,
            delay_ms: 2_000,
        });
        manual.error = Some("old error".into());
        assert_eq!(
            manual.receive_progress(Some(6), false, CloudSyncProgress::Pulling, t0),
            None
        );
        assert_eq!(
            manual.receive_progress(None, true, CloudSyncProgress::Pulling, t0),
            None,
            "手动运行挂起时不得被自动进度覆盖"
        );
        assert_eq!(
            manual.receive_progress(Some(7), false, CloudSyncProgress::Pulling, t0),
            Some(false)
        );
        assert_eq!(
            manual.progress.as_ref().map(|view| view.step),
            Some(CloudSyncProgress::Pulling)
        );
        assert!(manual.retry.is_none());
        assert_eq!(manual.error.as_deref(), Some("old error"), "手动进度不清旧错误");

        let mut auto = CloudSyncRunUi::default();
        auto.error = Some("auto error".into());
        auto.clock_scheduled = true;
        assert_eq!(
            auto.receive_progress(Some(3), true, CloudSyncProgress::Connecting, t0),
            None,
            "自动进度不允许携带手动请求号"
        );
        assert_eq!(
            auto.receive_progress(None, true, push(1, 1, 1, 1), t0),
            Some(true)
        );
        assert!(auto.pending && auto.auto);
        assert_eq!(auto.action, Some(CloudSyncAction::SyncNow));
        assert!(auto.error.is_none() && auto.retry.is_none());
        assert!(!auto.clock_scheduled);
        let started = auto.progress.as_ref().unwrap().started_at;
        assert_eq!(
            auto.receive_progress(None, true, push(1, 2, 2, 2), t0 + Duration::from_secs(1)),
            Some(false)
        );
        assert_eq!(auto.progress.as_ref().unwrap().started_at, started);
        assert_eq!(
            auto.receive_progress(Some(1), false, CloudSyncProgress::Pulling, t0),
            None,
            "自动运行挂起时拒绝手动进度"
        );

        let mut fresh = CloudSyncRunUi::default();
        fresh.pending = false;
        fresh.auto = true;
        let mut pending_view = CloudSyncProgressView::new(CloudSyncProgress::Connecting, t0);
        pending_view.update(CloudSyncProgress::Pulling, t0);
        fresh.progress = Some(pending_view);
        fresh.clock_scheduled = true;
        let later = t0 + Duration::from_secs(5);
        assert_eq!(
            fresh.receive_progress(None, true, push(2, 0, 0, 0), later),
            Some(true),
            "上一轮已结束后自动进度开启新一轮并重建进度"
        );
        assert_eq!(fresh.progress.as_ref().unwrap().started_at, later);
        assert_eq!(fresh.progress.as_ref().unwrap().step, push(2, 0, 0, 0));
        assert!(!fresh.clock_scheduled);
    }
}
