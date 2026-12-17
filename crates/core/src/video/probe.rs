//! yt-dlp 元数据探测：标题、时长、尺寸、预计体量、封面与可用性。
//!
//! 探测输出同时承担「下载前校验」职责：直播、登录/会员、地区限制与 DRM 都在这里拒绝。

use serde_json::Value;

use super::{VideoError, VideoToolset};

/// 元数据探测结果。
#[derive(Debug, Clone, Default)]
pub struct VideoProbe {
    /// 标题。
    pub title: String,
    /// 时长（毫秒）；未知为 0。
    pub duration_ms: u64,
    /// 视频宽；未知为 0。
    pub width: u32,
    /// 视频高；未知为 0。
    pub height: u32,
    /// 预计文件体积（字节）：下载前给用户的体量提示，不做硬上限。
    pub expected_bytes: Option<u64>,
    /// 封面地址。
    pub thumbnail_url: Option<String>,
    /// 规范化后的网页地址。
    pub webpage_url: Option<String>,
    /// 平台标识（x / weibo / xiaohongshu / 其它提取器名）。
    pub platform: Option<String>,
    /// 是否直播。
    pub is_live: bool,
}

/// 探测一个视频页面；失败按登录 / 地区 / DRM / 网络等分类返回。
pub fn probe_url(
    tools: &VideoToolset,
    url: &str,
    cookie_header: Option<&str>,
) -> Result<VideoProbe, VideoError> {
    if !tools.yt_dlp.is_file() {
        return Err(VideoError::EngineMissing(format!(
            "缺少 yt-dlp：{}",
            tools.yt_dlp.display()
        )));
    }
    let mut command = crate::util::child_command(&tools.yt_dlp);
    command.args(["-J", "--no-playlist", "--no-warnings"]);
    if let Some(proxy) = crate::net::ytdlp_proxy() {
        command.args(["--proxy", &proxy]);
    }
    // 登录态只以 0600 临时 cookies.txt 交给 yt-dlp，禁止 --add-header 泄露到命令行。
    let cookie_file = super::cookies::TempCookieFile::create(&[], cookie_header, Some(url))
        .map_err(|error| VideoError::Other(format!("创建临时 cookies 文件失败：{error}")))?;
    if let Some(path) = cookie_file.as_ref().and_then(super::cookies::TempCookieFile::path) {
        command.arg("--cookies").arg(path);
    }
    command.arg(url);
    let output = command
        .output()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 yt-dlp：{error}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(classify_stderr(&String::from_utf8_lossy(&output.stderr)));
    }
    let info: Value = serde_json::from_str(stdout.trim()).map_err(|error| {
        VideoError::Unsupported(format!("无法解析视频元数据：{error}"))
    })?;
    parse_info(&info)
}

/// 从 `yt-dlp -J` 的 JSON 里提取探测结果；单独拆出便于用固定样本做回归。
pub(crate) fn parse_info(info: &Value) -> Result<VideoProbe, VideoError> {
    let is_live = info
        .get("is_live")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || matches!(
            info.get("live_status").and_then(Value::as_str),
            Some("is_live") | Some("is_upcoming")
        );

    let availability = info.get("availability").and_then(Value::as_str).unwrap_or("");
    if matches!(
        availability,
        "private" | "needs_auth" | "subscriber_only" | "premium_only" | "members_only"
    ) {
        return Err(VideoError::LoginRequired(format!(
            "内容不可公开下载（availability={availability}）"
        )));
    }

    let formats: Vec<&Value> = info
        .get("formats")
        .and_then(Value::as_array)
        .map(|formats| formats.iter().collect())
        .unwrap_or_default();

    // DRM：所有带画面的格式都被加密时拒绝。
    let video_formats: Vec<&&Value> = formats
        .iter()
        .filter(|format| {
            format
                .get("vcodec")
                .and_then(Value::as_str)
                .is_some_and(|codec| codec != "none")
        })
        .collect();
    if !video_formats.is_empty()
        && video_formats.iter().all(|format| {
            format
                .get("has_drm")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
    {
        return Err(VideoError::DrmProtected("内容受 DRM 保护".to_string()));
    }

    let best_video = video_formats
        .iter()
        .filter(|format| {
            !format
                .get("has_drm")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .max_by_key(|format| {
            (
                format.get("ext").and_then(Value::as_str) == Some("mp4"),
                format.get("height").and_then(Value::as_u64).unwrap_or(0),
                format
                    .get("filesize")
                    .and_then(Value::as_u64)
                    .or_else(|| format.get("filesize_approx").and_then(Value::as_u64))
                    .unwrap_or(0),
            )
        });
    let best_audio = formats
        .iter()
        .filter(|format| {
            format
                .get("acodec")
                .and_then(Value::as_str)
                .is_some_and(|codec| codec != "none")
                && !format
                    .get("vcodec")
                    .and_then(Value::as_str)
                    .is_some_and(|codec| codec != "none")
        })
        .max_by_key(|format| {
            format
                .get("filesize")
                .and_then(Value::as_u64)
                .or_else(|| format.get("filesize_approx").and_then(Value::as_u64))
                .unwrap_or(0)
        });

    let expected_bytes = {
        let video_bytes = best_video.and_then(|format| {
            format
                .get("filesize")
                .and_then(Value::as_u64)
                .or_else(|| format.get("filesize_approx").and_then(Value::as_u64))
        });
        let audio_bytes = best_audio.and_then(|format| {
            format
                .get("filesize")
                .and_then(Value::as_u64)
                .or_else(|| format.get("filesize_approx").and_then(Value::as_u64))
        });
        match (video_bytes, audio_bytes) {
            (Some(video), Some(audio)) => Some(video.saturating_add(audio)),
            (Some(video), None) => Some(video),
            _ => None,
        }
        .or_else(|| best_video.and_then(|format| format.get("filesize").and_then(Value::as_u64)))
        // 单文件直链（archive.org 等）只在顶层给 filesize，格式条目没有 vcodec 标记。
        .or_else(|| {
            info.get("filesize")
                .and_then(Value::as_u64)
                .or_else(|| info.get("filesize_approx").and_then(Value::as_u64))
        })
    };

    let top_u32 = |key: &str| info.get(key).and_then(Value::as_u64).map(|value| value.min(u32::MAX as u64) as u32);
    let width = top_u32("width")
        .filter(|value| *value > 0)
        .or_else(|| best_video.and_then(|format| top_u32_of(format, "width")))
        .unwrap_or(0);
    let height = top_u32("height")
        .filter(|value| *value > 0)
        .or_else(|| best_video.and_then(|format| top_u32_of(format, "height")))
        .unwrap_or(0);

    let duration_ms = info
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64)
        .unwrap_or(0);

    let title = info
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("未命名视频")
        .to_string();

    let thumbnail_url = info
        .get("thumbnail")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let webpage_url = info
        .get("webpage_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let platform = info
        .get("extractor_key")
        .and_then(Value::as_str)
        .map(|key| platform_from_extractor(key));

    Ok(VideoProbe {
        title,
        duration_ms,
        width,
        height,
        expected_bytes,
        thumbnail_url,
        webpage_url,
        platform,
        is_live,
    })
}

fn top_u32_of(info: &Value, key: &str) -> Option<u32> {
    info.get(key)
        .and_then(Value::as_u64)
        .map(|value| value.min(u32::MAX as u64) as u32)
}

/// 把 yt-dlp 的提取器名归一到平台标识（委托 `crate::sites` 唯一真相源）。
fn platform_from_extractor(key: &str) -> String {
    crate::sites::normalize_video_extractor(key)
}

/// 把 yt-dlp 的报错归入可重试 / 不可重试类别。
///
/// 只从 `ERROR:` 开头的行里识别错误类型：`WARNING: ... cookies ...` 之类的提示
/// 不代表需要登录，混进来会把普通网络错误误报成 `LoginRequired`。
pub(crate) fn classify_stderr(stderr: &str) -> VideoError {
    let error_lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("ERROR:"))
        .collect();
    let lower = error_lines.join("\n").to_ascii_lowercase();
    let first_line = error_lines
        .first()
        .map(|line| line.trim_start_matches("ERROR:").trim().to_string())
        .or_else(|| {
            stderr
                .lines()
                .map(str::trim)
                .find(|line| {
                    !line.is_empty() && !line.starts_with("[debug]") && !line.starts_with("WARNING:")
                })
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| "yt-dlp 执行失败".to_string());
    let snippet = || {
        let mut text = first_line.clone();
        if text.len() > 200 {
            // 截断放在字符边界上，避免切碎多字节字符。
            let mut end = 200;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        text
    };
    if lower.contains("drm") {
        VideoError::DrmProtected(snippet())
    } else if lower.contains("subscriber")
        || lower.contains("premium")
        || lower.contains("members-only")
        || lower.contains("members only")
        || lower.contains("login required")
        || lower.contains("sign in")
        || lower.contains("log in")
        || lower.contains("private video")
        || lower.contains("this video is private")
        || lower.contains("account")
        || lower.contains("cookies")
    {
        VideoError::LoginRequired(snippet())
    } else if lower.contains("available in your country")
        || lower.contains("available in your region")
        || lower.contains("geo restrict")
        || lower.contains("geo-restrict")
        || lower.contains("blocked it in your country")
    {
        VideoError::RegionBlocked(snippet())
    } else if lower.contains("http error 404") || lower.contains("http error 410") {
        // 明确收到 404/410：来源链接可能已失效；只认这两个状态码，不把全部不支持当过期。
        VideoError::LinkExpired(snippet())
    } else if lower.contains("unsupported url")
        || lower.contains("no video formats found")
        || lower.contains("no such format")
        || lower.contains("is not a valid url")
        || lower.contains("does not pass filter")
        || lower.contains("is_live")
        || lower.contains("is_upcoming")
    {
        // match-filter 拒绝代表直播 / 未开播，重试没有意义。
        VideoError::Unsupported(snippet())
    } else if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("connection")
        || lower.contains("network")
        || lower.contains("temporary failure")
        || lower.contains("http error 5")
        || lower.contains("http error 4")
        || lower.contains("unable to download")
        || lower.contains("incomplete read")
        || lower.contains("content too short")
        || lower.contains("reset by peer")
        || lower.contains("remote end closed")
        || lower.contains("broken pipe")
    {
        VideoError::Network(snippet())
    } else {
        VideoError::Other(snippet())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mp4_format(height: u64, size: u64) -> Value {
        json!({
            "ext": "mp4",
            "vcodec": "avc1",
            "acodec": "none",
            "height": height,
            "width": height * 16 / 9,
            "filesize": size,
            "has_drm": false,
        })
    }

    fn audio_format(size: u64) -> Value {
        json!({
            "ext": "m4a",
            "vcodec": "none",
            "acodec": "mp4a",
            "filesize": size,
        })
    }

    #[test]
    fn parse_info_extracts_public_video_fields() {
        let info = json!({
            "title": "  A public clip  ",
            "duration": 12.5,
            "thumbnail": "https://example.com/t.jpg",
            "webpage_url": "https://x.com/u/status/1",
            "extractor_key": "Twitter",
            "is_live": false,
            "availability": "public",
            "formats": [mp4_format(720, 900_000), audio_format(100_000)],
        });
        let probe = parse_info(&info).unwrap();
        assert_eq!(probe.title, "A public clip");
        assert_eq!(probe.duration_ms, 12_500);
        assert_eq!(probe.width, 1280);
        assert_eq!(probe.height, 720);
        assert_eq!(probe.expected_bytes, Some(1_000_000), "体量提示 = 视频 + 音频");
        assert_eq!(probe.platform.as_deref(), Some("x"));
        assert!(!probe.is_live);
    }

    #[test]
    fn parse_info_falls_back_to_top_level_filesize() {
        // archive.org 这类单文件条目：格式条目没有 vcodec，体积只在顶层。
        let info = json!({
            "title": "Big Buck Bunny",
            "duration": 596.46,
            "filesize": 332_243_668u64,
            "formats": [{"format_id": "0", "url": "https://example.com/v.mp4"}],
        });
        let probe = parse_info(&info).unwrap();
        assert_eq!(probe.expected_bytes, Some(332_243_668));
    }

    #[test]
    fn parse_info_rejects_drm_and_vip_content() {
        let mut drm = mp4_format(720, 900_000);
        drm["has_drm"] = json!(true);
        let info = json!({"title": "t", "formats": [drm]});
        assert!(matches!(parse_info(&info), Err(VideoError::DrmProtected(_))));

        let vip = json!({"title": "t", "availability": "subscriber_only", "formats": [mp4_format(720, 1)]});
        assert!(matches!(parse_info(&vip), Err(VideoError::LoginRequired(_))));
    }

    #[test]
    fn stderr_classification_maps_frozen_failure_modes() {
        assert!(matches!(
            classify_stderr("ERROR: This video is DRM protected"),
            VideoError::DrmProtected(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: Sign in to confirm you're not a bot"),
            VideoError::LoginRequired(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: The uploader has not made this video available in your country"),
            VideoError::RegionBlocked(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: Unsupported URL: https://example.com/x"),
            VideoError::Unsupported(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: Unable to download video data: HTTP Error 503"),
            VideoError::Network(_)
        ));
        // 断流 / 连接重置是可重试的网络类。
        assert!(matches!(
            classify_stderr("ERROR: unable to download video data: [Errno 104] Connection reset by peer"),
            VideoError::Network(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: unable to download video data: Remote end closed connection without response"),
            VideoError::Network(_)
        ));
        // 404 / 410 明确失效：归为链接可能失效，不混入通用不支持或网络错误。
        assert!(matches!(
            classify_stderr("ERROR: unable to download video data: HTTP Error 410: Gone"),
            VideoError::LinkExpired(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: unable to download webpage: HTTP Error 404: Not Found"),
            VideoError::LinkExpired(_)
        ));
        // 其它 4xx/5xx 语义不变：仍是可重试网络类。
        assert!(matches!(
            classify_stderr("ERROR: unable to download video data: HTTP Error 403: Forbidden"),
            VideoError::Network(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: unable to download video data: HTTP Error 503"),
            VideoError::Network(_)
        ));
        // 通用不支持不得被误判为链接过期。
        assert!(matches!(
            classify_stderr("ERROR: Unsupported URL: https://example.com/x"),
            VideoError::Unsupported(_)
        ));
        assert!(matches!(
            classify_stderr("ERROR: something odd"),
            VideoError::Other(_)
        ));
    }

    #[test]
    fn warning_lines_about_cookies_do_not_force_login_required() {
        // 回归：yt-dlp 常见 `WARNING: ... cookies ...` 提示；旧实现把整段 stderr
        // 一起小写匹配，普通网络错误会被误报成需要登录。
        let stderr = "\
WARNING: [x] Falling back on generic information extractor; cookies may be needed
[debug] Command-line config: ['--cookies', '/tmp/x']
ERROR: Unable to download video data: HTTP Error 503";
        assert!(
            matches!(classify_stderr(stderr), VideoError::Network(_)),
            "仅有 WARNING 提到 cookies 时仍应按网络错误处理：{:?}",
            classify_stderr(stderr)
        );

        // 真正的登录错误（ERROR 行里提到 cookies）仍要识别。
        let login = "WARNING: some noise\nERROR: Sign in to confirm you're not a bot. Use --cookies";
        assert!(matches!(classify_stderr(login), VideoError::LoginRequired(_)));

        // match-filter 拒绝直播 / 未开播：不可重试。
        let live = "ERROR: [generic] Skipping: does not pass filter (!is_live & !is_upcoming)";
        assert!(matches!(classify_stderr(live), VideoError::Unsupported(_)));

        // 只有 WARNING 时不做类型猜测，避免误报。
        let only_warning = "WARNING: cookies are recommended for this site";
        assert!(matches!(classify_stderr(only_warning), VideoError::Other(_)));
    }
}
