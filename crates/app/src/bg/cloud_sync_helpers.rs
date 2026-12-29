//! 云同步后台计时/重试判定纯函数（与队列线程主体分离，保持单文件体量红线）。

use std::time::Duration;

use fullfold_core::CoreError;

pub(super) const DEFAULT_MAX_AUTO_RETRIES: u32 = 3;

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
