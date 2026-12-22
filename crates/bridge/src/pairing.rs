//! 配对码状态：5 分钟有效、一次性。

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairCheck {
    Ok,
    BadCode,
}

/// 当前配对码及剩余有效期。
#[derive(Debug, Clone)]
pub struct PairCodeState {
    /// 6 位数字码。
    pub code: String,
    /// 剩余有效期；已过期或已使用时为 0。
    pub expires_in: Duration,
    /// 是否已被成功配对使用。
    pub used: bool,
}

pub(crate) struct PairState {
    code: String,
    expires_at: Instant,
    used: bool,
}

impl PairState {
    pub(crate) fn new(code: &str, ttl: Duration) -> Self {
        Self {
            code: code.to_string(),
            expires_at: Instant::now() + ttl,
            used: false,
        }
    }

    pub(crate) fn snapshot(&self) -> PairCodeState {
        let remaining = self.expires_at.saturating_duration_since(Instant::now());
        PairCodeState {
            code: self.code.clone(),
            expires_in: if self.used { Duration::ZERO } else { remaining },
            used: self.used,
        }
    }

    /// 校验配对码：有效期内且未使用过才算通过，错误尝试不计数、不锁定。
    pub(crate) fn check(&mut self, code: &str) -> PairCheck {
        if !self.used && Instant::now() < self.expires_at && self.code == code {
            return PairCheck::Ok;
        }
        PairCheck::BadCode
    }

    pub(crate) fn mark_used(&mut self) {
        self.used = true;
    }

    /// 配对码是否已过有效期（与是否使用过无关）。
    pub(crate) fn is_expired(&self) -> bool {
        Instant::now() >= self.expires_at
    }

    /// 立即令当前配对码过期（测试用，避免依赖真实时间与 sleep）。
    pub(crate) fn expire_now(&mut self) {
        self.expires_at = Instant::now();
    }

    /// 清除「已连接」残留状态，但保留当前配对码与有效期。
    pub(crate) fn reset_used(&mut self) {
        self.used = false;
    }
}
