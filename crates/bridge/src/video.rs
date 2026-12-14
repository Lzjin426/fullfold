//! 视频捕获与登录态会话的桥侧协议（M1：只做收发与校验，下载队列由 video-core 接管）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    /// 哔哩哔哩（bilibili.com / b23.tv）。
    Bilibili,
    /// 其余普通网页。
    Generic,
}

impl VideoPlatform {
    /// 与 `fullfold_core::sites` 平台标识一致的字符串。
    pub fn tag(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Weibo => "weibo",
            Self::Xiaohongshu => "xiaohongshu",
            Self::Bilibili => "bilibili",
            Self::Generic => "generic",
        }
    }

    /// 该平台下载前是否需要一次性登录态。
    pub fn needs_session(self) -> bool {
        fullfold_core::sites::video_platform_needs_session(self.tag())
    }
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
    /// 剪藏时顺手归入的文件夹 ID（扩展弹窗选择）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// 剪藏时顺手打上的标签。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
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

/// 转交的登录状态只保存在内存：按平台暂存 30 分钟（可重试复用），
/// 过期、下载用完或进程退出即清空，桥不落盘、不回显。
#[derive(Clone, PartialEq, Eq)]
pub struct VideoSessionCookies {
    /// 平台名（`x` / `weibo` / `xiaohongshu` / `bilibili`）。
    pub platform: String,
    /// 组装好的 Cookie header（`name=value; name=value`），绝不打印。
    pub cookie_header: String,
    /// 建议使用的截止时间（ISO-8601，由扩展给出）。
    pub expires_at: String,
}

impl std::fmt::Debug for VideoSessionCookies {
    /// 手写 Debug：cookie_header 一律脱敏，避免日志 / panic 信息泄露登录态。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoSessionCookies")
            .field("platform", &self.platform)
            .field("cookie_header", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// 会话槽默认 TTL：扩展生成会话时给的也是 30 分钟。
pub(crate) const SESSION_TTL_SECONDS: u64 = 30 * 60;
pub(crate) const SESSION_TTL: Duration = Duration::from_secs(SESSION_TTL_SECONDS);

struct StoredSession {
    cookies: VideoSessionCookies,
    stored_at: Instant,
}

/// 按平台存储的会话槽：同平台再次转交覆盖旧值；读取不消费，TTL 内可重试复用。
pub(crate) struct VideoSessionSlot {
    ttl: Duration,
    inner: Arc<Mutex<HashMap<String, StoredSession>>>,
    reaper_running: Arc<AtomicBool>,
}

impl Default for VideoSessionSlot {
    fn default() -> Self {
        Self::with_ttl(SESSION_TTL)
    }
}

impl VideoSessionSlot {
    pub(crate) fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            inner: Arc::new(Mutex::new(HashMap::new())),
            reaper_running: Arc::new(AtomicBool::new(false)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, StoredSession>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 覆盖写入同平台会话；旧值直接丢弃。过期的其它平台顺手清理。
    pub(crate) fn store(&self, cookies: VideoSessionCookies) {
        let mut guard = self.lock();
        guard.retain(|_, session| session.stored_at.elapsed() < self.ttl);
        guard.insert(
            cookies.platform.clone(),
            StoredSession {
                cookies,
                stored_at: Instant::now(),
            },
        );
        if !self.reaper_running.swap(true, Ordering::AcqRel) {
            let inner = Arc::clone(&self.inner);
            let running = Arc::clone(&self.reaper_running);
            let ttl = self.ttl;
            if std::thread::Builder::new().name("video-session-expiry".into()).spawn(move || {
                loop {
                    let delay = {
                        let mut sessions = inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        sessions.retain(|_, session| session.stored_at.elapsed() < ttl);
                        match sessions.values().map(|session| ttl.saturating_sub(session.stored_at.elapsed())).min() {
                            Some(delay) => delay,
                            None => { running.store(false, Ordering::Release); return; }
                        }
                    };
                    std::thread::sleep(delay);
                }
            }).is_err() {
                self.reaper_running.store(false, Ordering::Release);
            }
        }
    }

    /// 取指定平台未过期的会话（克隆，不消费，便于下载失败后重试）；过期即清空。
    pub(crate) fn get(&self, platform: &str) -> Option<VideoSessionCookies> {
        let mut guard = self.lock();
        let expired = guard
            .get(platform)
            .is_some_and(|session| session.stored_at.elapsed() >= self.ttl);
        if expired {
            guard.remove(platform);
            return None;
        }
        guard.get(platform).map(|session| session.cookies.clone())
    }

    /// 用户主动清空时移除该平台会话。
    pub(crate) fn clear(&self, platform: &str) {
        self.lock().remove(platform);
    }

    /// 只探测指定平台是否有未过期会话；供界面显示「登录态已就绪」。
    pub(crate) fn has(&self, platform: &str) -> bool {
        self.get(platform).is_some()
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
            need_session: request
                .platform
                .needs_session()
                .then(|| request.platform.tag().to_string()),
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
    body.folders = normalize_meta_list(body.folders, 20, 128);
    body.tags = normalize_meta_list(body.tags, 50, 64);
    Ok(body)
}

/// 标签/文件夹列表：去空白、去空项、去重并加上限；超限项静默丢弃（不因脏数据拒绝整次剪藏）。
fn normalize_meta_list(items: Vec<String>, max_items: usize, max_chars: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let value = item.trim();
        if value.is_empty() || value.chars().count() > max_chars {
            continue;
        }
        if value.chars().any(char::is_control) {
            continue;
        }
        if !out.iter().any(|existing| existing == value) {
            out.push(value.to_string());
        }
        if out.len() >= max_items {
            break;
        }
    }
    out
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
    // 只允许已列出的视频平台，避免通道被当成通用 Cookie 转发器。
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

pub(crate) fn validate_url(error: &'static str, value: &str) -> Result<(), VideoWireError> {
    if !is_http_url(value) || value.chars().count() > MAX_URL_CHARS {
        return Err(VideoWireError::BadRequest(error));
    }
    Ok(())
}

pub(crate) fn normalize_optional_url(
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
        other["platform"] = serde_json::json!("tiktok");
        assert_eq!(
            parse_video_session(&serde_json::to_vec(&other).unwrap()),
            Err(VideoWireError::BadRequest("unsupported_platform"))
        );

        // X / 微博 / B 站允许会话转交（回归：曾只允许小红书）。
        for platform in ["x", "weibo", "bilibili"] {
            let mut allowed = base.clone();
            allowed["platform"] = serde_json::json!(platform);
            assert!(
                parse_video_session(&serde_json::to_vec(&allowed).unwrap()).is_ok(),
                "{platform} 必须允许"
            );
        }

        let mut empty = base.clone();
        empty["cookie_header"] = serde_json::json!("");
        assert_eq!(
            parse_video_session(&serde_json::to_vec(&empty).unwrap()),
            Err(VideoWireError::BadRequest("missing_cookie_header"))
        );
    }

    #[test]
    fn session_slot_is_per_platform_reusable_and_expires() {
        let slot = VideoSessionSlot::default();
        slot.store(VideoSessionCookies {
            platform: "xiaohongshu".to_string(),
            cookie_header: "a=1".to_string(),
            expires_at: "2026-12-12T20:10:00.000Z".to_string(),
        });
        slot.store(VideoSessionCookies {
            platform: "weibo".to_string(),
            cookie_header: "b=2".to_string(),
            expires_at: "2026-12-12T20:10:00.000Z".to_string(),
        });
        // 按平台隔离，读取不消费（30 分钟内可重试复用）。
        assert_eq!(slot.get("xiaohongshu").map(|s| s.cookie_header), Some("a=1".into()));
        assert_eq!(slot.get("xiaohongshu").map(|s| s.cookie_header), Some("a=1".into()));
        assert_eq!(slot.get("weibo").map(|s| s.cookie_header), Some("b=2".into()));
        assert!(slot.get("bilibili").is_none());
        slot.clear("xiaohongshu");
        assert!(!slot.has("xiaohongshu"));
        assert!(slot.has("weibo"));

        // TTL 到期自动清空：0 TTL 的槽第一次读就过期。
        let expired = VideoSessionSlot::with_ttl(Duration::ZERO);
        expired.store(VideoSessionCookies {
            platform: "x".to_string(),
            cookie_header: "c=3".to_string(),
            expires_at: "2026-12-12T20:10:00.000Z".to_string(),
        });
        assert!(!expired.has("x"), "过期会话必须自动清空");
        assert!(expired.get("x").is_none());
    }

    #[test]
    fn session_debug_redacts_cookie_header() {
        let cookies = VideoSessionCookies {
            platform: "x".into(),
            cookie_header: "auth_token=super-secret".into(),
            expires_at: "2026-12-14T12:00:00Z".into(),
        };
        let text = format!("{cookies:?}");
        assert!(!text.contains("super-secret"), "调试输出不得包含 Cookie：{text}");
        assert!(text.contains("[REDACTED]"));
        assert!(text.contains("x"), "平台与过期时间仍应可读：{text}");
    }

    #[test]
    fn expired_session_is_removed_without_another_request() {
        let slot = VideoSessionSlot::with_ttl(Duration::from_millis(20));
        slot.store(VideoSessionCookies {
            platform: "x".into(), cookie_header: "session=example".into(), expires_at: "2026-12-12T20:10:00Z".into(),
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while !slot.lock().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(slot.lock().is_empty());
    }
}
