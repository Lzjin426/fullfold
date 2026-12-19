//! 桌面粘贴链接入口的纯函数部分：从剪贴板文本里认出视频链接。
//!
//! 剪贴板读取、后台任务与提示都在 main.rs 里；这里只放可单测的解析逻辑。

/// 从粘贴文本里提取第一个 http(s) 链接；没有则返回 `None`。
pub fn url_from_text(text: &str) -> Option<String> {
    for raw in text.split_whitespace() {
        let candidate = raw.trim_matches(|c: char| {
            matches!(
                c,
                '，' | '。' | '；' | '、' | '（' | '）' | '(' | ')' | '<' | '>' | '【' | '】'
                    | '"' | '\'' | '“' | '”' | '「' | '」' | '：' | ':'
            )
        });
        if !(candidate.starts_with("http://") || candidate.starts_with("https://")) {
            continue;
        }
        let rest = candidate
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        let host = rest.split('/').next().unwrap_or("");
        if host.is_empty() || !host.contains('.') {
            continue;
        }
        return Some(candidate.to_string());
    }
    None
}

/// 视频链接判定：已知视频平台（x / weibo / xiaohongshu / xhslink），
/// 或直链媒体文件（.mp4 / .m3u8 / .webm / .mov / .mkv）。
/// 普通网页链接返回 false，粘贴时交回原有图片导入逻辑。
pub fn is_video_link(url: &str) -> bool {
    fullfold_core::sites::detect_video_platform(url).is_some() || is_direct_media(url)
}

/// 取粘贴文本里第一个视频类链接；普通链接返回 `None`（保持改动前的粘贴行为）。
pub fn video_url_from_text(text: &str) -> Option<String> {
    url_from_text(text).filter(|url| is_video_link(url))
}

fn is_direct_media(url: &str) -> bool {
    const VIDEO_EXTS: [&str; 5] = [".mp4", ".m3u8", ".webm", ".mov", ".mkv"];
    let rest = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))
        .unwrap_or(url.trim());
    let path = rest.split_once('/').map(|(_, path)| path).unwrap_or("");
    let path = path.split(['?', '#']).next().unwrap_or("");
    let lower = path.to_ascii_lowercase();
    VIDEO_EXTS.iter().any(|ext| lower.ends_with(ext))
}

/// 把字节数格式化成提示文案（B / KB / MB / GB；KB 起保留一位小数）。
pub fn bytes_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KB {
        format!("{value:.0} B")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else if value < KB * KB * KB {
        format!("{:.1} MB", value / KB / KB)
    } else {
        format!("{:.1} GB", value / KB / KB / KB)
    }
}

/// 下载确实需要网站权限时的提示，供阅读器识别并提供原网页入口。
pub(crate) const VIDEO_LOGIN_REQUIRED_HINT: &str = "下载时需要网站登录或权限。请打开原网页确认。如果网页提供下载，保存后可拖入 Fullfold。";

/// 来源返回 404/410 时的下载提示：明确但不武断地说明链接可能失效，保留重试与原网页入口。
pub(crate) const VIDEO_LINK_EXPIRED_HINT: &str = "这个视频的链接可能已失效，可以点「重试」；如果原网页仍可访问，也可以打开原网页查看。";

/// 下载失败行的原网页入口。登录受限与链接失效都优先检查条目的真实视频页，
/// 再回退到条目来源页；只有可打开的 http(s) 原网页才返回。
pub(crate) fn download_failure_source_url(
    reason: &str,
    video_page_url: &str,
    video_media_url: Option<&str>,
    item_source_url: Option<&str>,
) -> Option<String> {
    if reason != crate::i18n::t(VIDEO_LOGIN_REQUIRED_HINT)
        && reason != crate::i18n::t(VIDEO_LINK_EXPIRED_HINT)
    {
        return None;
    }

    video_source_page_url(video_page_url, video_media_url, item_source_url)
}

/// 从视频真实页 → 条目来源页里挑出第一个可打开的 http(s) 原网页。
pub(crate) fn video_source_page_url(
    video_page_url: &str,
    video_media_url: Option<&str>,
    item_source_url: Option<&str>,
) -> Option<String> {
    std::iter::once(video_page_url)
        .chain(item_source_url)
        .find_map(|url| openable_source_page(Some(url), video_media_url))
}

/// 仅当来源确实是可打开的 http(s) 原网页（不是空值、媒体直链或已知视频地址）才提供入口。
fn openable_source_page(raw: Option<&str>, video_media_url: Option<&str>) -> Option<String> {
    let url = raw.map(str::trim)?;
    if url.is_empty()
        || is_direct_media(url)
        || video_media_url.is_some_and(|media| media.trim().eq_ignore_ascii_case(url))
    {
        return None;
    }
    crate::platform::shell::validate_http_url(url).ok()
}

/// 下载进度文案：收到首个字节前显示连接状态。
pub(crate) fn download_progress_label(downloaded: u64, total: Option<u64>) -> String {
    if downloaded == 0 {
        return crate::i18n::t("连接中…").to_string();
    }
    let size = bytes_label(downloaded);
    match total.filter(|value| *value > 0) {
        Some(total) => crate::i18n::tf("下载中 {}% · {size} / {}", &[("0", format!("{}", (downloaded.saturating_mul(100) / total).min(100))), ("size", format!("{}", size)), ("1", format!("{}", bytes_label(total)))]),
        None => crate::i18n::tf("下载中 · {size}", &[("size", format!("{}", size))]),
    }
}

/// 紧凑体积对：单位一致时拼成 `8.4/20.0 MB`，否则 `850.0 KB/2.0 MB`。
fn compact_bytes_pair(downloaded: u64, total: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * KB;
    const GB: f64 = MB * KB;
    let (d, t) = (downloaded as f64, total as f64);
    if t >= GB && d >= GB {
        format!("{:.1}/{:.1} GB", d / GB, t / GB)
    } else if t >= MB && d >= MB {
        format!("{:.1}/{:.1} MB", d / MB, t / MB)
    } else if t >= KB && d >= KB {
        format!("{:.1}/{:.1} KB", d / KB, t / KB)
    } else if t < KB && d < KB {
        format!("{d:.0}/{t:.0} B")
    } else {
        format!("{}/{}", bytes_label(downloaded), bytes_label(total))
    }
}

/// 四阶段 + 实时网速下载文案（原位视频块与剪藏列表共用）：
/// `解析视频地址…` → `下载中 42% · 8.4/20.0 MB · 6.2 MB/s` → `整理视频…`。
pub(crate) fn video_download_status_text(
    phase: &str,
    cancelling: bool,
    downloaded: u64,
    total: Option<u64>,
    speed_bps: Option<u64>,
) -> String {
    if cancelling {
        return crate::i18n::t("正在取消…").to_string();
    }
    match phase {
        "resolve" => crate::i18n::t("解析视频地址…").to_string(),
        "finalize" | "remux" => crate::i18n::t("整理视频…").to_string(),
        "retry" => crate::i18n::t("重试中…").to_string(),
        _ => {
            if downloaded == 0 {
                return crate::i18n::t("解析视频地址…").to_string();
            }
            let mut text = match total.filter(|value| *value > 0) {
                Some(total) => crate::i18n::tf("下载中 {}% · {}", &[("0", format!("{}", (downloaded.saturating_mul(100) / total).min(100))), ("1", format!("{}", compact_bytes_pair(downloaded, total)))]),
                None => crate::i18n::tf("下载中 · {}", &[("0", format!("{}", bytes_label(downloaded)))]),
            };
            if let Some(speed) = speed_bps.filter(|bps| *bps > 0) {
                text.push_str(&format!(" · {}/s", bytes_label(speed)));
            }
            text
        }
    }
}

/// 下载失败的用户可读文案：中文人话 + 下一步动作，不把 yt-dlp 原始报错直接抛给界面。
#[cfg(not(target_family = "wasm"))]
pub fn download_error_text(error: &fullfold_core::video::VideoError) -> String {
    use fullfold_core::video::VideoError as E;
    match error {
        E::EngineMissing(_) => {
            crate::i18n::t("视频引擎未安装：到 设置 → 高级 → 视频下载引擎 一键安装，或从本地文件导入后重试。")
                .to_string()
        }
        E::LoginRequired(_) => {
            crate::i18n::t(VIDEO_LOGIN_REQUIRED_HINT).to_string()
        }
        E::LinkExpired(_) => crate::i18n::t(VIDEO_LINK_EXPIRED_HINT).to_string(),
        E::DrmProtected(_) => crate::i18n::t("该视频受 DRM 保护，无法下载。").to_string(),
        E::RegionBlocked(_) => crate::i18n::t("该视频在当前地区不可用。").to_string(),
        E::Unsupported(_) => {
            crate::i18n::t("这个链接暂不支持下载：可能是直播、已删除或不支持的站点。").to_string()
        }
        E::Network(_) => {
            crate::i18n::t("网络中断或站点无响应：检查网络（或代理设置）后重试。").to_string()
        }
        E::Cancelled => crate::i18n::t("已取消下载").to_string(),
        E::Other(message) if starts_with_cjk(message) => message.clone(),
        // 未识别的 yt-dlp 英文原始报错（snippet）只进日志，界面给通用人话。
        E::Other(_) => crate::i18n::t("下载失败：未识别的错误，可重试；若持续失败请查看日志。").to_string(),
    }
}

/// 引擎安装/导入失败的文案：同样禁止透出英文 stderr、SHA-256 与 ffprobe 等黑话。
#[cfg(not(target_family = "wasm"))]
pub fn engine_error_text(error: &fullfold_core::video::VideoError) -> String {
    use fullfold_core::video::VideoError as E;
    match error {
        E::Cancelled => crate::i18n::t("已取消安装").to_string(),
        E::EngineMissing(_) => {
            crate::i18n::t("当前平台暂不提供这个引擎的下载源：可以改用「从本地文件导入」。").to_string()
        }
        E::Network(_) => {
            crate::i18n::t("网络中断或下载源不可达：已尝试国内镜像；检查网络/代理后可点「重试」。").to_string()
        }
        E::Other(message) if starts_with_cjk(message) => message.clone(),
        E::LoginRequired(_)
        | E::LinkExpired(_)
        | E::DrmProtected(_)
        | E::RegionBlocked(_)
        | E::Unsupported(_) => {
            crate::i18n::t("安装没能完成：可以点「重试」，或改用「从本地文件导入」。").to_string()
        }
        E::Other(_) => {
            crate::i18n::t("安装没能完成：可以点「重试」，或改用「从本地文件导入」。").to_string()
        }
    }
}

fn starts_with_cjk(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_first_url_in_pasted_text() {
        assert_eq!(
            url_from_text("看这个 https://x.com/example/status/123 太强了").as_deref(),
            Some("https://x.com/example/status/123")
        );
        assert_eq!(
            url_from_text("（https://m.weibo.cn/detail/4890000000000000）。").as_deref(),
            Some("https://m.weibo.cn/detail/4890000000000000")
        );
        assert_eq!(
            url_from_text("https://www.xiaohongshu.com/explore/abc?x=1").as_deref(),
            Some("https://www.xiaohongshu.com/explore/abc?x=1")
        );
    }

    #[test]
    fn ignores_non_urls_and_bare_hosts() {
        assert_eq!(url_from_text("普通文字没有链接"), None);
        assert_eq!(url_from_text("https://localhost/thing"), None);
        assert_eq!(url_from_text("ftp://example.com/a"), None);
        assert_eq!(url_from_text("https://example.com"), Some("https://example.com".into()));
        // 多段文本取第一个合法链接。
        assert_eq!(
            url_from_text("先说一句\nhttps://example.com/v/1\nhttps://example.com/v/2").as_deref(),
            Some("https://example.com/v/1")
        );
    }

    #[test]
    fn video_url_from_text_only_accepts_video_links() {
        // 普通网页链接不得进入视频秒存（回归：曾经所有 http(s) 都会被当成视频）。
        assert_eq!(video_url_from_text("看看这篇 https://example.com/article"), None);
        assert_eq!(
            video_url_from_text("https://www.zhihu.com/question/123"),
            None
        );
        assert_eq!(
            video_url_from_text("https://x.com/NASA/status/2124903027370774900").as_deref(),
            Some("https://x.com/NASA/status/2124903027370774900")
        );
        assert_eq!(
            video_url_from_text("https://twitter.com/user/status/1 转发").as_deref(),
            Some("https://twitter.com/user/status/1")
        );
        assert_eq!(
            video_url_from_text("https://m.weibo.cn/detail/4890000000000000").is_some(),
            true
        );
        assert_eq!(
            video_url_from_text("https://xhslink.com/a/AbCdE").is_some(),
            true
        );
        // 直链媒体文件（查询串不影响判定，扩展名不区分大小写）。
        assert_eq!(
            video_url_from_text("https://cdn.example.com/clip.MP4?token=x").as_deref(),
            Some("https://cdn.example.com/clip.MP4?token=x")
        );
        assert_eq!(
            video_url_from_text("https://example.com/live/index.m3u8").is_some(),
            true
        );
        // 只有普通链接时保持原行为：交给图片导入，不触发秒存。
        assert_eq!(video_url_from_text("https://example.com/v/1").is_none(), true);
    }

    #[test]
    fn direct_media_detection_ignores_host_and_plain_pages() {
        assert!(is_direct_media("https://example.com/a/b.webm"));
        assert!(!is_direct_media("https://example.com/a/b.html"));
        assert!(!is_direct_media("https://example.com"));
        assert!(!is_direct_media("https://clip.mp4.example.com/page"), "只看路径不看域名");
        assert!(!is_direct_media("not a url"));
    }

    #[test]
    fn progress_label_distinguishes_connecting_from_download() {
        assert_eq!(super::download_progress_label(0, Some(100)), "连接中…");
        assert_eq!(super::download_progress_label(512, None), "下载中 · 512 B");
        assert_eq!(super::download_progress_label(512, Some(1024)), "下载中 50% · 512 B / 1.0 KB");
    }

    #[test]
    fn bytes_label_is_human_readable() {
        assert_eq!(bytes_label(512), "512 B");
        assert_eq!(bytes_label(23_634_477), "22.5 MB");
        assert_eq!(bytes_label(178_508_676), "170.2 MB");
        // GB 也保留一位小数（与 KB/MB 一致）。
        assert_eq!(bytes_label(3_221_225_472), "3.0 GB");
    }

    #[test]
    fn download_error_text_is_human_readable_and_keeps_chinese_details() {
        use fullfold_core::video::VideoError as E;
        // 类别映射为中文人话 + 下一步动作，不暴露原始 stderr。
        let network = download_error_text(&E::Network(
            "ERROR: unable to download video data: HTTP Error 503".to_string(),
        ));
        assert!(network.contains("网络"), "{network}");
        assert!(!network.contains("HTTP Error"), "{network}");
        let login = download_error_text(&E::LoginRequired(
            "ERROR: Sign in to confirm you're not a bot".to_string(),
        ));
        assert!(login.contains("登录或权限"), "{login}");
        assert!(login.contains("打开原网页确认"), "{login}");
        assert!(login.contains("拖入 Fullfold"), "{login}");
        assert!(!login.contains("按需媒体交付"), "{login}");
        assert!(!login.contains("Sign in"), "{login}");
        // 登录受限提示必须继续触发「打开原网页」入口；优先真实视频页，再回退条目来源页，
        // 只有可打开的 http(s) 页面才显示，媒体直链/非法值都不算。
        let login_reason = download_error_text(&E::LoginRequired("HTTP 401".into()));
        let media = Some("https://video.twimg.com/ext_tw_video/1/v.mp4");
        assert_eq!(
            download_failure_source_url(
                &login_reason,
                "https://x.com/alice/status/1",
                media,
                Some("https://x.com/alice/status/1"),
            ),
            Some("https://x.com/alice/status/1".to_string())
        );
        // item_source_url 缺失但 video_page_url 有效：仍提供原网页入口。
        assert_eq!(
            download_failure_source_url(
                &login_reason,
                "https://x.com/alice/status/2",
                media,
                None,
            ),
            Some("https://x.com/alice/status/2".to_string())
        );
        // video_page_url 只是媒体直链/非法时回退到有效的 item_source_url。
        for invalid_page in [
            "",
            "   ",
            "javascript:alert(1)",
            "https://video.twimg.com/ext_tw_video/1/v.mp4",
        ] {
            assert_eq!(
                download_failure_source_url(
                    &login_reason,
                    invalid_page,
                    media,
                    Some("https://example.com/post/1"),
                ),
                Some("https://example.com/post/1".to_string()),
                "应回退到可打开的条目来源页：{invalid_page:?}"
            );
        }
        // 两者都无效（缺省、非法协议或媒体直链）：不显示原网页入口。
        for (page, source) in [
            ("", None),
            ("   ", None),
            ("javascript:alert(1)", None),
            ("https://video.twimg.com/ext_tw_video/1/v.mp4", None),
            ("https://video.twimg.com/ext_tw_video/1/v.mp4", Some("")),
            (
                "https://video.twimg.com/ext_tw_video/1/v.mp4",
                Some("javascript:alert(1)"),
            ),
            (
                "https://video.twimg.com/ext_tw_video/1/v.mp4",
                Some("https://video.twimg.com/ext_tw_video/1/v.mp4"),
            ),
        ] {
            assert_eq!(
                download_failure_source_url(&login_reason, page, media, source),
                None,
                "没有可打开的来源网页时不得显示入口：page={page:?}, source={source:?}"
            );
        }
        let unsupported = download_error_text(&E::Unsupported("Unsupported URL".into()));
        assert!(unsupported.contains("不支持"), "{unsupported}");
        // 取消文案供「已取消」判定复用，不得改动。
        assert_eq!(download_error_text(&E::Cancelled), "已取消下载");
        // 已是中文的 Other（落盘 / 路径类）原样保留，便于用户理解。
        let chinese = download_error_text(&E::Other("落盘失败：磁盘已满".into()));
        assert_eq!(chinese, "落盘失败：磁盘已满");
        // 未识别的英文原始报错折叠为通用的可重试提示。
        let raw = download_error_text(&E::Other("ERROR: something odd".into()));
        assert!(raw.contains("可重试"), "{raw}");
        assert!(!raw.contains("something odd"), "{raw}");
        // 英文报错里夹中文（如视频标题）也不能整句透出。
        let mixed = download_error_text(&E::Other(
            "ERROR: Unsupported URL: https://example.com/中文标题".into(),
        ));
        assert!(mixed.contains("未识别"), "{mixed}");
    }
}
