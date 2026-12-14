//! 方案 A：插件自动配对请求状态（一次性请求 ID、60 秒 TTL 与防抖限流）。
//!
//! 状态机只有一条待处理槽位：同一时间最多展示一条请求，旧请求过期或被处理后
//! 才能创建下一条；同一 `request_id` 重试是幂等的（不重复通知桌面端）。
//! 令牌只在桌面端「允许」后签发，并立即落入既有 `TokenStore`。

use std::time::{Duration, Instant};

/// 自动配对请求默认有效期（60 秒）。
pub const DEFAULT_PAIR_REQUEST_TTL: Duration = Duration::from_secs(60);
/// 连续创建不同自动配对请求之间的最小间隔（防抖 / 限流）。
pub const PAIR_REQUEST_COOLDOWN: Duration = Duration::from_millis(1500);

/// 自动配对请求快照：桌面端顶部确认条与扩展轮询共用同一结构。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairRequestInfo {
    /// 扩展生成的一次性随机请求 ID。
    pub request_id: String,
    /// 规范化浏览器标识（chrome / edge / firefox / safari / ...）。
    pub browser: String,
    /// 扩展版本（旧扩展或非扩展客户端可能不带）。
    pub extension_version: Option<String>,
    /// 距离过期还剩多久。
    pub expires_in: Duration,
}

/// 自动配对请求事件接收端：桥创建新请求时回调，桌面端据此弹出确认条。
pub trait PairRequestSink: Send + Sync {
    /// 新请求创建成功（幂等重试与并发被拒请求不会触发）。
    fn on_pair_request(&self, request: &PairRequestInfo);
}

impl<F> PairRequestSink for F
where
    F: Fn(&PairRequestInfo) + Send + Sync,
{
    fn on_pair_request(&self, request: &PairRequestInfo) {
        self(request);
    }
}

/// 创建请求的结果（供 HTTP 层区分首次创建与幂等重试）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairRequestCreate {
    Created,
    Existing,
}

/// 自动配对请求状态机的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PairRequestError {
    NotFound,
    Expired,
    InvalidState,
    Pending,
    RateLimited,
}

impl std::fmt::Display for PairRequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::NotFound => "找不到这条配对请求",
            Self::Expired => "配对请求已超时",
            Self::InvalidState => "配对请求已经被处理",
            Self::Pending => "已有一条待确认的配对请求",
            Self::RateLimited => "配对请求过于频繁，请稍后再试",
        };
        f.write_str(text)
    }
}

/// 轮询结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PairRequestPoll {
    Pending,
    Approved(String),
    Rejected,
    Expired,
    NotFound,
}

enum RequestStatus {
    Pending,
    Approved { token: String },
    Rejected,
}

struct CurrentRequest {
    request_id: String,
    browser: String,
    extension_version: Option<String>,
    status: RequestStatus,
    expires_at: Instant,
}

/// 单槽位自动配对请求状态。
pub(crate) struct PairRequestState {
    ttl: Duration,
    cooldown: Duration,
    current: Option<CurrentRequest>,
    last_created: Option<Instant>,
}

impl PairRequestState {
    pub(crate) fn new(ttl: Duration, cooldown: Duration) -> Self {
        Self {
            ttl,
            cooldown,
            current: None,
            last_created: None,
        }
    }

    /// 丢弃已过期记录（终态记录保留到 TTL 结束，供扩展轮询取回结果）。
    fn clear_if_expired(&mut self, now: Instant) {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.expires_at <= now)
        {
            self.current = None;
        }
    }

    pub(crate) fn create(
        &mut self,
        request_id: &str,
        browser: &str,
        extension_version: Option<String>,
    ) -> Result<(PairRequestCreate, PairRequestInfo), PairRequestError> {
        let now = Instant::now();
        self.clear_if_expired(now);
        if let Some(current) = &self.current {
            if current.request_id == request_id {
                return Ok((
                    PairRequestCreate::Existing,
                    self.info_from(current, now),
                ));
            }
            if matches!(current.status, RequestStatus::Pending) {
                return Err(PairRequestError::Pending);
            }
        }
        if let Some(last) = self.last_created {
            if now.saturating_duration_since(last) < self.cooldown {
                return Err(PairRequestError::RateLimited);
            }
        }
        let current = CurrentRequest {
            request_id: request_id.to_string(),
            browser: browser.to_string(),
            extension_version,
            status: RequestStatus::Pending,
            expires_at: now + self.ttl,
        };
        let info = self.info_from(&current, now);
        self.current = Some(current);
        self.last_created = Some(now);
        Ok((PairRequestCreate::Created, info))
    }

    pub(crate) fn poll(&self, request_id: &str) -> PairRequestPoll {
        let Some(current) = &self.current else {
            return PairRequestPoll::NotFound;
        };
        if current.request_id != request_id {
            return PairRequestPoll::NotFound;
        }
        if current.expires_at <= Instant::now() {
            return PairRequestPoll::Expired;
        }
        match &current.status {
            RequestStatus::Pending => PairRequestPoll::Pending,
            RequestStatus::Approved { token } => PairRequestPoll::Approved(token.clone()),
            RequestStatus::Rejected => PairRequestPoll::Rejected,
        }
    }

    /// 批准前检查：请求存在、未过期且仍处于待确认。
    pub(crate) fn check_pending(&self, request_id: &str) -> Result<(), PairRequestError> {
        let now = Instant::now();
        let Some(current) = self.current.as_ref() else {
            return Err(PairRequestError::NotFound);
        };
        if current.request_id != request_id {
            return Err(PairRequestError::NotFound);
        }
        if current.expires_at <= now {
            return Err(PairRequestError::Expired);
        }
        if !matches!(current.status, RequestStatus::Pending) {
            return Err(PairRequestError::InvalidState);
        }
        Ok(())
    }

    /// 只有处于待确认且未过期的请求可以批准；返回浏览器与扩展版本用于记录。
    pub(crate) fn approve(
        &mut self,
        request_id: &str,
        token: String,
    ) -> Result<(String, Option<String>), PairRequestError> {
        let now = Instant::now();
        let Some(current) = self.current.as_mut() else {
            return Err(PairRequestError::NotFound);
        };
        if current.request_id != request_id {
            return Err(PairRequestError::NotFound);
        }
        if current.expires_at <= now {
            return Err(PairRequestError::Expired);
        }
        if !matches!(current.status, RequestStatus::Pending) {
            return Err(PairRequestError::InvalidState);
        }
        current.status = RequestStatus::Approved { token };
        Ok((current.browser.clone(), current.extension_version.clone()))
    }

    pub(crate) fn reject(&mut self, request_id: &str) -> Result<(), PairRequestError> {
        let now = Instant::now();
        let Some(current) = self.current.as_mut() else {
            return Err(PairRequestError::NotFound);
        };
        if current.request_id != request_id {
            return Err(PairRequestError::NotFound);
        }
        if current.expires_at <= now {
            return Err(PairRequestError::Expired);
        }
        if !matches!(current.status, RequestStatus::Pending) {
            return Err(PairRequestError::InvalidState);
        }
        current.status = RequestStatus::Rejected;
        Ok(())
    }

    /// 当前待确认请求的快照；终态或过期返回 `None`。
    pub(crate) fn pending_info(&self) -> Option<PairRequestInfo> {
        let now = Instant::now();
        let current = self.current.as_ref()?;
        if !matches!(current.status, RequestStatus::Pending) || current.expires_at <= now {
            return None;
        }
        Some(self.info_from(current, now))
    }

    fn info_from(&self, current: &CurrentRequest, now: Instant) -> PairRequestInfo {
        PairRequestInfo {
            request_id: current.request_id.clone(),
            browser: current.browser.clone(),
            extension_version: current.extension_version.clone(),
            expires_in: current.expires_at.saturating_duration_since(now),
        }
    }
}
