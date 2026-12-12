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
    fn bytes_label_is_human_readable() {
        assert_eq!(bytes_label(512), "512 B");
        assert_eq!(bytes_label(23_634_477), "22.5 MB");
        assert_eq!(bytes_label(178_508_676), "170.2 MB");
    }
}
