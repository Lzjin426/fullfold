//! 视频下载：单进程 yt-dlp（含 `--write-info-json`）或直链流式 GET，
//! 一次冷启动拿齐文件与元数据；最多一次轻量编码探测，能直放就零转码落盘。
//!
//! 产出先落在条目目录的临时工作区（`.video-dl/`），成功后由调用方原子改名进
//! `files/`；下载途中高频轮询取消旗标，取消时立刻杀进程并清理临时文件。
//! 网络类失败按指数退避重试（默认共 3 次尝试，2s / 4s），yt-dlp 续用 `.part`；
//! DRM / 会员 / 410 等不可重试错误立即失败。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::StructuredCookie;
use super::cookies::TempCookieFile;
use super::probe::classify_stderr;
use super::{VideoError, VideoToolset};

/// 首选 H.264 + AAC 的分流格式；没有符合项时退回任意 mp4 / 最佳流，由下载后
/// 的编码校验 + 转码兜底。
pub(crate) const FORMAT_SELECTOR: &str = "bv*[vcodec^=avc1][ext=mp4]+ba[acodec^=mp4a][ext=m4a]/b[vcodec^=avc1][acodec^=mp4a]/bv*[vcodec^=avc1]+ba[acodec^=mp4a]/bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b";

/// 进度行的显式哨兵前缀。`download:` 在 `--progress-template` 里是**类型前缀**，
/// 会被 yt-dlp 吞掉不输出；旧实现用 `strip_prefix("download:")` 永远匹配不到，
/// 导致进度恒为 `0 B`。现在前缀写进模板正文，解析侧按哨兵定位。
pub(crate) const PROGRESS_MARKER: &str = "FULLFOLD_PROG";

/// yt-dlp 进度模板：`downloaded total_estimate total speed` 四个数字（不可用时 `NA`）。
pub(crate) const PROGRESS_TEMPLATE: &str = "download:FULLFOLD_PROG %(progress.downloaded_bytes)s %(progress.total_bytes_estimate)s %(progress.total_bytes)s %(progress.speed)s";

/// `--match-filter`：单次解析内直接拒绝直播 / 未开播，省掉一次 `-J` 探测冷启动。
pub(crate) const MATCH_FILTER: &str = "!is_live & !is_upcoming";

/// yt-dlp 合并阶段的 faststart 参数（避免下载后再跑一次 ffmpeg 复制）。
const MERGER_ARGS: &str = "Merger+ffmpeg:-movflags +faststart";

/// 取消旗标轮询间隔：子进程运行期间高频检查，保证退出前能及时杀掉转码 / 下载进程。
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// 下载失败重试策略：总计 `attempts` 次尝试，第 n 次失败后按 `backoff[n-1]` 等待。
#[derive(Debug, Clone)]
pub(crate) struct DownloadRetry {
    pub attempts: u32,
    pub backoff: Vec<Duration>,
}

impl Default for DownloadRetry {
    fn default() -> Self {
        Self {
            attempts: 3,
            backoff: vec![
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
            ],
        }
    }
}

impl DownloadRetry {
    /// 直链失败会回退 yt-dlp，重试交给兜底链路，这里只做一次轻量重试。
    fn direct() -> Self {
        Self {
            attempts: 2,
            backoff: vec![Duration::from_secs(1)],
        }
    }
}

/// 下载阶段（四阶段进度的后三个阶段；`Resolving` 由调用方在启动时立即上报）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPhase {
    /// 解析视频地址 / 探测可用性。
    Resolving,
    /// 下载与合流。
    Downloading,
    /// 整理视频：编码探测，必要时转码并落盘。
    Finalizing,
}

/// 下载阶段事件。
#[derive(Debug, Clone)]
pub enum VideoDownloadEvent {
    /// 进入新阶段。
    Phase(VideoPhase),
    /// 下载进度。
    Progress {
        /// 已下载字节。
        downloaded: u64,
        /// 总字节；未知为 `None`。
        total: Option<u64>,
        /// 实时速度（字节/秒）；刚开始或无法计算时为 `None`。
        speed_bps: Option<u64>,
    },
    /// 网络类失败，等待后进入第 `attempt` 次尝试（`.part` 续传）。
    Retry {
        /// 下一次是第几次尝试（从 2 开始）。
        attempt: u32,
        /// 失败原因。
        reason: String,
    },
}

impl VideoDownloadEvent {
    /// 进度事件的便捷构造（无速度）。
    fn progress(downloaded: u64, total: Option<u64>) -> Self {
        Self::Progress {
            downloaded,
            total,
            speed_bps: None,
        }
    }
}

/// 下载得到的媒体元数据（来自 yt-dlp `--write-info-json` 或编码探测）。
#[derive(Debug, Clone, Default)]
pub(crate) struct MediaInfo {
    /// 时长（毫秒）。
    pub duration_ms: u64,
    /// 宽。
    pub width: u32,
    /// 高。
    pub height: u32,
    /// 文件字节（信息源给出时）。
    pub bytes: Option<u64>,
    /// 是否来自 yt-dlp 的 `--write-info-json`（真源元数据优先于探测兜底）。
    pub from_info_json: bool,
}

impl MediaInfo {
    fn merge_missing(&mut self, other: &MediaInfo) {
        if self.duration_ms == 0 {
            self.duration_ms = other.duration_ms;
        }
        if self.width == 0 {
            self.width = other.width;
        }
        if self.height == 0 {
            self.height = other.height;
        }
        if self.bytes.is_none() {
            self.bytes = other.bytes;
        }
    }
}

/// 下载产物（已完成编码校验，位于工作区）。
pub(crate) struct DownloadedMedia {
    /// 可直接播放的文件路径（mp4 系）。
    pub path: PathBuf,
    /// 解析到的元数据。
    pub info: MediaInfo,
}

/// 统一下载入口：`media_url` 存在就先走直链（无后缀也认），失败回退 yt-dlp 解析原页。
pub(crate) fn download_media_auto(
    tools: &VideoToolset,
    page_url: &str,
    media_url: Option<&str>,
    cookies: &[StructuredCookie],
    legacy_cookie_header: Option<&str>,
    workdir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
    sleeper: &mut dyn FnMut(Duration),
) -> Result<DownloadedMedia, VideoError> {
    std::fs::create_dir_all(workdir)
        .map_err(|error| VideoError::Other(format!("创建下载目录失败：{error}")))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    let mut direct_error: Option<VideoError> = None;
    if let Some(media_url) = media_url.map(str::trim).filter(|url| !url.is_empty()) {
        on_progress(VideoDownloadEvent::Phase(VideoPhase::Downloading));
        let direct = run_with_retry(
            &DownloadRetry::direct(),
            cancel,
            sleeper,
            on_progress,
            |progress| {
                fetch_direct_to_part(
                    &workdir.join("direct.raw"),
                    media_url,
                    Some(page_url),
                    cookies,
                    legacy_cookie_header,
                    cancel,
                    progress,
                )
            },
        );
        match direct {
            Ok(raw) => {
                return finalize_media(tools, raw, workdir, cancel, on_progress, MediaInfo::default());
            }
            Err(VideoError::Cancelled) => return Err(VideoError::Cancelled),
            Err(error) => {
                // 直链多为带签名的临时地址：过期 / 风控 / 返回 HTML 都回退到原页解析。
                eprintln!("[video] direct media failed url={media_url} error={error}；回退 yt-dlp");
                direct_error = Some(error);
            }
        }
    }
    if !tools.yt_dlp.is_file() {
        return Err(direct_error.unwrap_or_else(|| {
            VideoError::EngineMissing(format!("缺少 yt-dlp：{}", tools.yt_dlp.display()))
        }));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    // 登录态只以 0600 临时 cookies.txt 交给 yt-dlp，绝不再用 --add-header。
    let cookie_file = TempCookieFile::create(cookies, legacy_cookie_header, Some(page_url))
        .map_err(|error| VideoError::Other(format!("创建临时 cookies 文件失败：{error}")))?;
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Downloading));
    let info_path = workdir.join("dl.info.json");
    let raw = run_with_retry(
        &DownloadRetry::default(),
        cancel,
        sleeper,
        on_progress,
        |progress| {
            let cookie_path = cookie_file.as_ref().and_then(TempCookieFile::path);
            run_ytdlp(tools, page_url, workdir, cookie_path, cancel, progress)
        },
    )?;
    drop(cookie_file);
    let info = read_info_json(&info_path);
    finalize_media(tools, raw, workdir, cancel, on_progress, info)
}

/// 编码探测 → 合规直接返回原文件（调用方原子 rename，零复制）；否则转码一次。
fn finalize_media(
    tools: &VideoToolset,
    input: PathBuf,
    workdir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
    mut info: MediaInfo,
) -> Result<DownloadedMedia, VideoError> {
    if !tools.ffmpeg.is_file() {
        return Err(VideoError::EngineMissing(format!(
            "缺少 ffmpeg：{}",
            tools.ffmpeg.display()
        )));
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Finalizing));
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    // 全程只做这一次轻量编码探测：能直放就零转码、零二次复制。
    let caps = probe_media(tools, &input)?;
    let probe_info = MediaInfo {
        duration_ms: caps.duration_ms,
        width: caps.width,
        height: caps.height,
        bytes: None,
        from_info_json: false,
    };
    // 成品实测宽高（含旋转）为准：站点 info.json 顶层可能是未旋转或占位宽高，
    // 直接沿用会把横屏视频在阅读器里撑成 1:1 方块。
    if caps.width > 0 && caps.height > 0 {
        info.width = caps.width;
        info.height = caps.height;
    }
    info.merge_missing(&probe_info);
    if caps.compliant() {
        return Ok(DownloadedMedia { path: input, info });
    }
    let output = workdir.join("transcoded.mp4");
    let _ = std::fs::remove_file(&output);
    run_ffmpeg(
        tools,
        &input,
        &output,
        &[
            "-map", "0:v:0", "-map", "0:a:0?", "-c:v", "libx264", "-preset", "veryfast",
            "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k",
        ],
        "转码",
        cancel,
    )?;
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&output);
        return Err(VideoError::Cancelled);
    }
    let _ = std::fs::remove_file(&input);
    if let Ok(final_caps) = probe_media(tools, &output)
        && final_caps.width > 0
        && final_caps.height > 0
    {
        // 转码会按旋转矩阵烘焙显示方向，最终尺寸以成品探测为准。
        info.width = final_caps.width;
        info.height = final_caps.height;
    }
    Ok(DownloadedMedia { path: output, info })
}

/// 直链下载体积上限：超过 1 GiB 视为异常（误抓网盘 / 直播源），立即中止。
pub(crate) const MAX_DIRECT_VIDEO_BYTES: u64 = 1024 * 1024 * 1024;

/// 手动跟随重定向的最大跳数（逐跳核对 Cookie 归属，杜绝跨站泄露）。
const MAX_REDIRECT_HOPS: usize = 5;

/// 直链媒体下载：带代理流式 GET → 真实字节与实时速度 → 统一编码探测。
///
/// 安全约束：手动逐跳跟随重定向（每一跳都按新 URL 重新筛选 Cookie，跨域即剥离）；
/// 响应体积超过 [`MAX_DIRECT_VIDEO_BYTES`]、或首批字节是错误页 / 非视频容器时
/// 立即中止并清理残片，绝不把网页或超限文件当视频落盘。
#[cfg(debug_assertions)]
static ALLOW_LOOPBACK_MEDIA_FOR_TESTS: AtomicBool = AtomicBool::new(false);

/// 测试专用：debug 构建下允许直链访问 loopback（默认关闭；发布构建不存在该开关）。
///
/// 集成测试与单元测试都以普通依赖形式链接核心库，拿不到 `#[cfg(test)]`，
/// 因此用一次性显式开关而不是编译期放行，避免任何真实构建被静默放宽。
#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn allow_loopback_media_for_tests() {
    ALLOW_LOOPBACK_MEDIA_FOR_TESTS.store(true, Ordering::Relaxed);
}

/// 直链必须指向公网 http(s)：拒绝内网 / 回环 / CGNAT 等目标，防 SSRF。
///
/// 单测构建或显式测试开关放行本机 mock server（127.0.0.1 / ::1 / localhost）。
fn ensure_public_media_url(url: &str) -> Result<(), VideoError> {
    #[cfg(test)]
    {
        if is_loopback_test_url(url) {
            return Ok(());
        }
    }
    #[cfg(debug_assertions)]
    {
        if ALLOW_LOOPBACK_MEDIA_FOR_TESTS.load(Ordering::Relaxed) && is_loopback_test_url(url) {
            return Ok(());
        }
    }
    if crate::net::is_public_http_url(url) {
        return Ok(());
    }
    Err(VideoError::Unsupported(format!(
        "视频直链不是公网 http(s) 地址（{url}），已拒绝访问"
    )))
}

#[cfg(any(test, debug_assertions))]
fn is_loopback_test_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
        }
        None => false,
    }
}

pub(crate) fn fetch_direct_to_part(
    part: &Path,
    url: &str,
    page_url: Option<&str>,
    cookies: &[StructuredCookie],
    legacy_cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<PathBuf, VideoError> {
    let start = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
    let legacy_cookie = legacy_cookie_header
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let referer = page_url.map(str::trim).filter(|value| !value.is_empty());
    let cookie_error = |error: ureq::Error| match error {
        ureq::Error::Status(416, _) => {
            // 续传起点越界（本地残片比远端还大）：丢弃残片，让重试从头开始。
            let _ = std::fs::remove_file(part);
            VideoError::Network("续传位置无效，已重置".to_string())
        }
        ureq::Error::Status(status, _) => direct_status_error(status),
        ureq::Error::Transport(error) => VideoError::Network(format!("请求失败：{error}")),
    };

    // 逐跳跟随重定向：每一跳都重新按目标 URL 匹配 Cookie。
    let mut request_url = url.to_string();
    let mut response = None;
    for hop in 0..=MAX_REDIRECT_HOPS {
        // 初始 URL 与每一跳 Location 都必须是公网 http(s)，绝不访问内网地址。
        ensure_public_media_url(&request_url)?;
        // 经统一网络出口：系统/手动代理生效，连接与读取超时兜底防假死。
        let mut request = crate::net::agent_with_redirects(0)
            .get(&request_url)
            .set("User-Agent", crate::capture::BROWSER_UA)
            .set(
                "Accept",
                "video/mp4,video/webm,video/quicktime,video/*;q=0.9,*/*;q=0.8",
            );
        if let Some(referer) = referer {
            request = request.set("Referer", referer);
        }
        if let Some(header) = super::cookies::cookie_header_for_url(cookies, &request_url) {
            // 结构化 Cookie 已按 host / path / https 严格筛选，天然不会跨域泄露。
            request = request.set("Cookie", &header);
        } else if let Some(cookie) = legacy_cookie
            && cookies.is_empty()
            && cookie_allowed_for_url(&request_url, page_url)
        {
            // 旧 cookie_header 没有域信息：只允许同主域（含子域）的跳转携带。
            request = request.set("Cookie", cookie);
        }
        if start > 0 {
            request = request.set("Range", &format!("bytes={start}-"));
        }
        let resp = request.call().map_err(cookie_error)?;
        if (300..400).contains(&resp.status()) {
            let Some(location) = resp.header("Location") else {
                return Err(VideoError::Network(format!(
                    "重定向缺少目标地址（HTTP {}）",
                    resp.status()
                )));
            };
            request_url = resolve_redirect(&request_url, location)?;
            if hop == MAX_REDIRECT_HOPS {
                return Err(VideoError::Network("重定向次数过多".to_string()));
            }
            continue;
        }
        response = Some(resp);
        break;
    }
    let Some(response) = response else {
        return Err(VideoError::Network("重定向次数过多".to_string()));
    };
    let status = response.status();
    if !(status == 200 || (status == 206 && start > 0)) {
        return Err(direct_status_error(status));
    }
    let content_type = response
        .header("Content-Type")
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(error) = content_type_rejection(&content_type) {
        let _ = std::fs::remove_file(part);
        return Err(error);
    }
    let content_length = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok());
    // 体积上限：先按响应头拦截，读取途中再按累计字节兜底（防谎报长度）。
    if let Some(length) = content_length {
        let projected = if status == 206 {
            start.saturating_add(length)
        } else {
            length
        };
        if projected > MAX_DIRECT_VIDEO_BYTES {
            let _ = std::fs::remove_file(part);
            return Err(too_large_error());
        }
    }
    let (mut file, mut downloaded, total) = if status == 206 {
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(part)
            .map_err(|error| VideoError::Network(format!("打开临时文件失败：{error}")))?;
        (file, start, content_length.map(|length| length + start))
    } else {
        let _ = std::fs::remove_file(part);
        let file = std::fs::File::create(part)
            .map_err(|error| VideoError::Other(format!("创建临时文件失败：{error}")))?;
        (file, 0, content_length)
    };
    on_progress(VideoDownloadEvent::progress(downloaded, total));
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    // 首批字节先攒够再校验（慢网小包不能拿半截去猜容器）；续传残片上一轮已校验。
    let mut prelude: Vec<u8> = Vec::new();
    let mut validated = downloaded > 0;
    // 滑动速度窗口：每 200ms 用窗口内新增字节 / 耗时算出实时速度。
    let mut window = (Instant::now(), downloaded);
    let mut speed_bps: Option<u64> = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(VideoError::Cancelled);
        }
        let read = reader
            .read(&mut buf)
            .map_err(|error| VideoError::Network(format!("下载中断：{error}")))?;
        if read == 0 {
            break;
        }
        if !validated {
            prelude.extend_from_slice(&buf[..read]);
            let expected_total = total.unwrap_or(u64::MAX);
            if prelude.len() < 12 && downloaded.saturating_add(prelude.len() as u64) < expected_total {
                continue;
            }
            validate_direct_prelude(part, &prelude)?;
            file.write_all(&prelude)
                .map_err(|error| VideoError::Other(format!("写入临时文件失败：{error}")))?;
            downloaded = downloaded.saturating_add(prelude.len() as u64);
            validated = true;
        } else {
            file.write_all(&buf[..read])
                .map_err(|error| VideoError::Other(format!("写入临时文件失败：{error}")))?;
            downloaded = downloaded.saturating_add(read as u64);
        }
        if downloaded > MAX_DIRECT_VIDEO_BYTES {
            let _ = std::fs::remove_file(part);
            return Err(too_large_error());
        }
        if window.0.elapsed() >= Duration::from_millis(200) {
            let elapsed = window.0.elapsed().as_secs_f64();
            if elapsed > 0.0 {
                speed_bps = Some(((downloaded.saturating_sub(window.1)) as f64 / elapsed) as u64);
            }
            window = (Instant::now(), downloaded);
        }
        on_progress(VideoDownloadEvent::Progress {
            downloaded,
            total,
            speed_bps,
        });
    }
    file.flush().ok();
    if !validated {
        if prelude.is_empty() {
            let _ = std::fs::remove_file(part);
            return Err(VideoError::Other("下载到的视频文件为空".to_string()));
        }
        validate_direct_prelude(part, &prelude)?;
        file.write_all(&prelude)
            .map_err(|error| VideoError::Other(format!("写入临时文件失败：{error}")))?;
    }
    if let Some(expected) = total
        && downloaded < expected
    {
        return Err(VideoError::Network(format!(
            "下载不完整：{downloaded}/{expected} 字节"
        )));
    }
    Ok(part.to_path_buf())
}

/// Content-Type 判定：视频/二进制放行；网页与文本直接拒绝；其它二进制类型按非视频拒绝。
fn content_type_rejection(content_type: &str) -> Option<VideoError> {
    let content_type = content_type.trim();
    if content_type.is_empty()
        || content_type.starts_with("video/")
        || content_type.starts_with("application/octet-stream")
        || content_type.starts_with("binary/octet-stream")
        || content_type.starts_with("application/mp4")
    {
        return None;
    }
    const ERROR_PAGES: [&str; 6] = [
        "text/html",
        "text/plain",
        "application/json",
        "application/xml",
        "text/xml",
        "application/xhtml+xml",
    ];
    if ERROR_PAGES.iter().any(|marker| content_type.starts_with(marker)) {
        Some(error_page_error())
    } else {
        Some(non_video_error())
    }
}

fn error_page_error() -> VideoError {
    VideoError::Other(
        "直链返回的是网页或文本而不是视频文件，可能链接已失效；到浏览器里重新「剪藏网页」后再试。"
            .to_string(),
    )
}

fn too_large_error() -> VideoError {
    VideoError::Other(
        "直链视频超过 1 GiB 上限，已停止下载；请改用其它来源，或先把文件下载到本地再导入。"
            .to_string(),
    )
}

fn non_video_error() -> VideoError {
    VideoError::Other(
        "直链内容不是可识别的视频文件（容器格式不受支持或响应异常），已停止下载。".to_string(),
    )
}

/// 首批字节校验：先拒绝明显是错误页的文本前缀，再要求常见容器魔数。
fn validate_direct_prelude(part: &Path, prelude: &[u8]) -> Result<(), VideoError> {
    if has_text_prefix(prelude) {
        let _ = std::fs::remove_file(part);
        return Err(error_page_error());
    }
    if !has_media_magic(prelude) {
        let _ = std::fs::remove_file(part);
        return Err(non_video_error());
    }
    Ok(())
}

/// 错误页文本前缀（忽略前导空白与大小写）：HTML / XML / JSON。
fn has_text_prefix(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(64)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start().to_ascii_lowercase();
    trimmed.starts_with("<!doctype")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<?xml")
        || trimmed.starts_with('{')
}

/// 常见视频容器魔数：MP4/MOV 顶层 box 类型、EBML（WebM/MKV）、FLV、RIFF（AVI）、MPEG-TS。
fn has_media_magic(bytes: &[u8]) -> bool {
    if bytes.len() >= 8 && matches!(&bytes[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free") {
        return true;
    }
    bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
        || bytes.starts_with(b"FLV")
        || bytes.starts_with(b"RIFF")
        || bytes.first().is_some_and(|byte| *byte == 0x47)
}

/// Cookie 同站保护（仅旧 cookie_header 兜底用）：目标主机与来源页主机相等或是其子域。
fn cookie_allowed_for_url(url: &str, page_url: Option<&str>) -> bool {
    // 登录 Cookie 只能发往 https：HTTPS→HTTP 降级或 http 直链一律不发。
    let target = match url::Url::parse(url.trim()) {
        Ok(parsed) if parsed.scheme() == "https" => parsed,
        _ => return false,
    };
    let target_host = match target.host_str().map(|host| host.to_ascii_lowercase()) {
        Some(host) => host,
        None => return false,
    };
    let page_host = match page_url.and_then(url_host) {
        Some(host) => host,
        None => return false,
    };
    target_host == page_host || target_host.ends_with(&format!(".{page_host}"))
}

fn url_host(url: &str) -> Option<String> {
    url::Url::parse(url.trim())
        .ok()?
        .host_str()
        .map(|host| host.to_ascii_lowercase())
}

/// 重定向目标解析：支持相对地址，最终只允许 http(s)。
fn resolve_redirect(base: &str, location: &str) -> Result<String, VideoError> {
    let base = url::Url::parse(base)
        .map_err(|_| VideoError::Network("重定向地址无效".to_string()))?;
    let next = base
        .join(location.trim())
        .map_err(|_| VideoError::Network("重定向地址无效".to_string()))?;
    if !matches!(next.scheme(), "http" | "https") {
        return Err(VideoError::Network("重定向到不支持的协议".to_string()));
    }
    let next = next.to_string();
    ensure_public_media_url(&next)?;
    Ok(next)
}

/// HTTP 状态码 → 用户可行动的错误分类：401/403 视为需要登录，404/410 视为链接可能失效。
fn direct_status_error(status: u16) -> VideoError {
    match status {
        401 | 403 => VideoError::LoginRequired(format!("HTTP {status}")),
        404 | 410 => VideoError::LinkExpired(format!("HTTP {status}")),
        _ => VideoError::Network(format!("HTTP {status}")),
    }
}

/// 网络类失败退避重试；其余错误（DRM / 会员 / 取消 / 其它）原样立即返回。
fn run_with_retry<T>(
    retry: &DownloadRetry,
    cancel: &AtomicBool,
    sleeper: &mut dyn FnMut(Duration),
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
    mut fetch: impl FnMut(&mut dyn FnMut(VideoDownloadEvent)) -> Result<T, VideoError>,
) -> Result<T, VideoError> {
    let attempts = retry.attempts.max(1);
    let mut attempt = 1u32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(VideoError::Cancelled);
        }
        match fetch(on_progress) {
            Ok(value) => return Ok(value),
            Err(error) if matches!(error, VideoError::Network(_)) && attempt < attempts => {
                let wait = retry
                    .backoff
                    .get((attempt - 1) as usize)
                    .copied()
                    .unwrap_or(Duration::from_secs(2));
                attempt += 1;
                on_progress(VideoDownloadEvent::Retry {
                    attempt,
                    reason: error.to_string(),
                });
                sleeper(wait);
            }
            Err(error) => return Err(error),
        }
    }
}

/// 单进程 yt-dlp：解析 + 下载 + 合流一次完成，`--write-info-json` 顺带落元数据。
///
/// 不再先跑 `-J` 探测：直播 / 未开播由 `--match-filter` 在解析内拒绝，
/// 时长 / 尺寸 / 体量从 info json 读取，省掉一次完整的冷启动。
fn run_ytdlp(
    tools: &VideoToolset,
    target_url: &str,
    workdir: &Path,
    cookie_path: Option<&Path>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<PathBuf, VideoError> {
    let output_template = workdir.join("dl.%(ext)s");
    let mut command = crate::util::child_command(&tools.yt_dlp);
    command.args([
        "--no-playlist",
        "--newline",
        "--no-colors",
        "--no-mtime",
        "--match-filter",
        MATCH_FILTER,
        "--write-info-json",
        // 分片并发与网络重试：单进程内一次跑完，外层退避只管整段失败。
        "--concurrent-fragments",
        "6",
        "--retries",
        "2",
        "--fragment-retries",
        "3",
        "--socket-timeout",
        "15",
        "--postprocessor-args",
        MERGER_ARGS,
        "--progress-template",
        PROGRESS_TEMPLATE,
        "-f",
        FORMAT_SELECTOR,
        "--merge-output-format",
        "mp4",
    ]);
    if let Some(proxy) = crate::net::ytdlp_proxy() {
        command.args(["--proxy", &proxy]);
    }
    if let Some(dir) = tools.ffmpeg.parent() {
        command.arg("--ffmpeg-location").arg(dir);
    }
    if let Some(cookie_path) = cookie_path {
        command.arg("--cookies").arg(cookie_path);
    }
    command
        .arg("-o")
        .arg(&output_template)
        .arg(target_url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 yt-dlp：{error}")))?;

    // stderr 单独线程收集：失败分类要用完整输出，又不能让管道写满阻塞子进程。
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => text.push_str(&String::from_utf8_lossy(&buf)),
                }
            }
            text
        })
    });
    // stdout 也放线程里读：主循环用 recv_timeout 高频轮询取消旗标。
    let (tx, rx) = mpsc::channel::<String>();
    let stdout_handle = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        })
    });

    let mut cancelled = false;
    // `--match-filter` 命中时 yt-dlp 往 stdout 打 skip 行、以 0 退出且不产出文件；
    // 必须单独记住，否则会被当成「下载完成但没找到视频文件」。
    let mut filter_rejected = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            kill_process_tree(&mut child);
            break;
        }
        match rx.recv_timeout(CANCEL_POLL_INTERVAL) {
            Ok(line) => {
                if line.to_ascii_lowercase().contains("does not pass filter") {
                    filter_rejected = true;
                }
                if let Some(sample) = parse_progress_line(&line) {
                    on_progress(VideoDownloadEvent::Progress {
                        downloaded: sample.downloaded,
                        total: sample.total,
                        speed_bps: sample.speed_bps,
                    });
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if !cancelled {
        // 输出线程已结束时子进程也可能还没退干净：继续轮询取消，直到退出。
        loop {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                kill_process_tree(&mut child);
                break;
            }
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => std::thread::sleep(CANCEL_POLL_INTERVAL),
                Err(_) => break,
            }
        }
    }
    if let Some(handle) = stdout_handle {
        let _ = handle.join();
    }
    let status = child
        .wait()
        .map_err(|error| VideoError::Other(format!("等待 yt-dlp 失败：{error}")))?;
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if cancelled {
        return Err(VideoError::Cancelled);
    }
    if !status.success() {
        return Err(classify_stderr(&stderr));
    }
    match find_downloaded(workdir) {
        Ok(path) => Ok(path),
        Err(error) => {
            let filter_rejected =
                filter_rejected || stderr.to_ascii_lowercase().contains("does not pass filter");
            let info_live = info_json_is_live(&workdir.join("dl.info.json"));
            if filter_rejected || info_live {
                Err(VideoError::Unsupported(
                    "暂不支持下载直播或未开播内容".to_string(),
                ))
            } else {
                Err(error)
            }
        }
    }
}

/// info json 标记直播 / 未开播：部分站点过滤后仍会留下元数据文件。
fn info_json_is_live(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(info) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    info.get("is_live")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || matches!(
            info.get("live_status").and_then(Value::as_str),
            Some("is_live") | Some("is_upcoming")
        )
}

/// 杀掉子进程及其后代（yt-dlp 合流时会再派生 ffmpeg）。
fn kill_process_tree(child: &mut std::process::Child) {
    let pid = child.id().to_string();
    #[cfg(unix)]
    {
        let _ = crate::util::child_command("pkill")
            .args(["-TERM", "-P", &pid])
            .status();
    }
    #[cfg(windows)]
    {
        let _ = crate::util::child_command("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 解析一行 yt-dlp 进度输出。
///
/// 新模板形如 `FULLFOLD_PROG 123456 789000 NA 1048576.5`（估计总量 / 精确总量 / 速度）；
/// `NA` 表示该字段当前不可用。没有哨兵的行（`[download] 42.3% ...` 等旧格式）
/// 一律忽略——回归：旧代码把 `download:` 当行首前缀嗅探，进度永远是 0。
pub(crate) fn parse_progress_line(line: &str) -> Option<ProgressSample> {
    let rest = line.split(PROGRESS_MARKER).nth(1)?.trim();
    let mut parts = rest.split_whitespace();
    let downloaded = parts.next().and_then(|value| value.parse::<u64>().ok())?;
    let total_estimate = parts.next().and_then(|value| value.parse::<u64>().ok());
    let total_exact = parts.next().and_then(|value| value.parse::<u64>().ok());
    let speed_bps = parts
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value as u64);
    Some(ProgressSample {
        downloaded,
        total: total_exact.or(total_estimate),
        speed_bps,
    })
}

/// 一行进度样本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgressSample {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: Option<u64>,
}

/// 读取 `--write-info-json` 的元数据；缺失或损坏时返回默认值（探测会补尺寸/时长）。
fn read_info_json(path: &Path) -> MediaInfo {
    let Ok(bytes) = std::fs::read(path) else {
        return MediaInfo::default();
    };
    let Ok(info) = serde_json::from_slice::<Value>(&bytes) else {
        return MediaInfo::default();
    };
    let duration_ms = info
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64)
        .unwrap_or(0);
    let top_u32 = |key: &str| {
        info.get(key)
            .and_then(Value::as_u64)
            .map(|value| value.min(u32::MAX as u64) as u32)
            .unwrap_or(0)
    };
    MediaInfo {
        duration_ms,
        width: top_u32("width"),
        height: top_u32("height"),
        bytes: info
            .get("filesize")
            .and_then(Value::as_u64)
            .or_else(|| info.get("filesize_approx").and_then(Value::as_u64)),
        from_info_json: true,
    }
}

/// 在工作区里找 yt-dlp 的最终产物（忽略 `.part` / `.ytdl` / `.info.json`）。
fn find_downloaded(workdir: &Path) -> Result<PathBuf, VideoError> {
    let entries = std::fs::read_dir(workdir)
        .map_err(|error| VideoError::Other(format!("读取下载目录失败：{error}")))?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("dl.")
                            && !name.ends_with(".part")
                            && !name.ends_with(".ytdl")
                            && !name.ends_with(".info.json")
                    })
        })
        .collect();
    candidates.sort();
    candidates.pop().ok_or_else(|| {
        VideoError::Other("下载完成但没有找到视频文件".to_string())
    })
}

/// 媒体编码信息（探测结果）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MediaCaps {
    /// 容器是否为 mp4 系。
    pub container_mp4: bool,
    /// 视频编码名（小写）。
    pub video: Vec<String>,
    /// 音频编码名（小写）。
    pub audio: Vec<String>,
    /// 视频宽；未知为 0。
    pub width: u32,
    /// 视频高；未知为 0。
    pub height: u32,
    /// 时长（毫秒）；未知为 0。
    pub duration_ms: u64,
}

impl MediaCaps {
    /// 可播放口径：mp4 容器 + H.264（macOS 上 HEVC 亦原生可播）+（有音频时必须 AAC）。
    pub(crate) fn compliant(&self) -> bool {
        let video_ok = self
            .video
            .iter()
            .any(|codec| codec == "h264" || (cfg!(target_os = "macos") && codec == "hevc"));
        self.container_mp4
            && video_ok
            && (self.audio.is_empty() || self.audio.iter().any(|codec| codec == "aac"))
    }
}

/// 探测媒体编码与尺寸：ffprobe 存在就用 JSON；不存在时降级到 `ffmpeg -i` 解析 stderr。
fn probe_media(tools: &VideoToolset, file: &Path) -> Result<MediaCaps, VideoError> {
    if let Some(ffprobe) = ffprobe_beside(&tools.ffmpeg) {
        let output = crate::util::child_command(&ffprobe)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_streams",
                "-show_format",
            ])
            .arg(file)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| VideoError::Other(format!("无法启动 ffprobe：{error}")))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        return parse_probe_json(&stdout).ok_or_else(|| {
            VideoError::Other(format!(
                "无法解析 ffprobe 输出：{}",
                first_line(&String::from_utf8_lossy(&output.stderr))
            ))
        });
    }
    let output = crate::util::child_command(&tools.ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 ffmpeg：{error}")))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_ffmpeg_info(&stderr).ok_or_else(|| {
        VideoError::Other(format!("无法识别媒体编码：{}", first_line(&stderr)))
    })
}

fn first_line(text: &str) -> String {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("无输出")
        .trim()
        .to_string()
}

/// 同目录的 ffprobe（正式安装只解出 ffmpeg，届时走 ffmpeg 降级）。
fn ffprobe_beside(ffmpeg: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    ffmpeg
        .parent()
        .map(|dir| dir.join(name))
        .filter(|path| path.is_file())
}

/// 读取视频流旋转角：优先 `side_data_list[].rotation`（Display Matrix），
/// 旧容器退回 `tags.rotate`；无法解析按 0 处理。
fn stream_rotation_degrees(stream: &Value) -> i32 {
    fn as_degrees(value: &Value) -> Option<i32> {
        value
            .as_i64()
            .map(|value| value as i32)
            .or_else(|| {
                value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .map(|value| value.round() as i32)
            })
            .or_else(|| {
                value
                    .as_str()
                    .and_then(|text| text.trim().parse::<f64>().ok())
                    .filter(|value| value.is_finite())
                    .map(|value| value.round() as i32)
            })
    }
    if let Some(items) = stream.get("side_data_list").and_then(Value::as_array) {
        for item in items {
            if let Some(rotation) = item.get("rotation").and_then(as_degrees) {
                return rotation;
            }
        }
    }
    stream
        .get("tags")
        .and_then(|tags| tags.get("rotate"))
        .and_then(as_degrees)
        .unwrap_or(0)
}

/// 编码像素宽高 + 旋转元数据 → 实际显示宽高（90°/270° 交换宽高）。
fn oriented_display_size(width: u32, height: u32, rotation: i32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (0, 0);
    }
    if rotation.rem_euclid(180) == 90 {
        (height, width)
    } else {
        (width, height)
    }
}

/// 解析 `ffprobe -print_format json -show_streams -show_format` 输出。
pub(crate) fn parse_probe_json(stdout: &str) -> Option<MediaCaps> {
    let value: Value = serde_json::from_str(stdout.trim()).ok()?;
    let streams = value.get("streams")?.as_array()?;
    let mut caps = MediaCaps::default();
    for stream in streams {
        let kind = stream.get("codec_type").and_then(Value::as_str).unwrap_or("");
        let codec = stream
            .get("codec_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        match kind {
            "video" => {
                let width = stream
                    .get("width")
                    .and_then(Value::as_u64)
                    .map(|value| value.min(u32::MAX as u64) as u32)
                    .unwrap_or(0);
                let height = stream
                    .get("height")
                    .and_then(Value::as_u64)
                    .map(|value| value.min(u32::MAX as u64) as u32)
                    .unwrap_or(0);
                let rotation = stream_rotation_degrees(stream);
                let (display_w, display_h) = oriented_display_size(width, height, rotation);
                if caps.width == 0 && caps.height == 0 && display_w > 0 && display_h > 0 {
                    caps.width = display_w;
                    caps.height = display_h;
                }
                caps.video.push(codec);
            }
            "audio" => caps.audio.push(codec),
            _ => {}
        }
    }
    let format = value.get("format");
    let format_name = format
        .and_then(|format| format.get("format_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    caps.container_mp4 = format_name.split(',').any(|name| name.trim() == "mp4");
    caps.duration_ms = format
        .and_then(|format| format.get("duration"))
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64)
        .unwrap_or(0);
    Some(caps)
}

/// 解析 `ffmpeg -i` 的 stderr：容器取 `Input #0, <names>, from` 行，编码取
/// `Video:` / `Audio:` 后的第一个标识，尺寸取 `1280x720`，时长取 `Duration:`。
pub(crate) fn parse_ffmpeg_info(stderr: &str) -> Option<MediaCaps> {
    let mut caps = MediaCaps::default();
    let mut saw_input = false;
    let mut rotation = 0;
    for line in stderr.lines() {
        if let Some(degrees) = rotation_in_ffmpeg_line(line) {
            rotation = degrees;
        }
        if let Some(rest) = line.trim_start().strip_prefix("Input #") {
            if let Some((_, after)) = rest.split_once(", ")
                && let Some(names) = after.split(", from").next()
            {
                saw_input = true;
                caps.container_mp4 = names.split(',').any(|name| name.trim() == "mp4");
            }
            continue;
        }
        if let Some(rest) = line.trim_start().strip_prefix("Duration:") {
            caps.duration_ms = parse_ffmpeg_duration(rest).unwrap_or(0);
            continue;
        }
        if let Some(codec) = codec_after(line, "Video: ") {
            if caps.width == 0
                && let Some((width, height)) = resolution_in(line)
            {
                caps.width = width;
                caps.height = height;
            }
            caps.video.push(codec);
        }
        if let Some(codec) = codec_after(line, "Audio: ") {
            caps.audio.push(codec);
        }
    }
    if !saw_input {
        return None;
    }
    let (width, height) = oriented_display_size(caps.width, caps.height, rotation);
    caps.width = width;
    caps.height = height;
    Some(caps)
}

/// 解析 `ffmpeg -i` stderr 里的 `displaymatrix: rotation of -90.00 degrees`。
fn rotation_in_ffmpeg_line(line: &str) -> Option<i32> {
    let rest = line.split("rotation of ").nth(1)?;
    let token = rest.split_whitespace().next()?;
    let value = token.parse::<f64>().ok()?;
    value.is_finite().then(|| value.round() as i32)
}

/// `Duration: 00:00:10.00, start: ...` → 毫秒。
fn parse_ffmpeg_duration(rest: &str) -> Option<u64> {
    let stamp = rest.trim().split(',').next()?.trim();
    let mut parts = stamp.split(':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some(((hours * 3600 + minutes * 60) as f64 * 1000.0 + seconds * 1000.0).round() as u64)
}

/// 从 `... yuv420p, 1280x720 [SAR ...]` 里取分辨率。
fn resolution_in(line: &str) -> Option<(u32, u32)> {
    for token in line.split(|ch: char| ch.is_whitespace() || ch == ',') {
        let Some((width, height)) = token.split_once('x') else {
            continue;
        };
        if let (Ok(width), Ok(height)) = (width.parse::<u32>(), height.parse::<u32>())
            && width > 0
            && height > 0
        {
            return Some((width, height));
        }
    }
    None
}

/// 取 `marker` 后的编码标识，如 `Video: h264 (High) (avc1 ...)` → `h264`。
fn codec_after(line: &str, marker: &str) -> Option<String> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let token = rest
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ','))
        .next()?
        .trim()
        .to_ascii_lowercase();
    (!token.is_empty()).then_some(token)
}

/// 跑一次 ffmpeg（`extra` 为编解码相关参数），输出 mp4 到 `output`；可随时取消。
fn run_ffmpeg(
    tools: &VideoToolset,
    input: &Path,
    output: &Path,
    extra: &[&str],
    label: &str,
    cancel: &AtomicBool,
) -> Result<(), VideoError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    let mut child = crate::util::child_command(&tools.ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(input)
        .args(extra)
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(output)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 ffmpeg：{error}")))?;
    let stderr_handle = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = std::io::Read::read_to_string(&mut stderr, &mut text);
            text
        })
    });
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            kill_process_tree(&mut child);
            let _ = std::fs::remove_file(output);
            return Err(VideoError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(CANCEL_POLL_INTERVAL),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(VideoError::Other(format!("等待 ffmpeg 失败：{error}")));
            }
        }
    };
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let _ = std::fs::remove_file(output);
        let message = stderr
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("ffmpeg 执行失败")
            .trim()
            .to_string();
        return Err(VideoError::Other(format!("{label}失败：{message}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    // ---- 编码探测 ----------------------------------------------------------

    const FFPROBE_H264_AAC: &str = r#"{
        "streams": [
            {"codec_type": "video", "codec_name": "h264", "width": 1280, "height": 720},
            {"codec_type": "audio", "codec_name": "aac"}
        ],
        "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "10.5"}
    }"#;

    const FFPROBE_AV1_OPUS: &str = r#"{
        "streams": [
            {"codec_type": "video", "codec_name": "av1", "width": 640, "height": 360},
            {"codec_type": "audio", "codec_name": "opus"}
        ],
        "format": {"format_name": "matroska,webm"}
    }"#;

    #[test]
    fn avc1_and_mp4a_are_preferred_in_format_selector() {
        assert!(FORMAT_SELECTOR.starts_with("bv*[vcodec^=avc1][ext=mp4]+ba[acodec^=mp4a]"));
        assert!(FORMAT_SELECTOR.contains("[vcodec^=avc1]"));
        assert!(FORMAT_SELECTOR.contains("[acodec^=mp4a]"));
        // 兜底必须保留，否则无 AVC 源会直接失败而不是走转码修正。
        assert!(FORMAT_SELECTOR.ends_with("/bv*+ba/b"));
    }

    #[test]
    fn progress_template_carries_marker_and_speed() {
        // 回归：旧模板 `download:%(…` 的 `download:` 是类型前缀，会被 yt-dlp 吞掉，
        // 解析端 strip_prefix("download:") 永远失败 → 进度恒为 0 B。
        assert!(PROGRESS_TEMPLATE.starts_with("download:FULLFOLD_PROG "));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.downloaded_bytes)s"));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.total_bytes_estimate)s"));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.total_bytes)s"));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.speed)s"), "必须带实时速度");
    }

    #[test]
    fn progress_parser_ignores_old_format_and_reads_new_marker() {
        // 旧实现只看行首 `download:`：真实输出没有它，必须被判红。
        assert_eq!(parse_progress_line("1234 5678 NA"), None);
        assert_eq!(parse_progress_line("[download]  42.3% of 10MiB"), None);

        // 新模板：估计总量缺失时用精确总量兜底；速度可缺省。
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 5678 NA 900.5"),
            Some(ProgressSample { downloaded: 1234, total: Some(5678), speed_bps: Some(900) })
        );
        // 精确总量与估计总量同时存在时，精确值优先。
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 1111 2222 NA"),
            Some(ProgressSample { downloaded: 1234, total: Some(2222), speed_bps: None })
        );
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 NA 4321 NA"),
            Some(ProgressSample { downloaded: 1234, total: Some(4321), speed_bps: None })
        );
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 NA NA"),
            Some(ProgressSample { downloaded: 1234, total: None, speed_bps: None })
        );
        // 已下载字节是 `NA`（尚未开始）时不给 UI 喂坏数据。
        assert_eq!(parse_progress_line("FULLFOLD_PROG NA NA NA NA"), None);
        assert_eq!(parse_progress_line(""), None);
    }

    #[test]
    fn retry_policy_defaults_to_three_attempts_and_direct_retries_once() {
        let retry = DownloadRetry::default();
        assert_eq!(retry.attempts, 3);
        assert_eq!(
            retry.backoff,
            vec![
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
            ]
        );
        let direct = DownloadRetry::direct();
        assert_eq!(direct.attempts, 2, "直链失败要尽快回退 yt-dlp");
    }

    #[test]
    fn probe_json_accepts_h264_aac_mp4_with_dimensions() {
        let caps = parse_probe_json(FFPROBE_H264_AAC).expect("样本必须可解析");
        assert!(caps.compliant());
        assert_eq!(caps.video, vec!["h264"]);
        assert_eq!(caps.audio, vec!["aac"]);
        assert_eq!((caps.width, caps.height), (1280, 720));
        assert_eq!(caps.duration_ms, 10_500);
    }

    #[test]
    fn probe_json_rejects_av1_opus_webm() {
        let caps = parse_probe_json(FFPROBE_AV1_OPUS).expect("样本必须可解析");
        assert!(!caps.compliant());
        assert!(!caps.container_mp4);
        assert_eq!(caps.video, vec!["av1"]);
    }

    #[test]
    fn probe_json_accepts_h264_without_audio_track() {
        let sample = r#"{
            "streams": [{"codec_type": "video", "codec_name": "h264"}],
            "format": {"format_name": "mov,mp4"}
        }"#;
        let caps = parse_probe_json(sample).unwrap();
        assert!(caps.compliant(), "无音轨的 H.264 视频仍可播放");
    }

    #[test]
    fn ffmpeg_info_parser_reads_container_streams_dimensions_and_duration() {
        let sample = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'C:\\tmp\\x.mp4':
  Metadata:
    encoder         : Lavf61.1.100
  Duration: 00:00:10.50, start: 0.000000, bitrate: 1200 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709), 1280x720 [SAR 1:1 DAR 16:9], 30 fps
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706d), 48000 Hz, stereo, fltp, 128 kb/s
At least one output file must be specified
";
        let caps = parse_ffmpeg_info(sample).expect("ffmpeg 输出必须可解析");
        assert!(caps.container_mp4);
        assert_eq!(caps.video, vec!["h264"]);
        assert_eq!(caps.audio, vec!["aac"]);
        assert!(caps.compliant());
        assert_eq!((caps.width, caps.height), (1280, 720));
        assert_eq!(caps.duration_ms, 10_500);
    }

    #[test]
    fn ffmpeg_info_parser_flags_hevc_and_webm_as_non_compliant_off_macos() {
        let sample = "\
Input #0, matroska,webm, from 'x.webm':
  Stream #0:0: Video: hevc (Main), yuv420p, 640x360, 25 fps
  Stream #0:1: Audio: opus, 48000 Hz, stereo
";
        let caps = parse_ffmpeg_info(sample).unwrap();
        assert_eq!(caps.video, vec!["hevc"]);
        assert_eq!(caps.audio, vec!["opus"]);
        // macOS 原生可播 HEVC，其它平台必须转码。
        assert!(!caps.compliant(), "webm 容器永远不合规");
    }

    #[test]
    fn ffmpeg_info_parser_rejects_unrecognized_output() {
        assert!(parse_ffmpeg_info("random noise\nwithout input line").is_none());
    }

    #[test]
    fn probe_json_applies_stream_rotation_to_display_dimensions() {
        let side_data = r#"{
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 1920,
                    "height": 1080,
                    "side_data_list": [{"side_data_type": "Display Matrix", "rotation": -90}]
                }
            ],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "5.0"}
        }"#;
        let caps = parse_probe_json(side_data).expect("旋转样本必须可解析");
        assert_eq!((caps.width, caps.height), (1080, 1920), "竖拍旋转 90° 应交换显示宽高");

        let tag_rotate = r#"{
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 1920,
                    "height": 1080,
                    "tags": {"rotate": "270"}
                }
            ],
            "format": {"format_name": "mov,mp4"}
        }"#;
        let caps = parse_probe_json(tag_rotate).unwrap();
        assert_eq!((caps.width, caps.height), (1080, 1920));
    }

    #[test]
    fn ffmpeg_info_parser_applies_display_rotation() {
        let sample = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'x.mp4':
  Duration: 00:00:05.00, start: 0.000000, bitrate: 1000 kb/s
  Stream #0:0: Video: h264 (High), yuv420p, 1920x1080, 30 fps
  Side data:
    displaymatrix: rotation of -90.00 degrees
  Stream #0:1: Audio: aac (LC), 48000 Hz, stereo
At least one output file must be specified
";
        let caps = parse_ffmpeg_info(sample).expect("ffmpeg 旋转输出必须可解析");
        assert_eq!((caps.width, caps.height), (1080, 1920));
    }

    fn bin_name(stem: &str) -> String {
        if cfg!(windows) {
            format!("{stem}.exe")
        } else {
            stem.to_string()
        }
    }

    #[test]
    fn ffprobe_beside_requires_the_binary_and_degrades_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join(bin_name("ffmpeg"));
        std::fs::write(&ffmpeg, b"fake").unwrap();
        assert_eq!(ffprobe_beside(&ffmpeg), None, "只有 ffmpeg 时必须降级");
        let ffprobe = dir.path().join(bin_name("ffprobe"));
        std::fs::write(&ffprobe, b"fake").unwrap();
        assert_eq!(ffprobe_beside(&ffmpeg), Some(ffprobe));
    }

    #[test]
    fn find_downloaded_ignores_part_ytdl_and_info_json() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("dl.mp4.part"), b"partial").unwrap();
        std::fs::write(dir.path().join("dl.ytdl"), b"{}").unwrap();
        std::fs::write(dir.path().join("dl.info.json"), b"{}").unwrap();
        assert!(find_downloaded(dir.path()).is_err(), "只有中间文件不算下载完成");
        std::fs::write(dir.path().join("dl.mp4"), b"final").unwrap();
        assert_eq!(find_downloaded(dir.path()).unwrap(), dir.path().join("dl.mp4"));
    }

    // ---- 退避重试（本地 mock 服务器） --------------------------------------

    #[derive(Clone)]
    enum ScriptAction {
        Serve,
        Fail500,
        CloseMidway,
        /// 302 重定向到给定地址（跨域 Cookie 保护的测试入口）。
        Redirect(String),
        /// 200 但带指定 Content-Type（错误页 / 文本响应测试入口）。
        ServeTyped(&'static str),
        /// 200 且 Content-Length 谎报超过 1 GiB（超限测试入口），不发送正文。
        HugeLength,
    }

    /// 极简 HTTP 服务：按脚本逐连接应答；Serve 支持 Range，并记录每个请求头。
    struct TestServer {
        addr: String,
        hits: Arc<AtomicUsize>,
        ranges: Arc<std::sync::Mutex<Vec<Option<String>>>>,
        heads: Arc<std::sync::Mutex<Vec<String>>>,
        shutdown: Arc<AtomicUsize>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    fn spawn_server(script: Vec<ScriptAction>, body: Vec<u8>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let ranges = Arc::new(std::sync::Mutex::new(Vec::new()));
        let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicUsize::new(0));
        let hits2 = hits.clone();
        let ranges2 = ranges.clone();
        let heads2 = heads.clone();
        let shutdown2 = shutdown.clone();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if shutdown2.load(Ordering::Relaxed) != 0 {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let index = hits2.fetch_add(1, Ordering::Relaxed);
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let head = String::from_utf8_lossy(&request[..n]).to_string();
                let range = head.lines().find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("range:")
                        .map(|value| value.trim().to_string())
                });
                ranges2.lock().unwrap().push(range.clone());
                heads2.lock().unwrap().push(head.clone());
                let action = script.get(index).cloned().unwrap_or(ScriptAction::Serve);
                match action {
                    ScriptAction::Redirect(location) => {
                        let _ = stream.write_all(
                            format!(
                                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            )
                            .as_bytes(),
                        );
                    }
                    ScriptAction::ServeTyped(content_type) => {
                        let _ = stream.write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .as_bytes(),
                        );
                        let _ = stream.write_all(&body);
                    }
                    ScriptAction::HugeLength => {
                        let _ = stream.write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                MAX_DIRECT_VIDEO_BYTES + 1
                            )
                            .as_bytes(),
                        );
                    }
                    ScriptAction::Fail500 => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    ScriptAction::CloseMidway => {
                        let _ = stream.write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .as_bytes(),
                        );
                        let _ = stream.write_all(&body[..body.len() / 3]);
                    }
                    ScriptAction::Serve => {
                        let start = range
                            .and_then(|value| value.strip_prefix("bytes=").map(str::to_string))
                            .and_then(|value| value.trim_end_matches('-').parse::<usize>().ok())
                            .unwrap_or(0)
                            .min(body.len());
                        let slice = &body[start..];
                        if start > 0 {
                            let _ = stream.write_all(
                                format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                                    slice.len(),
                                    start,
                                    body.len() - 1,
                                    body.len()
                                )
                                .as_bytes(),
                            );
                        } else {
                            let _ = stream.write_all(
                                format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    slice.len()
                                )
                                .as_bytes(),
                            );
                        }
                        let _ = stream.write_all(slice);
                    }
                }
                let _ = stream.flush();
            }
        });
        TestServer {
            addr,
            hits,
            ranges,
            heads,
            shutdown,
            handle: Some(handle),
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.store(1, Ordering::Relaxed);
            // 唤醒阻塞中的 accept。
            let _ = std::net::TcpStream::connect(self.addr.trim_start_matches("http://"));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    /// 测试用「单次尝试」：把 URL 续传到 `.part`（模拟 yt-dlp 的断点续传）。
    fn fetch_to_part(part: &Path, url: &str) -> Result<PathBuf, VideoError> {
        let start = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
        let agent = ureq::AgentBuilder::new().build();
        let mut request = agent.get(url);
        if start > 0 {
            request = request.set("Range", &format!("bytes={start}-"));
        }
        let response = request
            .call()
            .map_err(|error| VideoError::Network(format!("请求失败：{error}")))?;
        let status = response.status();
        let content_len = response
            .header("Content-Length")
            .and_then(|value| value.parse::<u64>().ok());
        let (mut file, mut downloaded) = if status == 206 && start > 0 {
            let file = std::fs::OpenOptions::new()
                .append(true)
                .open(part)
                .map_err(|error| VideoError::Other(format!("打开临时文件失败：{error}")))?;
            (file, start)
        } else {
            let file = std::fs::File::create(part)
                .map_err(|error| VideoError::Other(format!("创建临时文件失败：{error}")))?;
            (file, 0)
        };
        let mut reader = response.into_reader();
        let mut buf = vec![0u8; 1024];
        loop {
            let read = reader
                .read(&mut buf)
                .map_err(|error| VideoError::Network(format!("下载中断：{error}")))?;
            if read == 0 {
                break;
            }
            file.write_all(&buf[..read])
                .map_err(|error| VideoError::Other(format!("写入临时文件失败：{error}")))?;
            downloaded += read as u64;
        }
        file.flush().ok();
        if let Some(expected) = content_len
            && status == 200
            && downloaded < expected
        {
            return Err(VideoError::Network(format!(
                "下载不完整：{downloaded}/{expected} 字节"
            )));
        }
        Ok(part.to_path_buf())
    }

    #[test]
    fn retries_network_failures_with_backoff_and_resumes_part() {
        let body = b"0123456789abcdefghijklmnopqrstuvwxyz".repeat(40);
        let server = spawn_server(
            vec![
                ScriptAction::CloseMidway,
                ScriptAction::CloseMidway,
                ScriptAction::Serve,
            ],
            body.clone(),
        );
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("dl.part");
        let cancel = AtomicBool::new(false);
        let mut sleeps: Vec<Duration> = Vec::new();
        let mut events: Vec<VideoDownloadEvent> = Vec::new();
        let policy = DownloadRetry::default();
        let result = run_with_retry(
            &policy,
            &cancel,
            &mut |wait| sleeps.push(wait),
            &mut |event| events.push(event),
            |_| fetch_to_part(&part, &server.addr),
        );
        let path = result.expect("前两次断流、第三次成功时必须成功");
        assert_eq!(path, part);
        assert_eq!(std::fs::read(&part).unwrap(), body, "续传必须拼回完整文件");
        assert_eq!(server.hits.load(Ordering::Relaxed), 3);
        assert_eq!(sleeps, vec![Duration::from_secs(2), Duration::from_secs(4)]);

        let retried: Vec<u32> = events
            .iter()
            .filter_map(|event| match event {
                VideoDownloadEvent::Retry { attempt, .. } => Some(*attempt),
                _ => None,
            })
            .collect();
        assert_eq!(retried, vec![2, 3], "每次重试都要上报下一次尝试序号");

        let ranges = server.ranges.lock().unwrap();
        assert!(ranges[0].is_none(), "首次尝试没有 Range");
        assert!(
            ranges[1]
                .as_deref()
                .is_some_and(|value| value.starts_with("bytes=")),
            "第二次尝试必须带 Range 续传：{ranges:?}"
        );
        assert!(
            ranges[2]
                .as_deref()
                .is_some_and(|value| value.starts_with("bytes=")),
            "第三次尝试必须带 Range 续传：{ranges:?}"
        );
    }

    #[test]
    fn exhausted_retries_fail_after_three_attempts_and_keep_part() {
        let body = b"x".repeat(3000);
        let server = spawn_server(
            vec![
                ScriptAction::CloseMidway,
                ScriptAction::Fail500,
                ScriptAction::CloseMidway,
            ],
            body,
        );
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("dl.part");
        let cancel = AtomicBool::new(false);
        let mut sleeps: Vec<Duration> = Vec::new();
        let policy = DownloadRetry::default();
        let result = run_with_retry(
            &policy,
            &cancel,
            &mut |wait| sleeps.push(wait),
            &mut |_| {},
            |_| fetch_to_part(&part, &server.addr),
        );
        assert!(matches!(&result, Err(VideoError::Network(_))), "{result:?}");
        assert_eq!(server.hits.load(Ordering::Relaxed), 3, "恰好尝试三次");
        assert_eq!(sleeps, vec![Duration::from_secs(2), Duration::from_secs(4)]);
        assert!(part.is_file(), "放弃后仍保留 .part 供下次续传");
        assert!(std::fs::metadata(&part).unwrap().len() > 0);
    }

    #[test]
    fn non_retryable_errors_fail_immediately_without_backoff() {
        let cancel = AtomicBool::new(false);
        let mut sleeps: Vec<Duration> = Vec::new();
        let mut calls = 0u32;
        let policy = DownloadRetry::default();
        let result: Result<(), VideoError> = run_with_retry(
            &policy,
            &cancel,
            &mut |wait| sleeps.push(wait),
            &mut |_| {},
            |_| {
                calls += 1;
                Err(VideoError::DrmProtected("DRM".to_string()))
            },
        );
        assert!(matches!(result, Err(VideoError::DrmProtected(_))));
        assert_eq!(calls, 1, "DRM 等不可重试错误只尝试一次");
        assert!(sleeps.is_empty());
    }

    // ---- 直链媒体下载 ------------------------------------------------------

    #[test]
    fn direct_status_error_marks_auth_gone_and_network() {
        assert!(matches!(direct_status_error(401), VideoError::LoginRequired(_)));
        assert!(matches!(direct_status_error(403), VideoError::LoginRequired(_)));
        assert!(matches!(direct_status_error(404), VideoError::LinkExpired(_)));
        assert!(matches!(direct_status_error(410), VideoError::LinkExpired(_)));
        assert!(matches!(direct_status_error(500), VideoError::Network(_)));
    }

    fn ebml_body(tail: usize) -> Vec<u8> {
        // WebM/MKV 的 EBML 魔数 + 填充，用于通过首批字节校验。
        let mut body = vec![0x1A, 0x45, 0xDF, 0xA3];
        body.extend(std::iter::repeat_n(0x42u8, tail));
        body
    }

    fn mp4_body(tail: usize) -> Vec<u8> {
        // 顶层 `ftyp` box：标准 MP4 魔数。
        let mut body = vec![0, 0, 0, 24];
        body.extend_from_slice(b"ftypisom");
        body.extend(std::iter::repeat_n(0u8, tail));
        body
    }

    #[test]
    fn direct_fetch_resumes_range_and_reports_real_bytes_and_speed() {
        let body = ebml_body(8_000);
        let server = spawn_server(
            vec![ScriptAction::CloseMidway, ScriptAction::Serve],
            body.clone(),
        );
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let mut events: Vec<VideoDownloadEvent> = Vec::new();
        let policy = DownloadRetry {
            attempts: 3,
            backoff: vec![Duration::ZERO, Duration::ZERO],
        };
        let path = run_with_retry(
            &policy,
            &cancel,
            &mut |_| {},
            &mut |event| events.push(event),
            |progress| {
                fetch_direct_to_part(&part, &server.addr, None, &[], None, &cancel, progress)
            },
        )
        .expect("首轮断流、续传第二轮必须成功");
        assert_eq!(std::fs::read(&path).unwrap(), body, "续传必须拼回完整文件");

        // 真实字节进度：单调递增，最终与总大小一致。
        let progresses: Vec<(u64, Option<u64>)> = events
            .iter()
            .filter_map(|event| match event {
                VideoDownloadEvent::Progress { downloaded, total, .. } => {
                    Some((*downloaded, *total))
                }
                _ => None,
            })
            .collect();
        assert!(progresses.len() >= 2, "长文件必须有多段进度");
        assert!(progresses.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        let last = progresses.last().unwrap();
        assert_eq!(last.0, body.len() as u64);
        assert_eq!(last.1, Some(body.len() as u64), "总大小来自真实响应头");

        let ranges = server.ranges.lock().unwrap();
        assert!(ranges[0].is_none(), "首次请求没有 Range");
        assert!(
            ranges[1]
                .as_deref()
                .is_some_and(|value| value.starts_with("bytes=")),
            "断流后必须带 Range 续传：{ranges:?}"
        );
    }

    #[test]
    fn direct_fetch_accepts_suffixless_url_with_mp4_magic() {
        // GitHub user-attachments 这类无后缀直链：只凭 Content-Type 与魔数判定。
        let body = mp4_body(4_000);
        let server = spawn_server(vec![ScriptAction::ServeTyped("video/mp4")], body.clone());
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let path = fetch_direct_to_part(
            &part,
            &format!("{}/user-attachments/assets/abc-123", server.addr),
            None,
            &[],
            None,
            &cancel,
            &mut |_| {},
        )
        .expect("无后缀直链必须能直连下载");
        assert_eq!(std::fs::read(path).unwrap(), body);
    }

    #[test]
    fn direct_fetch_cancel_stops_without_partial_data() {
        let body = b"c".repeat(4096);
        let server = spawn_server(vec![ScriptAction::Serve], body);
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let mut seen = 0u32;
        let result = fetch_direct_to_part(&part, &server.addr, None, &[], None, &cancel, &mut |_| {
            seen += 1;
            cancel.store(true, Ordering::Relaxed);
        });
        assert!(matches!(result, Err(VideoError::Cancelled)));
        assert!(seen >= 1);
        assert_eq!(
            std::fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0),
            0,
            "取消时不得把未完成数据当成最终产物"
        );
    }

    #[test]
    fn direct_fetch_rejects_html_and_json_error_pages_by_magic() {
        for body in [
            b"<!DOCTYPE html><html><body>login required</body></html>".to_vec(),
            b"  <html><body>blocked</body></html>".to_vec(),
            b"<?xml version=\"1.0\"?><error>gone</error>".to_vec(),
            b"{\"error\": \"expired\"}".to_vec(),
        ] {
            let server = spawn_server(vec![ScriptAction::Serve], body);
            let dir = tempfile::tempdir().unwrap();
            let part = dir.path().join("direct.raw");
            let cancel = AtomicBool::new(false);
            let error = fetch_direct_to_part(&part, &server.addr, None, &[], None, &cancel, &mut |_| {})
                .expect_err("错误页必须被拦截");
            assert!(
                matches!(error, VideoError::Other(ref message) if message.contains("网页")),
                "{error}"
            );
            assert!(!part.exists(), "错误页残片必须清理");
        }
    }

    #[test]
    fn direct_fetch_rejects_text_content_type_and_non_video_magic() {
        // 文本 Content-Type：即使字节碰巧像视频也要拦。
        let server = spawn_server(vec![ScriptAction::ServeTyped("text/plain")], ebml_body(256));
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let error = fetch_direct_to_part(&part, &server.addr, None, &[], None, &cancel, &mut |_| {})
            .expect_err("text/plain 必须被拦截");
        assert!(matches!(error, VideoError::Other(ref m) if m.contains("网页")), "{error}");
        assert!(!part.exists());

        // HLS 播放列表不是单文件视频：交给 yt-dlp 逐段合流。
        let server = spawn_server(
            vec![ScriptAction::ServeTyped("application/vnd.apple.mpegurl")],
            b"#EXTM3U\n#EXT-X-VERSION:3\n".to_vec(),
        );
        let part_hls = dir.path().join("direct-hls.raw");
        let error = fetch_direct_to_part(&part_hls, &server.addr, None, &[], None, &cancel, &mut |_| {})
            .expect_err("m3u8 必须回退 yt-dlp");
        assert!(matches!(error, VideoError::Other(ref m) if m.contains("视频")), "{error}");
        assert!(!part_hls.exists());

        // 普通文本前缀（非 HTML/XML/JSON）由容器魔数兜底拦截。
        let server = spawn_server(vec![ScriptAction::Serve], b"not a video payload at all".to_vec());
        let part2 = dir.path().join("direct2.raw");
        let error = fetch_direct_to_part(&part2, &server.addr, None, &[], None, &cancel, &mut |_| {})
            .expect_err("非视频内容必须被拦截");
        assert!(matches!(error, VideoError::Other(ref m) if m.contains("视频")), "{error}");
        assert!(!part2.exists());
    }

    #[test]
    fn direct_fetch_rejects_oversize_by_content_length() {
        let server = spawn_server(vec![ScriptAction::HugeLength], ebml_body(256));
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let error = fetch_direct_to_part(&part, &server.addr, None, &[], None, &cancel, &mut |_| {})
            .expect_err("超过 1 GiB 必须拒绝");
        assert!(matches!(error, VideoError::Other(ref m) if m.contains("1 GiB")), "{error}");
        assert!(!part.exists(), "超限残片必须清理");
    }

    fn structured(domain: &str, host_only: bool, path: &str, name: &str, value: &str) -> StructuredCookie {
        StructuredCookie {
            domain: domain.to_string(),
            host_only,
            path: path.to_string(),
            secure: false,
            expiration_date: None,
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn direct_fetch_matches_structured_cookies_per_hop() {
        let server = spawn_server(vec![ScriptAction::Serve], ebml_body(512));
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let host = server
            .addr
            .trim_start_matches("http://")
            .split(':')
            .next()
            .unwrap()
            .to_string();
        let cookies = vec![structured(&host, true, "/", "sid", "secret")];
        fetch_direct_to_part(
            &part,
            &format!("{}/clip", server.addr),
            Some(&format!("{}/post/1", server.addr)),
            &cookies,
            None,
            &cancel,
            &mut |_| {},
        )
        .expect("同主机结构化 Cookie 必须能下载");
        let heads = server.heads.lock().unwrap();
        assert!(
            heads[0].to_ascii_lowercase().contains("cookie: sid=secret"),
            "同主机必须携带结构化 Cookie：{heads:?}"
        );
    }

    #[test]
    fn legacy_cookie_is_never_sent_over_plain_http() {
        // HTTPS→HTTP 降级 / http 直链严禁发登录 Cookie（旧 cookie_header 无域信息）。
        let server = spawn_server(vec![ScriptAction::Serve], ebml_body(512));
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let page = format!("{}/post/1", server.addr);
        fetch_direct_to_part(
            &part,
            &format!("{}/clip.mp4", server.addr),
            Some(&page),
            &[],
            Some("auth=secret"),
            &cancel,
            &mut |_| {},
        )
        .expect("直链本身仍可匿名下载");
        let heads = server.heads.lock().unwrap();
        assert!(
            !heads[0].to_ascii_lowercase().contains("cookie:"),
            "http 直链不得携带登录 Cookie：{heads:?}"
        );
    }

    #[test]
    fn legacy_cookie_guard_requires_https_and_same_host() {
        assert!(cookie_allowed_for_url(
            "https://example.com/a",
            Some("https://example.com/p")
        ));
        assert!(cookie_allowed_for_url(
            "https://cdn.example.com/a",
            Some("https://example.com/p")
        ));
        assert!(
            !cookie_allowed_for_url("http://example.com/a", Some("https://example.com/p")),
            "HTTPS→HTTP 降级不得携带 Cookie"
        );
        assert!(!cookie_allowed_for_url(
            "https://evil.com/a",
            Some("https://example.com/p")
        ));
    }

    #[test]
    fn direct_fetch_rejects_private_targets_before_connecting() {
        for url in [
            "http://10.0.0.8/clip.mp4",
            "http://192.168.1.2/clip.mp4",
            "http://100.64.1.1/clip.mp4",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let part = dir.path().join("direct.raw");
            let cancel = AtomicBool::new(false);
            let error = fetch_direct_to_part(&part, url, None, &[], None, &cancel, &mut |_| {})
                .expect_err("内网 / CGNAT 直链必须拒绝");
            assert!(
                matches!(error, VideoError::Unsupported(ref message) if message.contains("公网")),
                "{url} => {error}"
            );
            assert!(!part.exists());
        }
    }

    #[test]
    fn redirect_to_private_address_is_rejected() {
        let error = resolve_redirect("https://example.com/a", "http://192.168.1.2/x.mp4")
            .expect_err("重定向到内网必须拒绝");
        assert!(matches!(error, VideoError::Unsupported(_)), "{error}");
        assert_eq!(
            resolve_redirect("https://example.com/a", "/b.mp4").unwrap(),
            "https://example.com/b.mp4"
        );
    }

    #[test]
    fn direct_fetch_strips_cookie_across_host_redirect() {
        let target = spawn_server(vec![ScriptAction::Serve], ebml_body(512));
        let target_port = target.addr.rsplit(':').next().unwrap().to_string();
        // localhost 与 127.0.0.1 指向同一台机器但主机名不同：正好检验跨域剥离。
        let redirect_to = format!("http://localhost:{target_port}/clip.mp4");
        let source = spawn_server(vec![ScriptAction::Redirect(redirect_to)], Vec::new());
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let page = format!("{}/post/1", source.addr);
        let host = source
            .addr
            .trim_start_matches("http://")
            .split(':')
            .next()
            .unwrap()
            .to_string();
        let cookies = vec![structured(&host, true, "/", "sid", "secret")];
        fetch_direct_to_part(
            &part,
            &format!("{}/clip.mp4", source.addr),
            Some(&page),
            &cookies,
            Some("auth=secret"),
            &cancel,
            &mut |_| {},
        )
        .expect("跨域重定向仍应能下载");
        let source_heads = source.heads.lock().unwrap();
        assert!(
            source_heads[0].to_ascii_lowercase().contains("cookie: sid=secret"),
            "第一跳与来源页同主域，应带 Cookie：{source_heads:?}"
        );
        let target_heads = target.heads.lock().unwrap();
        assert!(
            target_heads.iter().all(|head| !head.to_ascii_lowercase().contains("cookie:")),
            "跨域重定向目标不得收到 Cookie：{target_heads:?}"
        );
    }

    #[test]
    fn cancellation_between_retries_stops_without_extra_attempts() {
        let cancel = AtomicBool::new(false);
        let mut calls = 0u32;
        let policy = DownloadRetry::default();
        let result: Result<(), VideoError> = run_with_retry(
            &policy,
            &cancel,
            &mut |_| cancel.store(true, Ordering::Relaxed),
            &mut |_| {},
            |_| {
                calls += 1;
                Err(VideoError::Network("断流".to_string()))
            },
        );
        assert!(matches!(result, Err(VideoError::Cancelled)));
        assert_eq!(calls, 1);
    }

    // ---- 单进程 yt-dlp（Unix 假引擎脚本） ----------------------------------

    #[cfg(unix)]
    fn fake_engine(dir: &Path) -> (VideoToolset, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let record = dir.join("ytdlp-args.txt");
        let ytdlp = dir.join("yt-dlp");
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$@" > '{record}'
out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-o" ]; then out="$a"; fi
  prev="$a"
done
case "$out" in
  *'%(ext)s'*) out=$(printf '%s' "$out" | sed 's/%(ext)s/mp4/') ;;
esac
printf 'FAKE-VIDEO-BYTES' > "$out"
printf '{{"duration": 12.5, "width": 640, "height": 360, "filesize": 16}}\n' > "$(dirname "$out")/dl.info.json"
echo "FULLFOLD_PROG 1024 4096 NA 2048.0"
echo "FULLFOLD_PROG 4096 4096 4096 3000.5"
"#,
            record = record.display()
        );
        std::fs::write(&ytdlp, script).unwrap();
        std::fs::set_permissions(&ytdlp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ffmpeg = dir.join("ffmpeg");
        let ffmpeg_script = r#"#!/bin/sh
for a in "$@"; do
  if [ "$a" = "-y" ]; then
    out=""
    for b in "$@"; do out="$b"; done
    printf 'TRANSCODED' > "$out"
    exit 0
  fi
done
echo "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'x':" >&2
echo "  Duration: 00:00:10.00, start: 0.000000, bitrate: 1000 kb/s" >&2
echo "  Stream #0:0: Video: h264 (High), yuv420p, 1280x720, 30 fps" >&2
echo "  Stream #0:1: Audio: aac (LC), 48000 Hz, stereo" >&2
echo "At least one output file must be specified" >&2
exit 1
"#;
        std::fs::write(&ffmpeg, ffmpeg_script).unwrap();
        std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
        (VideoToolset { yt_dlp: ytdlp, ffmpeg }, record)
    }

    #[cfg(unix)]
    #[test]
    fn ytdlp_single_pass_carries_frozen_flags_and_reads_info_json() {
        let dir = tempfile::tempdir().unwrap();
        let (tools, record) = fake_engine(dir.path());
        let workdir = dir.path().join("work");
        let cancel = AtomicBool::new(false);
        let mut events: Vec<VideoDownloadEvent> = Vec::new();
        let media = download_media_auto(
            &tools,
            "https://example.com/watch/1",
            None,
            &[],
            None,
            &workdir,
            &cancel,
            &mut |event| events.push(event),
            &mut |_| {},
        )
        .expect("单进程下载必须成功");

        let args = std::fs::read_to_string(&record).unwrap();
        assert!(!args.lines().any(|line| line == "-J"), "不得再先跑探测冷启动：{args}");
        assert!(args.contains("--match-filter"), "必须单次解析内拒绝直播：{args}");
        assert!(args.contains("--write-info-json"), "必须一次拿齐元数据：{args}");
        assert!(args.contains("--concurrent-fragments"));
        assert!(args.contains("--socket-timeout"));
        assert!(!args.contains("--cookies"), "无会话时不应写 cookies 参数");
        assert!(!args.contains("--add-header"), "禁止再用 --add-header 传 Cookie：{args}");
        assert!(args.lines().last() == Some("https://example.com/watch/1"));

        assert_eq!(media.info.duration_ms, 12_500, "时长来自 info json");
        // 宽高以成品实测（ffmpeg 探测 1280x720）为准，不被站点 info.json 的 640x360 覆盖。
        assert_eq!((media.info.width, media.info.height), (1280, 720));
        assert_eq!(media.info.bytes, Some(16));
        assert!(events.iter().any(|event| matches!(event, VideoDownloadEvent::Phase(VideoPhase::Finalizing))));
        assert!(events.iter().any(|event| matches!(
            event,
            VideoDownloadEvent::Progress { speed_bps: Some(speed), .. } if *speed > 0
        )));
        // 已合规：直接返回下载原文件，不再产出转码副本。
        assert_eq!(std::fs::read(&media.path).unwrap(), b"FAKE-VIDEO-BYTES");
        assert!(!workdir.join("transcoded.mp4").exists());
    }

    #[cfg(unix)]
    #[test]
    fn match_filter_rejection_with_exit_zero_maps_to_unsupported() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ytdlp = dir.path().join("yt-dlp");
        // 真实 yt-dlp 行为：命中 --match-filter 时 stdout 打 skip 行、退出码 0、无产物。
        std::fs::write(
            &ytdlp,
            "#!/bin/sh\necho \"[generic] example: does not pass filter (!is_live & !is_upcoming), skipping\"\nexit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&ytdlp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tools = VideoToolset {
            yt_dlp: ytdlp,
            ffmpeg: dir.path().join("ffmpeg"),
        };
        let cancel = AtomicBool::new(false);
        let error = download_media_auto(
            &tools,
            "https://example.com/live/1",
            None,
            &[],
            None,
            &dir.path().join("work"),
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .err()
        .expect("直播 / 未开播必须明确拒绝");
        assert!(
            matches!(error, VideoError::Unsupported(ref message) if message.contains("直播")),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn direct_failure_falls_back_to_ytdlp_with_page_url() {
        let dir = tempfile::tempdir().unwrap();
        let (tools, record) = fake_engine(dir.path());
        let html = spawn_server(
            vec![ScriptAction::ServeTyped("text/html")],
            b"<html>expired</html>".to_vec(),
        );
        let cancel = AtomicBool::new(false);
        let media = download_media_auto(
            &tools,
            "https://x.com/alice/status/1876345801234567890",
            Some(&format!("{}/clip", html.addr)),
            &[],
            None,
            &dir.path().join("work"),
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .expect("直链失败必须回退 yt-dlp");
        let args = std::fs::read_to_string(&record).unwrap();
        assert_eq!(
            args.lines().last(),
            Some("https://x.com/alice/status/1876345801234567890"),
            "回退必须传 page_url，绝不能传过期的 media_url：{args}"
        );
        assert!(media.path.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn structured_cookies_go_through_netscape_file_not_add_header() {
        let dir = tempfile::tempdir().unwrap();
        let (tools, record) = fake_engine(dir.path());
        let cancel = AtomicBool::new(false);
        let cookies = vec![structured("x.com", false, "/", "auth_token", "SECRET")];
        download_media_auto(
            &tools,
            "https://x.com/alice/status/1",
            None,
            &cookies,
            None,
            &dir.path().join("work"),
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
        let args = std::fs::read_to_string(&record).unwrap();
        assert!(args.contains("--cookies"), "必须改用 --cookies：{args}");
        assert!(!args.contains("--add-header"), "禁止 --add-header：{args}");
        assert!(!args.contains("SECRET"), "Cookie 值不得出现在命令行：{args}");
        let cookie_path = args
            .lines()
            .skip_while(|line| *line != "--cookies")
            .nth(1)
            .expect("必须带 cookies 文件路径")
            .to_string();
        assert!(!Path::new(&cookie_path).exists(), "临时 cookies 文件必须已删除");
    }
}
