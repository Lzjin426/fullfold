//! yt-dlp 下载（优先 avc1 + mp4a）+ 编码校验（必要时转码）+ ffmpeg remux faststart。
//!
//! 产出先落在条目目录的临时工作区（`.video-dl/`），成功后由调用方原子改名进
//! `files/original.mp4`；下载途中可取消，失败会清理临时文件。
//! 网络类失败按指数退避重试（默认共 3 次尝试，2s / 4s），yt-dlp 会续用 `.part`
//! 继续下载；DRM / 会员 / 410 等不可重试错误立即失败。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use super::probe::classify_stderr;
use super::{VideoError, VideoToolset};

/// 首选 H.264 + AAC 的分流格式；没有符合项时退回任意 mp4 / 最佳流，由下载后
/// 的编码校验 + 转码兜底。
pub(crate) const FORMAT_SELECTOR: &str = "bv*[vcodec^=avc1][ext=mp4]+ba[acodec^=mp4a][ext=m4a]/b[vcodec^=avc1][acodec^=mp4a]/bv*[vcodec^=avc1]+ba[acodec^=mp4a]/bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b";

/// 进度行的显式哨兵前缀。`download:` 在 `--progress-template` 里是**类型前缀**，
/// 会被 yt-dlp 吞掉不输出；旧实现用 `strip_prefix("download:")` 永远匹配不到，
/// 导致进度恒为 `0 B`。现在前缀写进模板正文，解析侧按哨兵定位。
pub(crate) const PROGRESS_MARKER: &str = "FULLFOLD_PROG";

/// yt-dlp 进度模板：`downloaded guestimate total` 三个数字（不可用时输出 `NA`）。
pub(crate) const PROGRESS_TEMPLATE: &str = "download:FULLFOLD_PROG %(progress.downloaded_bytes)s %(progress.total_bytes_estimate)s %(progress.total_bytes)s";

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

/// 下载阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPhase {
    /// yt-dlp 下载与合流。
    Downloading,
    /// ffmpeg 封装 / 转码（remux faststart 或编码修正）。
    Remuxing,
}

/// 下载阶段事件。
#[derive(Debug, Clone)]
pub enum VideoDownloadEvent {
    /// 进入新阶段（下载 / 封装转码）。
    Phase(VideoPhase),
    /// 下载进度。
    Progress {
        /// 已下载字节。
        downloaded: u64,
        /// 总字节；未知为 `None`。
        total: Option<u64>,
    },
    /// 网络类失败，等待后进入第 `attempt` 次尝试（`.part` 续传）。
    Retry {
        /// 下一次是第几次尝试（从 2 开始）。
        attempt: u32,
        /// 失败原因。
        reason: String,
    },
}

/// 产出文件（已完成 remux、位于工作区）。
pub(crate) struct DownloadedFile {
    /// remux 后的 mp4 路径。
    pub path: PathBuf,
}

/// 下载并 remux 一条视频；`workdir` 由调用方创建与清理。
pub(crate) fn download_media(
    tools: &VideoToolset,
    target_url: &str,
    workdir: &Path,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<DownloadedFile, VideoError> {
    download_media_with(
        tools,
        target_url,
        workdir,
        cookie_header,
        cancel,
        on_progress,
        &DownloadRetry::default(),
        &mut std::thread::sleep,
    )
}

/// 可注入重试策略与等待函数的下载实现（测试用假时钟与本地 mock 服务器）。
pub(crate) fn download_media_with(
    tools: &VideoToolset,
    target_url: &str,
    workdir: &Path,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
    retry: &DownloadRetry,
    sleeper: &mut dyn FnMut(Duration),
) -> Result<DownloadedFile, VideoError> {
    std::fs::create_dir_all(workdir)
        .map_err(|error| VideoError::Other(format!("创建下载目录失败：{error}")))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Downloading));
    let raw = run_with_retry(retry, cancel, sleeper, on_progress, |progress| {
        run_ytdlp(tools, target_url, workdir, cookie_header, cancel, &mut *progress)
    })?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Remuxing));
    let final_path = normalize_to_h264_aac(tools, &raw, workdir, cancel)?;
    Ok(DownloadedFile { path: final_path })
}

/// 直链单文件媒体的扩展名（不含 m3u8：播放列表必须交给 yt-dlp 逐段合流）。
const DIRECT_MEDIA_EXTS: [&str; 4] = [".mp4", ".webm", ".mov", ".mkv"];

/// 直链下载体积上限：超过 1 GiB 视为异常（误抓网盘 / 直播源），立即中止。
pub(crate) const MAX_DIRECT_VIDEO_BYTES: u64 = 1024 * 1024 * 1024;

/// 手动跟随重定向的最大跳数（逐跳核对 Cookie 归属，杜绝跨站泄露）。
const MAX_REDIRECT_HOPS: usize = 5;

/// 直链媒体判定：路径（忽略查询串与大小写）以单文件视频扩展名结尾。
/// 通用网页里抓到的 `<video src>` / `og:video` 命中后走直连下载，免 yt-dlp 解析。
pub(crate) fn is_direct_media_url(url: &str) -> bool {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or("");
    let path = rest.split_once('/').map(|(_, path)| path).unwrap_or("");
    let path = path.split(['?', '#']).next().unwrap_or("");
    let lower = path.to_ascii_lowercase();
    DIRECT_MEDIA_EXTS.iter().any(|ext| lower.ends_with(ext))
}

/// 直链媒体下载：带代理流式 GET → 真实字节进度 → ffmpeg 统一封装。
pub(crate) fn download_media_direct(
    tools: &VideoToolset,
    url: &str,
    page_url: Option<&str>,
    workdir: &Path,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<DownloadedFile, VideoError> {
    download_media_direct_with(
        tools,
        url,
        page_url,
        workdir,
        cookie_header,
        cancel,
        on_progress,
        &DownloadRetry::default(),
        &mut std::thread::sleep,
    )
}

/// 可注入重试策略与等待函数的直链下载实现（测试用假时钟与本地 mock 服务器）。
pub(crate) fn download_media_direct_with(
    tools: &VideoToolset,
    url: &str,
    page_url: Option<&str>,
    workdir: &Path,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
    retry: &DownloadRetry,
    sleeper: &mut dyn FnMut(Duration),
) -> Result<DownloadedFile, VideoError> {
    std::fs::create_dir_all(workdir)
        .map_err(|error| VideoError::Other(format!("创建下载目录失败：{error}")))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Downloading));
    let raw = run_with_retry(retry, cancel, sleeper, on_progress, |progress| {
        fetch_direct_to_part(&workdir.join("direct.raw"), url, page_url, cookie_header, cancel, progress)
    })?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Remuxing));
    let final_path = normalize_to_h264_aac(tools, &raw, workdir, cancel)?;
    Ok(DownloadedFile { path: final_path })
}

/// 流式 GET 落到 `.part`（断点续传），每次读块回报真实字节进度。
///
/// 安全约束：手动逐跳跟随重定向（每跳重新核对 Cookie 归属，跨域即剥离）；
/// 响应体积超过 [`MAX_DIRECT_VIDEO_BYTES`]、或首批字节是错误页 / 非视频容器时
/// 立即中止并清理残片，绝不把网页或超限文件当视频落盘。
fn fetch_direct_to_part(
    part: &Path,
    url: &str,
    page_url: Option<&str>,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<PathBuf, VideoError> {
    let start = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
    let cookie = cookie_header.map(str::trim).filter(|value| !value.is_empty());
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

    // 逐跳跟随重定向：Cookie 只在「目标主机与来源页同主域」时携带。
    let mut request_url = url.to_string();
    let mut response = None;
    for hop in 0..=MAX_REDIRECT_HOPS {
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
        if let Some(cookie) = cookie
            && cookie_allowed_for_url(&request_url, page_url)
        {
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
    if is_error_page_content_type(&content_type) {
        let _ = std::fs::remove_file(part);
        return Err(error_page_error());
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
    on_progress(VideoDownloadEvent::Progress { downloaded, total });
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    // 首批字节先攒够再校验（慢网小包不能拿半截去猜容器）；续传残片上一轮已校验。
    let mut prelude: Vec<u8> = Vec::new();
    let mut validated = downloaded > 0;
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
        on_progress(VideoDownloadEvent::Progress { downloaded, total });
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

/// 错误页 / 文本响应常见的 Content-Type；命中即判定不是视频文件。
fn is_error_page_content_type(content_type: &str) -> bool {
    const MARKERS: [&str; 6] = [
        "text/html",
        "text/plain",
        "application/json",
        "application/xml",
        "text/xml",
        "application/xhtml+xml",
    ];
    MARKERS.iter().any(|marker| content_type.starts_with(marker))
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

/// Cookie 同站保护：目标主机与来源页主机相等、或是来源页主机的子域时才允许携带。
fn cookie_allowed_for_url(url: &str, page_url: Option<&str>) -> bool {
    let target_host = match url_host(url) {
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
    Ok(next.to_string())
}

/// HTTP 状态码 → 用户可行动的错误分类：401/403 视为需要登录，404/410 视为失效。
fn direct_status_error(status: u16) -> VideoError {
    match status {
        401 | 403 => VideoError::LoginRequired(format!("HTTP {status}")),
        404 | 410 => VideoError::Unsupported(format!("HTTP {status}")),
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

/// 运行 yt-dlp 把媒体拉进工作区，返回下载产物路径；失败保留 `.part` 供重试续传。
fn run_ytdlp(
    tools: &VideoToolset,
    target_url: &str,
    workdir: &Path,
    cookie_header: Option<&str>,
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
        // 重试统一由外层退避策略承担（共 3 次尝试、`.part` 续传），避免双层叠加。
        "--retries",
        "0",
        "--fragment-retries",
        "0",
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
    if let Some(cookie) = cookie_header.map(str::trim).filter(|value| !value.is_empty()) {
        command.args(["--add-header", &format!("Cookie: {cookie}")]);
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

    let mut cancelled = false;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                let _ = child.kill();
                break;
            }
            let Ok(line) = line else { break };
            if let Some((downloaded, total)) = parse_progress_line(&line) {
                on_progress(VideoDownloadEvent::Progress { downloaded, total });
            }
        }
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
    find_downloaded(workdir)
}

/// 解析一行 yt-dlp 进度输出。
///
/// 新模板形如 `FULLFOLD_PROG 123456 789000 NA`（估计总量 / 精确总量）；
/// `NA` 表示该字段当前不可用。没有哨兵的行（`[download] 42.3% ...` 等旧格式）
/// 一律忽略——回归：旧代码把 `download:` 当行首前缀嗅探，进度永远是 0。
pub(crate) fn parse_progress_line(line: &str) -> Option<(u64, Option<u64>)> {
    let rest = line.split(PROGRESS_MARKER).nth(1)?.trim();
    let mut parts = rest.split_whitespace();
    let downloaded = parts.next().and_then(|value| value.parse::<u64>().ok())?;
    let total = parts
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .or_else(|| parts.next().and_then(|value| value.parse::<u64>().ok()));
    Some((downloaded, total))
}

/// 在工作区里找 yt-dlp 的最终产物（忽略 `.part` / `.ytdl` 中间文件）。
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
}

impl MediaCaps {
    /// 可播放口径：mp4 容器 + H.264 视频 +（有音频时必须 AAC）。
    pub(crate) fn compliant(&self) -> bool {
        self.container_mp4
            && self.video.iter().any(|codec| codec == "h264")
            && (self.audio.is_empty() || self.audio.iter().any(|codec| codec == "aac"))
    }

    fn describe(&self) -> String {
        let join = |items: &[String]| {
            if items.is_empty() {
                "无".to_string()
            } else {
                items.join(" / ")
            }
        };
        format!(
            "容器 {}，视频 {}，音频 {}",
            if self.container_mp4 { "mp4" } else { "非 mp4" },
            join(&self.video),
            join(&self.audio)
        )
    }
}

/// 编码校验 →（不符合就转码）→ 校验最终产物 → 落 `final.mp4`。
fn normalize_to_h264_aac(
    tools: &VideoToolset,
    input: &Path,
    workdir: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, VideoError> {
    if !tools.ffmpeg.is_file() {
        return Err(VideoError::EngineMissing(format!(
            "缺少 ffmpeg：{}",
            tools.ffmpeg.display()
        )));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    let part = workdir.join("final.mp4.part");
    let final_path = workdir.join("final.mp4");
    let _ = std::fs::remove_file(&part);

    let caps = probe_media(tools, input)?;
    if caps.compliant() {
        run_ffmpeg(tools, input, &part, &["-c", "copy"], "合流")?;
    } else {
        // 源不是 H.264/AAC：转码修正（保持源分辨率与帧率）。
        run_ffmpeg(
            tools,
            input,
            &part,
            &[
                "-map", "0:v:0", "-map", "0:a:0?", "-c:v", "libx264", "-preset", "veryfast",
                "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k",
            ],
            "转码",
        )?;
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&part);
        return Err(VideoError::Cancelled);
    }
    let final_caps = probe_media(tools, &part)?;
    if !final_caps.compliant() {
        let _ = std::fs::remove_file(&part);
        return Err(VideoError::Other(format!(
            "编码校验失败：产物不是 H.264 / AAC 的 mp4（{}）",
            final_caps.describe()
        )));
    }
    std::fs::rename(&part, &final_path)
        .map_err(|error| VideoError::Other(format!("合流落盘失败：{error}")))?;
    Ok(final_path)
}

/// 跑一次 ffmpeg（`extra` 为编解码相关参数），输出 mp4 到 `output`。
fn run_ffmpeg(
    tools: &VideoToolset,
    input: &Path,
    output: &Path,
    extra: &[&str],
    label: &str,
) -> Result<(), VideoError> {
    let output_proc = crate::util::child_command(&tools.ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(input)
        .args(extra)
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(output)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 ffmpeg：{error}")))?;
    if !output_proc.status.success() {
        let _ = std::fs::remove_file(output);
        let stderr = String::from_utf8_lossy(&output_proc.stderr);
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

/// 探测媒体编码：ffprobe 存在就用 JSON；不存在时降级到 `ffmpeg -i` 解析 stderr。
fn probe_media(tools: &VideoToolset, file: &Path) -> Result<MediaCaps, VideoError> {
    if let Some(ffprobe) = ffprobe_beside(&tools.ffmpeg) {
        let output = crate::util::child_command(&ffprobe)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_entries",
                "stream=codec_type,codec_name:format=format_name",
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

/// 解析 `ffprobe -print_format json -show_entries stream=...:format=...` 输出。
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
            "video" => caps.video.push(codec),
            "audio" => caps.audio.push(codec),
            _ => {}
        }
    }
    let format_name = value
        .get("format")
        .and_then(|format| format.get("format_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    caps.container_mp4 = format_name.split(',').any(|name| name.trim() == "mp4");
    Some(caps)
}

/// 解析 `ffmpeg -i` 的 stderr：容器取 `Input #0, <names>, from` 行，编码取
/// `Video:` / `Audio:` 后的第一个标识。
pub(crate) fn parse_ffmpeg_info(stderr: &str) -> Option<MediaCaps> {
    let mut caps = MediaCaps::default();
    let mut saw_input = false;
    for line in stderr.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("Input #") {
            if let Some((_, after)) = rest.split_once(", ")
                && let Some(names) = after.split(", from").next()
            {
                saw_input = true;
                caps.container_mp4 = names.split(',').any(|name| name.trim() == "mp4");
            }
            continue;
        }
        if let Some(codec) = codec_after(line, "Video: ") {
            caps.video.push(codec);
        }
        if let Some(codec) = codec_after(line, "Audio: ") {
            caps.audio.push(codec);
        }
    }
    saw_input.then_some(caps)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    // ---- 编码探测 ----------------------------------------------------------

    const FFPROBE_H264_AAC: &str = r#"{
        "streams": [
            {"codec_type": "video", "codec_name": "h264"},
            {"codec_type": "audio", "codec_name": "aac"}
        ],
        "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}
    }"#;

    const FFPROBE_AV1_OPUS: &str = r#"{
        "streams": [
            {"codec_type": "video", "codec_name": "av1"},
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
    fn progress_template_carries_a_matchable_marker() {
        // 回归：旧模板 `download:%(…` 的 `download:` 是类型前缀，会被 yt-dlp 吞掉，
        // 解析端 strip_prefix("download:") 永远失败 → 进度恒为 0 B。
        assert!(PROGRESS_TEMPLATE.starts_with("download:FULLFOLD_PROG "));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.downloaded_bytes)s"));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.total_bytes_estimate)s"));
        assert!(PROGRESS_TEMPLATE.contains("%(progress.total_bytes)s"));
    }

    #[test]
    fn progress_parser_ignores_old_format_and_reads_new_marker() {
        // 旧实现只看行首 `download:`：真实输出没有它，必须被判红。
        assert_eq!(parse_progress_line("1234 5678 NA"), None);
        assert_eq!(parse_progress_line("[download]  42.3% of 10MiB"), None);

        // 新模板：估计总量缺失时用精确总量兜底。
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 5678 NA"),
            Some((1234, Some(5678)))
        );
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 NA 4321"),
            Some((1234, Some(4321)))
        );
        assert_eq!(
            parse_progress_line("FULLFOLD_PROG 1234 NA NA"),
            Some((1234, None))
        );
        // 已下载字节是 `NA`（尚未开始）时不给 UI 喂坏数据。
        assert_eq!(parse_progress_line("FULLFOLD_PROG NA NA NA"), None);
        assert_eq!(parse_progress_line(""), None);
    }

    #[test]
    fn retry_policy_defaults_to_three_attempts_with_exponential_backoff() {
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
    }

    #[test]
    fn probe_json_accepts_h264_aac_mp4() {
        let caps = parse_probe_json(FFPROBE_H264_AAC).expect("样本必须可解析");
        assert!(caps.compliant());
        assert_eq!(caps.video, vec!["h264"]);
        assert_eq!(caps.audio, vec!["aac"]);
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
    fn ffmpeg_info_parser_reads_container_and_streams() {
        let sample = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'C:\\tmp\\x.mp4':
  Metadata:
    encoder         : Lavf61.1.100
  Duration: 00:00:10.00, start: 0.000000, bitrate: 1200 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709), 1280x720 [SAR 1:1 DAR 16:9], 30 fps
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706d), 48000 Hz, stereo, fltp, 128 kb/s
At least one output file must be specified
";
        let caps = parse_ffmpeg_info(sample).expect("ffmpeg 输出必须可解析");
        assert!(caps.container_mp4);
        assert_eq!(caps.video, vec!["h264"]);
        assert_eq!(caps.audio, vec!["aac"]);
        assert!(caps.compliant());
    }

    #[test]
    fn ffmpeg_info_parser_flags_hevc_and_webm_as_non_compliant() {
        let sample = "\
Input #0, matroska,webm, from 'x.webm':
  Stream #0:0: Video: hevc (Main), yuv420p, 640x360, 25 fps
  Stream #0:1: Audio: opus, 48000 Hz, stereo
";
        let caps = parse_ffmpeg_info(sample).unwrap();
        assert!(!caps.compliant());
        assert_eq!(caps.video, vec!["hevc"]);
        assert_eq!(caps.audio, vec!["opus"]);
    }

    #[test]
    fn ffmpeg_info_parser_rejects_unrecognized_output() {
        assert!(parse_ffmpeg_info("random noise\nwithout input line").is_none());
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
    fn find_downloaded_ignores_part_and_ytdl_intermediates() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("dl.mp4.part"), b"partial").unwrap();
        std::fs::write(dir.path().join("dl.ytdl"), b"{}").unwrap();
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
    fn direct_media_url_detection_covers_single_file_videos() {
        assert!(is_direct_media_url("https://example.com/a/b.mp4"));
        assert!(is_direct_media_url("https://example.com/a/b.MOV?token=1"));
        assert!(is_direct_media_url("http://cdn.example.com/v.webm#t=3"));
        assert!(!is_direct_media_url("https://example.com/watch.m3u8"), "播放列表必须交给 yt-dlp");
        assert!(!is_direct_media_url("https://github.com/user/repo"), "仓库主页不是直链");
        assert!(!is_direct_media_url("https://github.com/user/repo/assets/uuid"));
        assert!(!is_direct_media_url("not a url"));
    }

    #[test]
    fn direct_status_error_marks_auth_gone_and_network() {
        assert!(matches!(direct_status_error(401), VideoError::LoginRequired(_)));
        assert!(matches!(direct_status_error(403), VideoError::LoginRequired(_)));
        assert!(matches!(direct_status_error(404), VideoError::Unsupported(_)));
        assert!(matches!(direct_status_error(410), VideoError::Unsupported(_)));
        assert!(matches!(direct_status_error(500), VideoError::Network(_)));
    }

    fn ebml_body(tail: usize) -> Vec<u8> {
        // WebM/MKV 的 EBML 魔数 + 填充，用于通过首批字节校验。
        let mut body = vec![0x1A, 0x45, 0xDF, 0xA3];
        body.extend(std::iter::repeat_n(0x42u8, tail));
        body
    }

    #[test]
    fn direct_fetch_resumes_range_and_reports_real_bytes() {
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
                fetch_direct_to_part(&part, &server.addr, None, None, &cancel, progress)
            },
        )
        .expect("首轮断流、续传第二轮必须成功");
        assert_eq!(std::fs::read(&path).unwrap(), body, "续传必须拼回完整文件");

        // 真实字节进度：单调递增，最终与总大小一致。
        let progresses: Vec<(u64, Option<u64>)> = events
            .iter()
            .filter_map(|event| match event {
                VideoDownloadEvent::Progress { downloaded, total } => {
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
    fn direct_fetch_cancel_stops_without_partial_data() {
        let body = b"c".repeat(4096);
        let server = spawn_server(vec![ScriptAction::Serve], body);
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let mut seen = 0u32;
        let result = fetch_direct_to_part(&part, &server.addr, None, None, &cancel, &mut |_| {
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
            let error = fetch_direct_to_part(&part, &server.addr, None, None, &cancel, &mut |_| {})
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
        let error = fetch_direct_to_part(&part, &server.addr, None, None, &cancel, &mut |_| {})
            .expect_err("text/plain 必须被拦截");
        assert!(matches!(error, VideoError::Other(ref m) if m.contains("网页")), "{error}");
        assert!(!part.exists());

        // 普通文本前缀（非 HTML/XML/JSON）由容器魔数兜底拦截。
        let server = spawn_server(vec![ScriptAction::Serve], b"not a video payload at all".to_vec());
        let part2 = dir.path().join("direct2.raw");
        let error = fetch_direct_to_part(&part2, &server.addr, None, None, &cancel, &mut |_| {})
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
        let error = fetch_direct_to_part(&part, &server.addr, None, None, &cancel, &mut |_| {})
            .expect_err("超过 1 GiB 必须拒绝");
        assert!(matches!(error, VideoError::Other(ref m) if m.contains("1 GiB")), "{error}");
        assert!(!part.exists(), "超限残片必须清理");
    }

    #[test]
    fn direct_fetch_keeps_cookie_on_same_host() {
        let server = spawn_server(vec![ScriptAction::Serve], ebml_body(512));
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("direct.raw");
        let cancel = AtomicBool::new(false);
        let page = format!("{}/post/1", server.addr);
        fetch_direct_to_part(
            &part,
            &format!("{}/clip.mp4", server.addr),
            Some(&page),
            Some("auth=secret"),
            &cancel,
            &mut |_| {},
        )
        .expect("同站直链必须成功");
        let heads = server.heads.lock().unwrap();
        assert!(
            heads[0].to_ascii_lowercase().contains("cookie: auth=secret"),
            "同主域必须携带 Cookie：{heads:?}"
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
        fetch_direct_to_part(
            &part,
            &format!("{}/clip.mp4", source.addr),
            Some(&page),
            Some("auth=secret"),
            &cancel,
            &mut |_| {},
        )
        .expect("跨域重定向仍应能下载");
        let source_heads = source.heads.lock().unwrap();
        assert!(
            source_heads[0].to_ascii_lowercase().contains("cookie: auth=secret"),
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
}
