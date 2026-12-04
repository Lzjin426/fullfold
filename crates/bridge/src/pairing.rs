//! 配对码状态：5 分钟有效、一次性，并带进程内防爆破锁定。

use std::time::{Duration, Instant};

const MAX_PAIR_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairCheck {
    Ok,
    BadCode,
    Locked,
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
    failed_attempts: u32,
    locked_until: Option<Instant>,
    lockout: Duration,
}

impl PairState {
    pub(crate) fn new(code: &str, ttl: Duration, lockout: Duration) -> Self {
        Self {
            code: code.to_string(),
            expires_at: Instant::now() + ttl,
            used: false,
            failed_attempts: 0,
            locked_until: None,
            lockout,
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

    /// 校验配对码。锁定期内不再计数；错误尝试累计到 5 次后锁 60 秒。
    pub(crate) fn check(&mut self, code: &str) -> PairCheck {
        if self.is_locked() {
            return PairCheck::Locked;
        }
        let now = Instant::now();
        if !self.used && now < self.expires_at && self.code == code {
            self.failed_attempts = 0;
            self.locked_until = None;
            return PairCheck::Ok;
        }
        self.failed_attempts += 1;
        if self.failed_attempts >= MAX_PAIR_ATTEMPTS {
            self.failed_attempts = 0;
            self.locked_until = Some(now + self.lockout);
        }
        PairCheck::BadCode
    }

    pub(crate) fn mark_used(&mut self) {
        self.used = true;
    }

    fn is_locked(&mut self) -> bool {
        match self.locked_until {
            Some(until) if Instant::now() < until => true,
            Some(_) => {
                self.locked_until = None;
                self.failed_attempts = 0;
                false
            }
            None => false,
        }
    }
}
