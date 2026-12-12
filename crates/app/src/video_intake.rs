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
    fullfold_core::video::detect_platform(url).is_some() || is_direct_media(url)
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

/// 把字节数格式化成提示文案（B / KB / MB / GB）。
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
        format!("{:.2} GB", value / KB / KB / KB)
    }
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
    fn bytes_label_is_human_readable() {
        assert_eq!(bytes_label(512), "512 B");
        assert_eq!(bytes_label(23_634_477), "22.5 MB");
        assert_eq!(bytes_label(178_508_676), "170.2 MB");
    }
}
