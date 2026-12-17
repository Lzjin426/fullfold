//! 正文原位在线播放的受控直链校验与匿名分段中继。
//!
//! WebView 只访问本地自定义协议 `__media__`，绝不把远程地址直接交给 WebView：
//! - 只中继当前挂载视频的那一条直链，且每次请求/每一跳都重新校验公网 http(s)、无凭据；
//! - 宿主用既有统一匿名出口发请求，不带 Cookie/Authorization；
//! - 明确直连固定到已验证公网地址。受信 HTTP 代理负责 HTTPS 隧道的目标解析与出站；
//!   TLS 始终验证原站身份；
//! - 挂载失效（暂停/卸载/切文章/遮挡/重挂载）立即中止在飞读取且丢弃响应；
//! - 仅按 Range 分段读取，单次响应与并发均有上限，绝不整段读入内存；
//! - 远程 URL 不进入日志、不进入播放页 HTML。

use fullfold_core::ItemVideo;

use super::protocol::VideoPage;

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod relay;

/// 在线播放媒体中继的本地协议虚拟路径。
pub(crate) const REMOTE_MEDIA_PATH: &str = "__media__";

/// 当前网络路由无法确保匿名中继目标时的用户提示（保留原网页入口）。
pub(crate) const NETWORK_BLOCKED_MESSAGE: &str =
    "当前网络下无法在这里播放，请打开原网页观看";

/// 中继在发出某一跳请求前因路由不受支持或无法判定被阻断时记录的失败归属。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteMediaFailure {
    pub item_id: String,
    pub video_id: String,
    pub video_generation: u64,
    pub attempt: u64,
}

/// 跨线程共享的“最近一次中继网络阻断”槽位：中继在应答前写入，宿主处理播放页
/// 加载失败事件时取出；仅对当前挂载的条目/视频/代次/尝试编号生效。
pub(crate) type RemoteMediaFailureSlot = std::sync::Arc<std::sync::Mutex<Option<RemoteMediaFailure>>>;

pub(crate) fn new_remote_media_failure_slot() -> RemoteMediaFailureSlot {
    std::sync::Arc::new(std::sync::Mutex::new(None))
}

pub(crate) fn clear_remote_media_failure(slot: &RemoteMediaFailureSlot) {
    if let Ok(mut guard) = slot.lock() {
        *guard = None;
    }
}

/// 取出与当前挂载条目/视频/页面代次/尝试编号匹配的中继网络阻断记录；
/// 不匹配或已过期时丢弃，避免旧阻断错归因到新一次播放。
pub(crate) fn take_remote_media_failure(
    slot: &RemoteMediaFailureSlot,
    mounted_item: Option<&str>,
    mounted_video: Option<&VideoPage>,
    video_generation: u64,
) -> Option<RemoteMediaFailure> {
    let mut guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let failure = guard.take()?;
    let video = mounted_video?;
    (mounted_item == Some(failure.item_id.as_str())
        && video.video_id == failure.video_id
        && video.attempt == failure.attempt
        && video_generation == failure.video_generation)
        .then_some(failure)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) use relay::{dispatch_async, respond_if_remote};

/// 明显的分片/清单流不适合渐进式 `<video src>` 直接播放。
pub(crate) fn looks_like_stream_manifest(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    path.ends_with(".m3u8") || path.ends_with(".mpd") || path.ends_with(".ism")
}

/// 字面量候选校验：公网 http(s)、无凭据、非分片清单；不发起 DNS 或网络请求。
#[cfg(not(target_family = "wasm"))]
fn literal_media_candidate(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || looks_like_stream_manifest(raw) {
        return None;
    }
    fullfold_core::net::is_public_media_url(raw).then(|| raw.to_string())
}

/// 在线播放候选直链：来自已保存的 `media_url`，必须是公网 http(s)、无凭据、
/// 且不是明显的分片清单；任何情况下都不会在此发起网络请求。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn online_media_url(video: &ItemVideo) -> Option<String> {
    literal_media_candidate(video.media_url.as_deref()?)
}

#[cfg(target_family = "wasm")]
pub(crate) fn online_media_url(_video: &ItemVideo) -> Option<String> {
    None
}

/// 没有可用的公开渐进式直链时给用户的准确提示（不推断一定需要登录）。
pub(crate) fn no_direct_link_reason(video: &ItemVideo) -> &'static str {
    let raw = video.media_url.as_deref().map(str::trim).unwrap_or("");
    if raw.is_empty() {
        "该视频没有公开的视频直链（可能需登录、受平台限制或仅支持在原网页播放）"
    } else if looks_like_stream_manifest(raw) {
        "该视频是分片流，暂不支持原位在线播放（可在原网页观看或下载到本地）"
    } else {
        "该视频直链无法在正文直接访问（可能已过期、需要登录或受站点限制），可在原网页观看或下载到本地"
    }
}

/// 构造远程播放页规格：`file` 留空，直链只保留在宿主挂载点内，由中继提供媒体字节。
#[cfg(not(target_family = "wasm"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn video_page_for_remote(
    video_id: &str,
    title: &str,
    cover: Option<&str>,
    remote_url: &str,
    files_root: &std::path::Path,
    autoplay: bool,
    resume_sec: Option<f64>,
    is_gif: bool,
) -> Option<VideoPage> {
    let raw = literal_media_candidate(remote_url)?;
    let poster = cover
        .and_then(|cover| {
            cover
                .strip_prefix("files/")
                .or_else(|| cover.strip_prefix("files\\"))
        })
        .map(|path| path.replace('\\', "/"))
        .filter(|path| files_root.join(path).is_file());
    let resume_ms = resume_sec
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| (s * 1000.0).round() as u64);
    Some(VideoPage {
        video_id: video_id.to_string(),
        file: String::new(),
        poster,
        title: title.to_string(),
        autoplay,
        resume_ms,
        is_gif,
        remote_url: Some(raw),
        attempt: 0,
    })
}

#[cfg(target_family = "wasm")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn video_page_for_remote(
    _video_id: &str,
    _title: &str,
    _cover: Option<&str>,
    _remote_url: &str,
    _files_root: &std::path::Path,
    _autoplay: bool,
    _resume_sec: Option<f64>,
    _is_gif: bool,
) -> Option<VideoPage> {
    None
}

#[cfg(test)]
#[path = "../../../tests/unit/remote_media_tests.rs"]
mod tests;
