//! 在线播放的受控匿名 Range 中继（仅在 Windows/macOS 自定义协议路径编译）。
//!
//! 安全边界：
//! - 路由只在完整匹配当前挂载条目、视频、页面代次时放行；
//! - 每一跳由核心层重新检查目标和用户选路。直连固定到已核验公网地址，受信 HTTP
//!   代理只接收 HTTPS CONNECT 的原域名并负责最终出站，证书按原域名校验；
//! - 读取按 64KiB 分块并每块检查授权挂载是否仍为当前挂载，失效即中止并丢弃响应；
//! - 单次响应 <= 1MiB（额外 1 字节用于识别超限），并发 <= 4；不伪造 206 语义。

use std::borrow::Cow;
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};

use fullfold_core::net::RemoteMediaHopError;

use super::super::freeze::same_mount_authorization;
use super::super::protocol::{MountedSnapshot, SnapshotMount, percent_decode, split_request, video_query};
use super::{REMOTE_MEDIA_PATH, RemoteMediaFailure, RemoteMediaFailureSlot};

pub(super) const MAX_RELAY_CHUNK: u64 = 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 3;
const MAX_CONCURRENT_RELAYS: usize = 4;
const READ_CHUNK: usize = 64 * 1024;

static ACTIVE_RELAYS: AtomicUsize = AtomicUsize::new(0);

type RelayResponse = wry::http::Response<Cow<'static, [u8]>>;

/// 生产与测试共用单跳传输契约。
type RelayHop = dyn Fn(&str) -> Result<ureq::Agent, RemoteMediaHopError> + Send + Sync;

pub(super) struct RelayNet {
    pub(super) hop: Box<RelayHop>,
    #[cfg(test)]
    pub(super) check_target: Box<dyn Fn(&str) -> Result<(), ()> + Send + Sync>,
}

fn production_net() -> RelayNet {
    RelayNet {
        hop: Box::new(fullfold_core::net::remote_media_hop_agent),
        #[cfg(test)]
        check_target: Box::new(|_| Ok(())),
    }
}

struct RelayGuard;

impl RelayGuard {
    fn try_acquire() -> Option<Self> {
        let mut cur = ACTIVE_RELAYS.load(Ordering::Relaxed);
        loop {
            if cur >= MAX_CONCURRENT_RELAYS {
                return None;
            }
            match ACTIVE_RELAYS.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self),
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for RelayGuard {
    fn drop(&mut self) {
        ACTIVE_RELAYS.fetch_sub(1, Ordering::AcqRel);
    }
}

enum Route {
    Allowed(String),
    Rejected,
}

/// 只有当前挂载条目、当前视频、当前页面代次的 `__media__` 请求才允许中继。
fn route(current: &MountedSnapshot, uri: &str) -> Option<Route> {
    let (item_id, rel) = split_request(uri)?;
    if item_id != current.item_id {
        return None;
    }
    let path = percent_decode(&rel);
    if path.trim_matches('/') != REMOTE_MEDIA_PATH {
        return None;
    }
    let Some(video) = current.video.as_ref() else {
        return Some(Route::Rejected);
    };
    let expected_query = video_query(&video.video_id, current.video_generation);
    if !uri
        .split_once('?')
        .is_some_and(|(_, query)| query == expected_query)
    {
        return Some(Route::Rejected);
    }
    let Some(remote) = video.remote_url.as_deref() else {
        return Some(Route::Rejected);
    };
    #[cfg(not(target_family = "wasm"))]
    let candidate = super::literal_media_candidate(remote);
    #[cfg(target_family = "wasm")]
    let candidate: Option<String> = None;
    match candidate {
        Some(url) => Some(Route::Allowed(url)),
        None => Some(Route::Rejected),
    }
}

/// 授权有效性只看播放/挂载身份：同一播放实例的暂停态、续播点或灯箱开合刷新
/// 挂载元数据时，在飞分段仍属合法请求；条目、资源、尝试编号、页面代次或授权根变化立即失效。
pub(super) fn mount_is_current(mount: &SnapshotMount, authorized: &MountedSnapshot) -> bool {
    mount
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .as_ref()
        .is_some_and(|current| same_mount_authorization(&current, authorized))
}

fn plain(status: u16, text: &'static str) -> RelayResponse {
    wry::http::Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(text.as_bytes()))
        .unwrap_or_else(|_| {
            wry::http::Response::builder()
                .status(500)
                .body(Cow::Borrowed(b"response error".as_slice()))
                .expect("静态应答构造")
        })
}

fn safe_content_type(raw: Option<&str>) -> String {
    let base = raw
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let media = base.starts_with("video/") || base.starts_with("audio/");
    let clean = !base.is_empty()
        && base
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'+' | b'-' | b'.'));
    if media && clean {
        base
    } else {
        "application/octet-stream".to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClientRange {
    /// `bytes=start-end?`；`end` 已按单块上限收敛。
    From { start: u64, end: Option<u64> },
    /// `bytes=-n`；`n` 已按单块上限收敛。
    Suffix(u64),
}

impl ClientRange {
    fn upstream_header(self) -> String {
        match self {
            ClientRange::From { start, end: None } => {
                format!("bytes={start}-{}", start.saturating_add(MAX_RELAY_CHUNK - 1))
            }
            ClientRange::From {
                start,
                end: Some(end),
            } => {
                let cap = end.min(start.saturating_add(MAX_RELAY_CHUNK - 1));
                format!("bytes={start}-{cap}")
            }
            ClientRange::Suffix(n) => format!("bytes=-{n}"),
        }
    }

    /// 客户端请求允许被上游 206 满足的区间（含端点）。
    fn allowed_span(self) -> (u64, Option<u64>) {
        match self {
            ClientRange::From { start, end } => {
                let cap = end
                    .unwrap_or(u64::MAX)
                    .min(start.saturating_add(MAX_RELAY_CHUNK - 1));
                (start, Some(cap))
            }
            ClientRange::Suffix(_) => (0, None),
        }
    }
}

/// 解析单段 `Range`（缺省视为从头读取的有界段）；非法格式返回 `Err`。
pub(super) fn parse_client_range(header: Option<&str>) -> Result<ClientRange, ()> {
    let Some(raw) = header else {
        return Ok(ClientRange::From {
            start: 0,
            end: None,
        });
    };
    let spec = raw
        .trim()
        .strip_prefix("bytes=")
        .ok_or(())?
        .split(',')
        .next()
        .ok_or(())?
        .trim();
    let (start_text, end_text) = spec.split_once('-').ok_or(())?;
    if start_text.trim().is_empty() {
        let suffix: u64 = end_text.trim().parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        return Ok(ClientRange::Suffix(suffix.min(MAX_RELAY_CHUNK)));
    }
    let start: u64 = start_text.trim().parse().map_err(|_| ())?;
    if end_text.trim().is_empty() {
        return Ok(ClientRange::From { start, end: None });
    }
    let end: u64 = end_text.trim().parse().map_err(|_| ())?;
    if end < start {
        return Err(());
    }
    let cap = start.saturating_add(MAX_RELAY_CHUNK - 1);
    Ok(ClientRange::From {
        start,
        end: Some(end.min(cap)),
    })
}

/// 校验上游 206 `Content-Range` 是否严格满足客户端请求。
fn validate_partial_range(
    plan: ClientRange,
    content_range: (u64, u64, Option<u64>),
) -> Result<(u64, u64, u64), ()> {
    let (start, end, total_opt) = content_range;
    let total = total_opt.ok_or(())?;
    if total == 0 || end < start || end >= total {
        return Err(());
    }
    match plan {
        ClientRange::From { start: req_start, .. } => {
            let (_, cap_end) = plan.allowed_span();
            if start != req_start || cap_end.is_some_and(|cap| end > cap) {
                return Err(());
            }
            Ok((start, end, total))
        }
        ClientRange::Suffix(n) => {
            let expected_start = total.saturating_sub(n);
            if start != expected_start || end != total - 1 {
                return Err(());
            }
            Ok((start, end, total))
        }
    }
}

fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = header.trim().strip_prefix("bytes ")?;
    let (span, total_text) = rest.split_once('/')?;
    let (start_text, end_text) = span.split_once('-')?;
    let start: u64 = start_text.trim().parse().ok()?;
    let end: u64 = end_text.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = if total_text.trim() == "*" {
        None
    } else {
        Some(total_text.trim().parse::<u64>().ok()?)
    };
    Some((start, end, total))
}

pub(super) enum BodyError {
    Cancelled,
    TooLarge,
    Io,
}

/// 分块读取并检查取消；最多接受 `limit` 字节，多读 1 字节用于识别超限。
pub(super) fn read_body_cancellable(
    reader: &mut dyn Read,
    limit: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, BodyError> {
    let mut out = Vec::new();
    let mut buf = [0u8; READ_CHUNK];
    loop {
        if cancelled() {
            return Err(BodyError::Cancelled);
        }
        let remaining = limit.saturating_add(1).saturating_sub(out.len() as u64);
        if remaining == 0 {
            return Err(BodyError::TooLarge);
        }
        let want = (buf.len() as u64).min(remaining) as usize;
        let n = reader.read(&mut buf[..want]).map_err(|_| BodyError::Io)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() as u64 > limit {
            return Err(BodyError::TooLarge);
        }
    }
    if cancelled() {
        return Err(BodyError::Cancelled);
    }
    Ok(out)
}

enum FetchError {
    Forbidden,
    NotFound,
    Range,
    BadGateway,
    Cancelled,
    NetworkBlocked,
}

fn map_status(code: u16) -> FetchError {
    match code {
        401 | 403 => FetchError::Forbidden,
        404 => FetchError::NotFound,
        416 => FetchError::Range,
        _ => FetchError::BadGateway,
    }
}

fn record_network_blocked(slot: &RemoteMediaFailureSlot, authorized: &MountedSnapshot) {
    let Some(video) = authorized.video.as_ref() else {
        return;
    };
    let failure = RemoteMediaFailure {
        item_id: authorized.item_id.clone(),
        video_id: video.video_id.clone(),
        video_generation: authorized.video_generation,
        attempt: video.attempt,
    };
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(failure);
    }
}

fn fetch_following(
    url: &str,
    method: &str,
    range_header: Option<&str>,
    mount: &SnapshotMount,
    authorized: &MountedSnapshot,
    net: &RelayNet,
    failure: Option<&RemoteMediaFailureSlot>,
) -> Result<ureq::Response, FetchError> {
    let mut current = url.trim().to_string();
    for hop in 0..=MAX_REDIRECT_HOPS {
        if !mount_is_current(mount, authorized) {
            return Err(FetchError::Cancelled);
        }
        // 每一跳复核实际路由与目标。构建单跳出口后再次确认挂载，避免解析期间切走。
        let agent = match (net.hop)(&current) {
            Ok(agent) => agent,
            Err(RemoteMediaHopError::Target) => return Err(FetchError::Forbidden),
            Err(RemoteMediaHopError::NetworkRoute) => {
                if let Some(slot) = failure {
                    record_network_blocked(slot, authorized);
                }
                return Err(FetchError::NetworkBlocked);
            }
        };
        #[cfg(test)]
        if (net.check_target)(&current).is_err() {
            return Err(FetchError::Forbidden);
        }
        if !mount_is_current(mount, authorized) {
            return Err(FetchError::Cancelled);
        }
        let mut request = agent
            .request(method, &current)
            .set(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            )
            .set(
                "Accept",
                "video/mp4,video/webm,video/quicktime,audio/*;q=0.8,*/*;q=0.5",
            );
        if let Some(range) = range_header {
            request = request.set("Range", range);
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, _)) => return Err(map_status(code)),
            Err(ureq::Error::Transport(_)) => return Err(FetchError::BadGateway),
        };
        let status = response.status();
        super::super::protocol::trace(format!(
            "media upstream {method} status={status} hop={hop} range={}",
            range_header.unwrap_or("-"),
        ));
        if (300..400).contains(&status) {
            if hop == MAX_REDIRECT_HOPS {
                return Err(FetchError::BadGateway);
            }
            let Some(location) = response.header("Location") else {
                return Err(FetchError::BadGateway);
            };
            let Some(next) =
                fullfold_core::net::resolve_public_media_redirect(&current, location)
            else {
                return Err(FetchError::Forbidden);
            };
            current = next;
            continue;
        }
        return Ok(response);
    }
    Err(FetchError::BadGateway)
}

fn error_response(error: FetchError) -> RelayResponse {
    match error {
        FetchError::Forbidden => plain(403, "forbidden"),
        FetchError::NotFound => plain(404, "not found"),
        FetchError::Range => plain(416, "range not satisfiable"),
        FetchError::Cancelled => plain(503, "playback superseded"),
        FetchError::BadGateway => plain(502, "bad gateway"),
        FetchError::NetworkBlocked => plain(403, "network route blocked"),
    }
}

fn relay_response(
    url: &str,
    request: &wry::http::Request<Vec<u8>>,
    mount: &SnapshotMount,
    authorized: &MountedSnapshot,
    net: &RelayNet,
    failure: Option<&RemoteMediaFailureSlot>,
) -> RelayResponse {
    if !mount_is_current(mount, authorized) {
        return plain(503, "playback superseded");
    }
    let Some(_guard) = RelayGuard::try_acquire() else {
        return plain(503, "too many concurrent media requests");
    };
    let method = request.method().as_str();
    if method == "HEAD" {
        return head_response(url, mount, authorized, net, failure);
    }
    if method != "GET" {
        return plain(405, "method not allowed");
    }
    let incoming_range = request
        .headers()
        .get("range")
        .and_then(|value| value.to_str().ok());
    let plan = match parse_client_range(incoming_range) {
        Ok(plan) => plan,
        Err(()) => return plain(416, "invalid range"),
    };
    let range_header = plan.upstream_header();
    let cancelled = || !mount_is_current(mount, authorized);
    let response = match fetch_following(
        url,
        "GET",
        Some(&range_header),
        mount,
        authorized,
        net,
        failure,
    ) {
        Ok(response) => response,
        Err(error) => return error_response(error),
    };
    let status = response.status();
    let content_type = safe_content_type(response.header("Content-Type"));
    let upstream_len = response
        .header("Content-Length")
        .and_then(|value| value.trim().parse::<u64>().ok());
    if status == 206 {
        let Some(content_range) = response.header("Content-Range").and_then(parse_content_range)
        else {
            return plain(502, "bad gateway");
        };
        let Ok((start, end, total)) = validate_partial_range(plan, content_range) else {
            return plain(502, "bad gateway");
        };
        let expected_len = end - start + 1;
        if expected_len > MAX_RELAY_CHUNK {
            return plain(502, "bad gateway");
        }
        let mut reader = response.into_reader();
        let body = match read_body_cancellable(&mut reader, expected_len, &cancelled) {
            Ok(body) => body,
            Err(BodyError::Cancelled) => return plain(503, "playback superseded"),
            Err(_) => return plain(502, "bad gateway"),
        };
        if body.len() as u64 != expected_len || !mount_is_current(mount, authorized) {
            return plain(if mount_is_current(mount, authorized) { 502 } else { 503 }, "bad gateway");
        }
        return wry::http::Response::builder()
            .status(206)
            .header("Content-Type", content_type)
            .header("Accept-Ranges", "bytes")
            .header("Cache-Control", "no-store")
            .header("Content-Length", body.len().to_string())
            .header("Content-Range", format!("bytes {start}-{end}/{total}"))
            .body(Cow::Owned(body))
            .unwrap_or_else(|_| plain(500, "response error"));
    }
    if status != 200 {
        return plain(502, "bad gateway");
    }
    let mut reader = response.into_reader();
    let body = match read_body_cancellable(&mut reader, MAX_RELAY_CHUNK, &cancelled) {
        Ok(body) => body,
        Err(BodyError::Cancelled) => return plain(503, "playback superseded"),
        Err(BodyError::TooLarge) => {
            // 上游忽略 Range 且内容超出单块上限：绝不合成 206 或截断冒充完整文件。
            return plain(502, "upstream range unsupported");
        }
        Err(BodyError::Io) => return plain(502, "upstream read failed"),
    };
    if upstream_len.is_some_and(|len| len != body.len() as u64) || !mount_is_current(mount, authorized) {
        return plain(if mount_is_current(mount, authorized) { 502 } else { 503 }, "bad gateway");
    }
    wry::http::Response::builder()
        .status(200)
        .header("Content-Type", content_type)
        .header("Accept-Ranges", "bytes")
        .header("Cache-Control", "no-store")
        .header("Content-Length", body.len().to_string())
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| plain(500, "response error"))
}

fn head_response(
    url: &str,
    mount: &SnapshotMount,
    authorized: &MountedSnapshot,
    net: &RelayNet,
    failure: Option<&RemoteMediaFailureSlot>,
) -> RelayResponse {
    let response = match fetch_following(url, "HEAD", None, mount, authorized, net, failure) {
        Ok(response) => response,
        Err(error) => return error_response(error),
    };
    if !(200..300).contains(&response.status()) {
        return plain(502, "bad gateway");
    }
    if !mount_is_current(mount, authorized) {
        return plain(503, "playback superseded");
    }
    let content_type = safe_content_type(response.header("Content-Type"));
    let len = response
        .header("Content-Length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    wry::http::Response::builder()
        .status(200)
        .header("Content-Type", content_type)
        .header("Accept-Ranges", "bytes")
        .header("Cache-Control", "no-store")
        .header("Content-Length", len.to_string())
        .body(Cow::Borrowed(b"".as_slice()))
        .unwrap_or_else(|_| plain(500, "response error"))
}

/// 同步协议应答入口（单测/非异步调用）：仅匹配当前挂载视频的远程媒体请求。
pub(crate) fn respond_if_remote(
    mount: &SnapshotMount,
    current: &MountedSnapshot,
    request: &wry::http::Request<Vec<u8>>,
) -> Option<RelayResponse> {
    match route(current, request.uri().to_string().as_str())? {
        Route::Allowed(url) => {
            let net = production_net();
            Some(relay_response(&url, request, mount, current, &net, None))
        }
        Route::Rejected => Some(plain(403, "forbidden")),
    }
}

/// 异步自定义协议分发：远程中继在独立线程执行，不阻塞 UI/WebView 线程；
/// 挂载失效时在飞读取按块中止。快照与本地文件请求沿用原有同步应答。
pub(crate) fn dispatch_async(
    mount: &SnapshotMount,
    video_options: &std::sync::Arc<std::sync::RwLock<super::super::video_player::VideoPlayerOptions>>,
    remote_failure: &RemoteMediaFailureSlot,
    request: wry::http::Request<Vec<u8>>,
    responder: wry::RequestAsyncResponder,
) {
    let current = mount.read().ok().and_then(|guard| guard.clone());
    let remote = current
        .as_ref()
        .and_then(|current| route(current, request.uri().to_string().as_str()));
    match remote {
        Some(Route::Allowed(url)) => {
            let mount = mount.clone();
            let failure = remote_failure.clone();
            let authorized = current.expect("allowed route requires mount");
            let spawned = std::thread::Builder::new()
                .name("ff-remote-media".to_string())
                .spawn(move || {
                    let net = production_net();
                    let response =
                        relay_response(&url, &request, &mount, &authorized, &net, Some(&failure));
                    responder.respond(response);
                });
            if let Err(_err) = spawned {
                // responder 已随闭包移动，无法在此应答；WebView 请求会自然超时失败。
            }
        }
        Some(Route::Rejected) => responder.respond(plain(403, "forbidden")),
        None => {
            let response = super::super::protocol::respond(mount, video_options, request);
            responder.respond(response);
        }
    }
}

/// 单测入口：复用与生产完全相同的路由/校验/Range/取消逻辑，仅注入模拟网络出口。
#[cfg(test)]
pub(super) fn relay_with_net(
    url: &str,
    request: &wry::http::Request<Vec<u8>>,
    mount: &SnapshotMount,
    authorized: &MountedSnapshot,
    net: &RelayNet,
) -> RelayResponse {
    relay_response(url, request, mount, authorized, net, None)
}

/// 单测入口：额外注入阻断失败槽，验证网络阻断归因写入。
#[cfg(test)]
pub(super) fn relay_with_net_failure(
    url: &str,
    request: &wry::http::Request<Vec<u8>>,
    mount: &SnapshotMount,
    authorized: &MountedSnapshot,
    net: &RelayNet,
    failure: &RemoteMediaFailureSlot,
) -> RelayResponse {
    relay_response(url, request, mount, authorized, net, Some(failure))
}
