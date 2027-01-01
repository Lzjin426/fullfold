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
            || current.attachment_bytes_uploaded < current.attachment_bytes_ready
        {
            // 复用附件会抬高就绪字节但不消耗上传带宽；混合批次不用上传速度外推总剩余量。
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
#[path = "../../tests/unit/cloud_sync_progress_tests.rs"]
mod tests;
