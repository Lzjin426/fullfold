//! 云同步后台计时/重试判定纯函数（与队列线程主体分离，保持单文件体量红线）。

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use fullfold_core::{CloudSyncProgress, CloudSyncPushPhase, CloudSyncTarget, CoreError};

use super::cloud_sync_ops::ManualRun;
use crate::state::cloud_credentials::CredentialService;

pub(super) const DEFAULT_MAX_AUTO_RETRIES: u32 = 3;
pub(super) const BACKGROUND_RECEIVE_INTERVAL: Duration = Duration::from_secs(120);
const MAX_FIRST_STAGGER_MS: u64 = 8_000;

/// 保留阶段切换和首末计数，合并快速连续的中间通知以免撑大 UI 消息队列。
#[derive(Default)]
pub(super) struct ProgressThrottle(Option<Instant>);

impl ProgressThrottle {
    pub(super) fn should_send(&mut self, progress: CloudSyncProgress, now: Instant) -> bool {
        let intermediate = match progress {
            CloudSyncProgress::Pushing(push) => match push.phase {
                CloudSyncPushPhase::Attachments => {
                    push.attachments_ready > 0 && push.attachments_ready < push.attachments_total
                }
                CloudSyncPushPhase::PublishingCatalog(Some(catalog)) => {
                    catalog.written > 0 && catalog.written < catalog.total
                }
                _ => false,
            },
            _ => false,
        };
        if intermediate && self.0.is_some_and(|last| {
            now.saturating_duration_since(last) < Duration::from_millis(120)
        }) {
            return false;
        }
        self.0 = Some(now);
        true
    }
}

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
    auto_service: Option<String>,
    retry_floors: HashMap<String, (Instant, Duration)>,
    deferred_manual: Option<(String, ManualRun)>,
}

impl AutoSchedule {
    pub(super) fn bind(&mut self, session: Option<(u64, &str, &CloudSyncTarget)>, now: Instant) {
        let epoch = session.map(|(epoch, _, _)| epoch);
        if self.epoch == epoch {
            return;
        }
        self.epoch = epoch;
        self.pending = None;
        self.retry_attempt = 0;
        self.probe_at = None;
        self.auto_service = None;
        if let Some((_, stamp, target)) = session {
            let mut hasher = DefaultHasher::new();
            stamp.hash(&mut hasher);
            let stagger = Duration::from_millis(hasher.finish() % MAX_FIRST_STAGGER_MS);
            self.probe_at = Some(now + (BACKGROUND_RECEIVE_INTERVAL - stagger));
            self.auto_service = Some(service_key(target));
        }
    }

    pub(super) fn discard_stale_manual(&mut self, stamp: &str, epoch: u64) {
        if self
            .deferred_manual
            .as_ref()
            .is_some_and(|(_, run)| !run.matches(stamp, epoch))
        {
            self.deferred_manual = None;
        }
    }

    pub(super) fn defer_manual(&mut self, run: ManualRun) {
        self.deferred_manual = Some((service_key(&run.target), run));
    }

    pub(super) fn take_due_manual(&mut self, now: Instant) -> Option<ManualRun> {
        let (service, _) = self.deferred_manual.as_ref()?;
        if !self.wait_for_service(service, now).is_zero() {
            return None;
        }
        self.deferred_manual.take().map(|(_, run)| run)
    }

    pub(super) fn request_sync(&mut self, at: Instant) {
        self.pending = Some(match self.pending {
            Some((deadline, _)) => (deadline, AutoWork::Sync),
            None => (at, AutoWork::Sync),
        });
    }

    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.auto_wait(now)
            .into_iter()
            .chain(
                self.deferred_manual
                    .as_ref()
                    .map(|(service, _)| self.wait_for_service(service, now)),
            )
            .min()
    }

    fn auto_wait(&self, now: Instant) -> Option<Duration> {
        let deadline = self.pending.map(|(at, _)| at).or(self.probe_at)?;
        let service = self.auto_service.as_deref()?;
        Some(
            deadline
                .saturating_duration_since(now)
                .max(self.wait_for_service(service, now)),
        )
    }

    pub(super) fn take_due(&mut self, now: Instant) -> Option<(u64, AutoWork)> {
        if self.auto_wait(now)? != Duration::ZERO {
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

    pub(super) fn manual_started(&mut self, target: &CloudSyncTarget, now: Instant) {
        let service = service_key(target);
        if self
            .deferred_manual
            .as_ref()
            .is_some_and(|(queued, _)| *queued == service)
        {
            self.deferred_manual = None;
        }
        if self.auto_service.as_deref() == Some(service.as_str()) {
            self.pending = None;
            self.retry_attempt = 0;
            self.cover_probe(now);
        }
    }

    pub(super) fn succeeded(&mut self) {
        self.retry_attempt = 0;
    }

    pub(super) fn retry_wait(&self, target: &CloudSyncTarget, now: Instant) -> Duration {
        self.wait_for_service(&service_key(target), now)
    }

    fn wait_for_service(&self, service: &str, now: Instant) -> Duration {
        self.retry_floors
            .get(service)
            .map_or(Duration::ZERO, |limit| remaining(*limit, now))
    }

    pub(super) fn record_retry_after(
        &mut self,
        target: &CloudSyncTarget,
        now: Instant,
        error: &CoreError,
    ) {
        let Some(delay) = error.cloud_sync_retry_after() else {
            return;
        };
        self.record_service_floor(target, now, delay);
    }

    /// 记录某服务目标的限流/等待截止时间（跨重启由 prefs 恢复）。
    pub(super) fn record_service_floor(
        &mut self,
        target: &CloudSyncTarget,
        now: Instant,
        delay: Duration,
    ) {
        self.retry_floors
            .retain(|_, limit| !remaining(*limit, now).is_zero());
        let service = service_key(target);
        let delay = delay.max(self.wait_for_service(&service, now));
        if !delay.is_zero() {
            self.retry_floors.insert(service, (now, delay));
        }
    }

    pub(super) fn failed(
        &mut self,
        work: AutoWork,
        now: Instant,
        timing: &CloudSyncTiming,
        error: &CoreError,
    ) -> Option<(u32, Duration)> {
        if !is_retryable_auto_error(error) || self.retry_attempt >= timing.max_auto_retries {
            self.retry_attempt = 0;
            self.probe_at = Some(now + BACKGROUND_RECEIVE_INTERVAL);
            return None;
        }
        self.retry_attempt += 1;
        let delay = timing.retry_delay(self.retry_attempt);
        self.pending = Some((now + delay, work));
        let wait = self
            .auto_service
            .as_deref()
            .map_or(Duration::ZERO, |service| {
                self.wait_for_service(service, now)
            });
        Some((self.retry_attempt, delay.max(wait)))
    }
}

fn service_key(target: &CloudSyncTarget) -> String {
    CredentialService::from_target(target).canonical()
}

fn remaining((started, delay): (Instant, Duration), now: Instant) -> Duration {
    delay.saturating_sub(now.saturating_duration_since(started))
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

/// 统一的错误分类入口：核心分类之外的隔离/超限文案补充归为 Blocked。
pub(super) fn classify_sync_error(error: &CoreError) -> fullfold_core::CloudSyncErrorKind {
    let kind = fullfold_core::classify_cloud_sync_error(error);
    if kind == fullfold_core::CloudSyncErrorKind::Unknown {
        let text = error.to_string();
        if text.contains("隔离")
            || text.contains("超限")
            || text.contains("超预算")
            || text.contains("超出")
            || text.contains("超过")
        {
            return fullfold_core::CloudSyncErrorKind::Blocked;
        }
    }
    kind
}

pub(super) fn is_retryable_auto_error(error: &CoreError) -> bool {
    if error.cloud_sync_auth_failed() {
        return false;
    }
    let kind = fullfold_core::classify_cloud_sync_error(error);
    if kind == fullfold_core::CloudSyncErrorKind::NeedsAuth
        || kind == fullfold_core::CloudSyncErrorKind::PermissionDenied
    {
        return false;
    }
    match error {
        CoreError::Io(io) => {
            io.kind() != std::io::ErrorKind::PermissionDenied
                && !error.to_string().contains("非法")
        }
        CoreError::Locked(_) => true,
        CoreError::Unsupported(message) => {
            kind == fullfold_core::CloudSyncErrorKind::Blocked
                || message.contains("隔离")
                || message.contains("超")
        }
        CoreError::Corrupt(_) | CoreError::NotFound(_) | CoreError::Canceled => false,
    }
}
