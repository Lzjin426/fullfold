//! 同步重试的指数退避策略（确定性抖动 + `Retry-After` 下界）。

use std::time::Duration;

use crate::sync::state::SyncError;

/// 指数退避策略；`next_delay` 确定性生成抖动，并尊重服务端 `Retry-After`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackoffPolicy {
    /// 首次重试的基础等待毫秒数。
    pub base_ms: u64,
    /// 单次等待上限毫秒数。
    pub max_ms: u64,
    /// 每次尝试的增长倍数。
    pub factor: f64,
    /// 抖动比例（0.2 表示 ±20%）。
    pub jitter_fraction: f64,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            base_ms: 2000,
            max_ms: 300_000,
            factor: 2.0,
            jitter_fraction: 0.2,
        }
    }
}

fn splitmix_unit(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    ((z >> 11) as f64) / ((1u64 << 53) as f64)
}

impl BackoffPolicy {
    /// 计算第 `attempt` 次重试（从 0 开始）的等待时长。
    ///
    /// 结果按 `base_ms * factor^attempt` 指数增长并封顶于 `max_ms`，再施加
    /// `±jitter_fraction` 的确定性抖动（由 `jitter_seed` 决定），且不低于
    /// 服务端 `Retry-After` 下界。
    pub fn next_delay(
        &self,
        attempt: u32,
        error: Option<&SyncError>,
        jitter_seed: u64,
    ) -> Duration {
        let cap = self.max_ms.max(1) as f64;
        let base = self.base_ms as f64;
        let factor = if self.factor.is_finite() && self.factor >= 1.0 {
            self.factor
        } else {
            1.0
        };
        let exponent = attempt.min(64) as i32;
        let grown = base * factor.powi(exponent);
        let capped = if grown.is_finite() { grown.min(cap) } else { cap };
        let fraction = if self.jitter_fraction.is_finite() {
            self.jitter_fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let unit = splitmix_unit(jitter_seed);
        let scale = (1.0 - fraction) + 2.0 * fraction * unit;
        let jittered = (capped * scale).clamp(0.0, cap);
        let mut delay = Duration::from_millis(jittered.round().max(0.0) as u64);
        if let Some(retry_after) = error.and_then(retry_after_of) {
            if retry_after > delay {
                delay = retry_after;
            }
        }
        delay
    }
}

fn retry_after_of(error: &SyncError) -> Option<Duration> {
    match error {
        SyncError::Remote(remote) => remote.retry_after(),
        _ => None,
    }
}
