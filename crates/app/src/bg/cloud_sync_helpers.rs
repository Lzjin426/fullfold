//! 云同步后台计时/重试判定纯函数（与队列线程主体分离，保持单文件体量红线）。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use fullfold_core::CoreError;

pub(super) const DEFAULT_MAX_AUTO_RETRIES: u32 = 3;
pub(super) const BACKGROUND_RECEIVE_INTERVAL: Duration = Duration::from_secs(120);
const MAX_FIRST_STAGGER_MS: u64 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AutoWork {
    Sync,
    Probe,
}

/// 同一代次的启动/前台/本地编辑、轻查和退避共用一个唤醒时间。
#[derive(Default)]
pub(super) struct AutoSchedule {
    epoch: Option<u64>,
    probe_at: Option<Instant>,
    pending: Option<(Instant, AutoWork)>,
    retry_attempt: u32,
    retry_floor: Option<(Instant, Duration)>,
}

impl AutoSchedule {
    pub(super) fn bind(&mut self, session: Option<(u64, &str)>, now: Instant) {
        let epoch = session.map(|(epoch, _)| epoch);
        if self.epoch == epoch {
            return;
        }
        *self = Self::default();
        if let Some((epoch, stamp)) = session {
            let mut hasher = DefaultHasher::new();
            stamp.hash(&mut hasher);
            let stagger = Duration::from_millis(hasher.finish() % MAX_FIRST_STAGGER_MS);
            self.epoch = Some(epoch);
            self.probe_at = Some(now + (BACKGROUND_RECEIVE_INTERVAL - stagger));
        }
    }

    pub(super) fn request_sync(&mut self, at: Instant) {
        self.pending = Some(match self.pending {
            Some((deadline, _)) => (deadline, AutoWork::Sync),
            None => (at, AutoWork::Sync),
        });
    }

    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        let deadline = self.pending.map(|(at, _)| at).or(self.probe_at)?;
        let floor = self.retry_floor.map_or(Duration::ZERO, |(started, delay)| {
            delay.saturating_sub(now.saturating_duration_since(started))
        });
        Some(deadline.saturating_duration_since(now).max(floor))
    }

    pub(super) fn take_due(&mut self, now: Instant) -> Option<(u64, AutoWork)> {
        if self.wait(now)? != Duration::ZERO {
            return None;
        }
        let work = self
            .pending
            .take()
            .map_or(AutoWork::Probe, |(_, work)| work);
        if work == AutoWork::Probe {
            self.probe_at = Some(now + BACKGROUND_RECEIVE_INTERVAL);
        } else {
            self.cover_probe(now);
        }
        Some((self.epoch?, work))
    }

    fn cover_probe(&mut self, now: Instant) {
        // 已排队的完整同步会查进度，覆盖即将发生的轻查。
        if self
            .probe_at
            .is_some_and(|at| at <= now + Duration::from_secs(1))
        {
            self.probe_at = Some(now + BACKGROUND_RECEIVE_INTERVAL);
        }
    }

    pub(super) fn manual_started(&mut self, now: Instant) {
        self.pending = None;
        self.retry_attempt = 0;
        self.cover_probe(now);
    }

    pub(super) fn succeeded(&mut self) {
        self.retry_attempt = 0;
        self.retry_floor = None;
    }

    pub(super) fn defer(&mut self, now: Instant, delay: Duration) {
        let remaining = self
            .retry_floor
            .map_or(Duration::ZERO, |(started, previous)| {
                previous.saturating_sub(now.saturating_duration_since(started))
            });
        self.retry_floor = Some((now, delay.max(remaining)));
    }

    pub(super) fn failed(
        &mut self,
        work: AutoWork,
        now: Instant,
        timing: &CloudSyncTiming,
        error: &CoreError,
    ) -> Option<(u32, Duration)> {
        let hint = error.cloud_sync_retry_after();
        if let Some(delay) = hint {
            self.defer(now, delay);
        }
        if !is_retryable_auto_error(error) || self.retry_attempt >= timing.max_auto_retries {
            self.retry_attempt = 0;
            self.probe_at = Some(now + BACKGROUND_RECEIVE_INTERVAL);
            return None;
        }
        self.retry_attempt += 1;
        let delay = timing.retry_delay(self.retry_attempt);
        self.pending = Some((now + delay, work));
        Some((self.retry_attempt, delay.max(hint.unwrap_or_default())))
    }
}

#[derive(Clone)]
pub(super) struct CloudSyncTiming {
    pub(super) debounce: Duration,
    pub(super) retry_base: Duration,
    pub(super) retry_max: Duration,
    pub(super) max_auto_retries: u32,
}

impl Default for CloudSyncTiming {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(700),
            retry_base: Duration::from_secs(2),
            retry_max: Duration::from_secs(8),
            max_auto_retries: DEFAULT_MAX_AUTO_RETRIES,
        }
    }
}

impl CloudSyncTiming {
    pub(super) fn retry_delay(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(4);
        self.retry_base
            .saturating_mul(1u32 << shift)
            .min(self.retry_max)
    }
}

pub(super) fn is_retryable_auto_error(error: &CoreError) -> bool {
    if error.cloud_sync_auth_failed() {
        return false;
    }
    match error {
        CoreError::Io(_) | CoreError::Locked(_) => {
            let text = error.to_string();
            !(text.contains("401")
                || text.contains("403")
                || text.contains("认证")
                || text.contains("凭据")
                || text.contains("非法"))
        }
        CoreError::Unsupported(_)
        | CoreError::Corrupt(_)
        | CoreError::NotFound(_)
        | CoreError::Canceled => false,
    }
}
