//! 视频捕获与登录态会话的桥侧协议（M1：只做收发与校验，下载队列由 video-core 接管）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 视频捕获请求体上限：16KB。载荷只含元数据，绝不包含视频字节；
/// 与五组共享载荷限额（`scripts/payload_limits.py`）相互独立，不是既有限额的镜像。
pub const MAX_VIDEO_BYTES: usize = 16 * 1024;
/// 单个 URL 字段上限。
const MAX_URL_CHARS: usize = 2048;
/// 标题上限（UTF-8 字节）。
const MAX_TITLE_BYTES: usize = 1024;
/// 时间戳字段上限。
const MAX_TIMESTAMP_CHARS: usize = 64;
/// 一次性 Cookie header 上限：小红书登录态通常只有几百字节。
const MAX_COOKIE_HEADER_BYTES: usize = 8 * 1024;

/// 视频来源平台。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoPlatform {
    /// X（x.com / twitter.com）。
    X,
    /// 微博。
    Weibo,
    /// 小红书。
    Xiaohongshu,
    /// 其余普通网页。
    Generic,
}

/// 桥侧校验通过的视频捕获请求（只含元数据）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoCaptureRequest {
    /// 视频所在页面地址（http/https）。
    pub page_url: String,
    /// 页面里读到的视频直链；blob:/data: 由扩展丢弃后为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    /// 页面标题。
    pub title: String,
    /// 封面地址（http/https）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    /// 来源平台。
    pub platform: VideoPlatform,
    /// 剪藏时刻（ISO-8601，由扩展生成）。
    pub captured_at: String,
}

/// 桌面端视频队列的受理结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSubmitOutcome {
    /// 队列返回的任务 ID，经 `202` 回给扩展。
    pub job_id: String,
    /// 桌面端判定该平台下载需要登录态时给出平台名（如 `"xiaohongshu"`），
    /// 扩展据此转交一次性会话；不需要时为 `None`。
    pub need_session: Option<String>,
}

/// 视频捕获请求的消费者。真实下载队列由 video-core 通过 `with_video_sink` 注入；
/// 未注入时使用内置回执桩，保证 M1 的桥侧 `202 {job_id}` 语义可用。
pub trait VideoCaptureSink: Send + Sync {
    /// 受理请求并返回任务 ID；错误只用于日志，不回显给扩展。
    fn submit(&self, request: VideoCaptureRequest) -> Result<VideoSubmitOutcome, String>;
}

/// 一次性转交的登录态。只在内存里停留：`take` 之后即空，桥不落盘、不回显。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSessionCookies {
    /// 平台名；当前只有 `"xiaohongshu"`。
    pub platform: String,
    /// 组装好的 Cookie header（`name=value; name=value`），绝不打印。
    pub cookie_header: String,
    /// 建议使用的截止时间（ISO-8601，由扩展给出）。
    pub expires_at: String,
}

/// 一次性会话槽：写入覆盖旧值，取走即清空。
#[derive(Default)]
pub(crate) struct VideoSessionSlot {
    inner: Mutex<Option<VideoSessionCookies>>,
}

impl VideoSessionSlot {
    /// 覆盖写入；旧值直接丢弃。
    pub(crate) fn store(&self, cookies: VideoSessionCookies) {
        *self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(cookies);
    }

    /// 取走会话；第二次调用返回 `None`（一次性）。
    pub(crate) fn take(&self) -> Option<VideoSessionCookies> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    /// 只探测是否已有会话（不取走）；供界面显示「登录态已就绪」。
    pub(crate) fn has(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }
}

/// M1 回执桩：只生成任务 ID，不保留请求本体。
///
/// video-core 合入后由 app 注入真实队列（`BridgeConfig::with_video_sink`）替换本桩。
/// 小红书视频的下载需要登录态，回执照实给出 `need_session`，让会话转交通道可被验证。
pub(crate) struct ReceiptVideoSink {
    counter: AtomicU64,
}

impl ReceiptVideoSink {
    pub(crate) fn new() -> Self {
        Self {
            counter: AtomicU64::new(0),
        }
    }
}

impl VideoCaptureSink for ReceiptVideoSink {
    fn submit(&self, request: VideoCaptureRequest) -> Result<VideoSubmitOutcome, String> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        Ok(VideoSubmitOutcome {
            job_id: format!("vjob-{millis}-{seq}"),
            need_session: (request.platform == VideoPlatform::Xiaohongshu)
                .then(|| fullfold_core::sites::VIDEO_SESSION_PLATFORM.to_string()),
        })
    }
}

/// 视频端点校验错误；映射见 `http.rs`。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VideoWireError {
    BadRequest(&'static str),
    TooLarge,
}

/// 解析并校验 `POST /v1/capture/video` 的请求体。
pub(crate) fn parse_video_capture(bytes: &[u8]) -> Result<VideoCaptureRequest, VideoWireError> {
    if bytes.len() > MAX_VIDEO_BYTES {
        return Err(VideoWireError::TooLarge);
    }
    let mut body: VideoCaptureRequest =
        serde_json::from_slice(bytes).map_err(|_| VideoWireError::BadRequest("bad_request"))?;
    validate_url("bad_page_url", &body.page_url)?;
    body.media_url = normalize_optional_url("bad_media_url", body.media_url)?;
    body.poster = normalize_optional_url("bad_poster_url", body.poster)?;
    if body.title.len() > MAX_TITLE_BYTES {
        return Err(VideoWireError::BadRequest("bad_title"));
    }
    body.captured_at = normalize_timestamp("bad_captured_at", body.captured_at)?;
    Ok(body)
}

/// 解析并校验 `POST /v1/video/session-cookies` 的请求体。
pub(crate) fn parse_video_session(bytes: &[u8]) -> Result<VideoSessionCookies, VideoWireError> {
    if bytes.len() > MAX_VIDEO_BYTES {
        return Err(VideoWireError::TooLarge);
    }
    #[derive(Deserialize)]
    struct SessionBody {
        platform: String,
        cookie_header: String,
        expires_at: String,
    }
    let body: SessionBody =
        serde_json::from_slice(bytes).map_err(|_| VideoWireError::BadRequest("bad_request"))?;
    // 只有小红书需要登录态；其它平台一律拒绝，避免通道被当成通用 Cookie 转发器。
    if !fullfold_core::sites::video_platform_needs_session(&body.platform) {
        return Err(VideoWireError::BadRequest("unsupported_platform"));
    }
    if body.cookie_header.is_empty() {
        return Err(VideoWireError::BadRequest("missing_cookie_header"));
    }
    if body.cookie_header.len() > MAX_COOKIE_HEADER_BYTES {
        return Err(VideoWireError::BadRequest("cookie_header_too_large"));
    }
    if body
        .cookie_header
        .chars()
        .any(|ch| ch == '\r' || ch == '\n' || ch == '\0' || (ch.is_control() && ch != '\t'))
    {
        // header 注入防线：Cookie header 里不允许任何换行与控制字符。
        return Err(VideoWireError::BadRequest("bad_cookie_header"));
    }
    let expires_at = normalize_timestamp("bad_expires_at", body.expires_at)?;
    Ok(VideoSessionCookies {
        platform: body.platform,
        cookie_header: body.cookie_header,
        expires_at,
    })
}

fn validate_url(error: &'static str, value: &str) -> Result<(), VideoWireError> {
    if !is_http_url(value) || value.chars().count() > MAX_URL_CHARS {
        return Err(VideoWireError::BadRequest(error));
    }
    Ok(())
}

fn normalize_optional_url(
    error: &'static str,
    value: Option<String>,
) -> Result<Option<String>, VideoWireError> {
    match value.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(url) => {
            validate_url(error, url)?;
            Ok(Some(url.to_string()))
        }
    }
}

fn normalize_timestamp(error: &'static str, value: String) -> Result<String, VideoWireError> {
    let value = value.trim().to_string();
    if value.is_empty()
        || value.chars().count() > MAX_TIMESTAMP_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(VideoWireError::BadRequest(error));
    }
    Ok(value)
}

/// 只接受 http/https；blob:、data: 等页面内地址一律拒绝。
fn is_http_url(value: &str) -> bool {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture_json(extra: serde_json::Value) -> Vec<u8> {
        let mut body = serde_json::json!({
            "page_url": "https://x.com/example/status/1",
            "title": "示例视频",
            "platform": "x",
            "captured_at": "2026-12-12T20:00:00.000Z",
        });
        if let (Some(base), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                base.insert(key.clone(), value.clone());
            }
        }
        serde_json::to_vec(&body).unwrap()
    }

    #[test]
    fn accepts_minimal_video_metadata() {
        let request = parse_video_capture(&capture_json(serde_json::json!({}))).unwrap();
        assert_eq!(request.platform, VideoPlatform::X);
        assert_eq!(request.media_url, None);
        assert_eq!(request.poster, None);
    }

    #[test]
    fn rejects_blob_and_data_media_urls() {
        for media in ["blob:https://x.com/123", "data:video/mp4;base64,AAAA"] {
            let bytes = capture_json(serde_json::json!({"media_url": media}));
            assert_eq!(
                parse_video_capture(&bytes),
                Err(VideoWireError::BadRequest("bad_media_url")),
                "必须是 http(s) 直链：{media}"
            );
        }
        let bytes = capture_json(serde_json::json!({"poster": "blob:https://x.com/p"}));
        assert_eq!(
            parse_video_capture(&bytes),
            Err(VideoWireError::BadRequest("bad_poster_url"))
        );
    }

    #[test]
    fn empty_optional_urls_normalize_to_none() {
        let bytes = capture_json(serde_json::json!({"media_url": " ", "poster": ""}));
        let request = parse_video_capture(&bytes).unwrap();
        assert_eq!(request.media_url, None);
        assert_eq!(request.poster, None);
    }

    #[test]
    fn rejects_oversized_and_malformed_bodies() {
        let mut huge = capture_json(serde_json::json!({}));
        huge.extend(vec![b' '; MAX_VIDEO_BYTES]);
        assert_eq!(parse_video_capture(&huge), Err(VideoWireError::TooLarge));
        assert_eq!(
            parse_video_capture(b"{not json"),
            Err(VideoWireError::BadRequest("bad_request"))
        );
        let bytes = capture_json(serde_json::json!({"platform": "tiktok"}));
        assert_eq!(
            parse_video_capture(&bytes),
            Err(VideoWireError::BadRequest("bad_request"))
        );
    }

    #[test]
    fn session_body_disallows_header_injection_and_other_platforms() {
        let base = serde_json::json!({
            "platform": "xiaohongshu",
            "cookie_header": "a=1; b=2",
            "expires_at": "2026-12-12T20:10:00.000Z",
        });
        let bytes = serde_json::to_vec(&base).unwrap();
        let session = parse_video_session(&bytes).unwrap();
        assert_eq!(session.platform, "xiaohongshu");

        let mut injected = base.clone();
        injected["cookie_header"] = serde_json::json!("a=1\r\nSet-Cookie: evil=1");
        assert_eq!(
            parse_video_session(&serde_json::to_vec(&injected).unwrap()),
            Err(VideoWireError::BadRequest("bad_cookie_header"))
        );

        let mut other = base.clone();
        other["platform"] = serde_json::json!("weibo");
        assert_eq!(
            parse_video_session(&serde_json::to_vec(&other).unwrap()),
            Err(VideoWireError::BadRequest("unsupported_platform"))
        );

        let mut empty = base.clone();
        empty["cookie_header"] = serde_json::json!("");
        assert_eq!(
            parse_video_session(&serde_json::to_vec(&empty).unwrap()),
            Err(VideoWireError::BadRequest("missing_cookie_header"))
        );
    }

    #[test]
    fn session_slot_is_one_shot() {
        let slot = VideoSessionSlot::default();
        slot.store(VideoSessionCookies {
            platform: "xiaohongshu".to_string(),
            cookie_header: "a=1".to_string(),
            expires_at: "2026-12-12T20:10:00.000Z".to_string(),
        });
        assert!(slot.take().is_some());
        assert_eq!(slot.take(), None, "一次性会话取走后必须清空");
    }
}
