//! 全仓唯一的站点/平台域名、展示名、防盗链 Referer 与视频平台识别真相源。
//!
//! 零平台/UI 依赖，原生桌面端、CLI、本地桥与 `wasm32` 网页演示共用本模块，
//! 杜绝各 crate 重复维护域名表造成漂移。

/// 需要（或强烈建议）一次性登录态的平台：这些站点下载前通常要求登录会话。
///
/// 桌面端按此表决定要不要向扩展索要一次性 Cookie；桥侧会话端点也只接受
/// 表中的平台，避免通道被当成通用 Cookie 转发器。
pub const VIDEO_SESSION_PLATFORMS: &[&str] = &["x", "weibo", "xiaohongshu", "bilibili"];

/// 微信图床/头像精确白名单：只认明确子域，`evil-mmbiz.qpic.cn` 之类冒名域名不借公众号 Referer。
const WECHAT_IMAGE_HOSTS: &[&str] = &[
    "mmbiz.qpic.cn",
    "mmecoa.qpic.cn",
    "mmsns.qpic.cn",
    "mmbiz.qlogo.cn",
    "wx.qlogo.cn",
    "res.wx.qq.com",
];

/// 判断主机名是否命中指定域名（精确相等或落在点边界子域下），避免 `evil-twitter.com` 误命中。
pub fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// 从任意 URL（支持带或不带 `scheme://`）中提取小写主机名，自动剥离 userinfo 与端口。
pub fn extract_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rest = trimmed
        .split_once("://")
        .map(|(_, after)| after)
        .unwrap_or(trimmed);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        host_port.split(']').next().unwrap_or("").trim_start_matches('[')
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let lower = host.to_ascii_lowercase();
    (!lower.is_empty()).then_some(lower)
}

/// 仅对 `http://` / `https://` URL 提取小写主机名。
pub fn extract_http_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower_prefix = trimmed.get(..8).unwrap_or(trimmed).to_ascii_lowercase();
    if !(lower_prefix.starts_with("http://") || lower_prefix.starts_with("https://")) {
        return None;
    }
    extract_host(trimmed)
}

/// 统一来源站点展示名：列表卡、瀑布流、图片详情与阅读区共用同一份品牌白名单。
///
/// 只认正文主域，`developer.x.com` / `live.bilibili.com` / `open.weixin.qq.com` 等保持去 `www.` 的原主机名。
pub fn display_site_name(url: Option<&str>) -> Option<String> {
    let host = extract_host(url?)?;
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if host.is_empty() {
        return None;
    }
    let brand = match host {
        "x.com" | "mobile.x.com" | "pro.x.com" | "twitter.com" | "mobile.twitter.com" => "X",
        "unsplash.com" | "images.unsplash.com" | "plus.unsplash.com" => "Unsplash",
        "xiaohongshu.com" | "xhslink.com" => "小红书",
        "mp.weixin.qq.com" => "微信公众号",
        "bilibili.com" | "m.bilibili.com" | "t.bilibili.com" | "space.bilibili.com"
        | "b23.tv" => "哔哩哔哩",
        "okjike.com" | "m.okjike.com" => "即刻",
        "t.me" | "telegram.me" | "telegram.dog" => "Telegram",
        "substack.com" => "Substack",
        _ if host.ends_with(".substack.com") => "Substack",
        _ => return Some(host.to_string()),
    };
    Some(brand.to_string())
}

/// 按 URL 推断支持的视频平台标识（`x` / `weibo` / `xiaohongshu` / `bilibili`）；
/// 未命中返回 `None`。
pub fn detect_video_platform(url: &str) -> Option<&'static str> {
    let host = extract_http_host(url)?;
    if host_matches(&host, "x.com") || host_matches(&host, "twitter.com") || host == "t.co" {
        Some("x")
    } else if host_matches(&host, "weibo.com") || host_matches(&host, "weibo.cn") {
        Some("weibo")
    } else if host_matches(&host, "xiaohongshu.com") || host_matches(&host, "xhslink.com") {
        Some("xiaohongshu")
    } else if host_matches(&host, "bilibili.com") || host_matches(&host, "b23.tv") {
        Some("bilibili")
    } else {
        None
    }
}

/// 将 `yt-dlp` 的提取器名称归一到标准视频平台标识。
pub fn normalize_video_extractor(extractor: &str) -> String {
    let lower = extractor.to_ascii_lowercase();
    if lower.contains("twitter") || lower == "x" {
        "x".to_string()
    } else if lower.contains("weibo") {
        "weibo".to_string()
    } else if lower.contains("xiaohongshu") || lower.contains("redbook") {
        "xiaohongshu".to_string()
    } else if lower.contains("bilibili") || lower.contains("bili") {
        "bilibili".to_string()
    } else {
        lower
    }
}

/// 视频平台标识 → 界面中文展示名。
pub fn video_platform_display_name(platform: &str) -> Option<&'static str> {
    match platform {
        "x" => Some("X"),
        "weibo" => Some("微博"),
        "xiaohongshu" => Some("小红书"),
        "bilibili" => Some("哔哩哔哩"),
        _ => None,
    }
}

/// 该视频平台下载时是否允许走一次性登录态转交通道。
pub fn video_platform_needs_session(platform: &str) -> bool {
    VIDEO_SESSION_PLATFORMS.contains(&platform.trim().to_ascii_lowercase().as_str())
}

/// 根据图床主机名返回防盗链兜底 Referer；不需要固定 Referer 时返回 `None`。
pub fn anti_hotlink_referer_for_host(host: &str) -> Option<&'static str> {
    let lower = host.to_ascii_lowercase();
    if host_matches(&lower, "hdslb.com")
        || host_matches(&lower, "biliimg.com")
        || host_matches(&lower, "bilivideo.com")
    {
        Some("https://www.bilibili.com/")
    } else if host_matches(&lower, "xhscdn.com") || host_matches(&lower, "xiaohongshu.com") {
        Some("https://www.xiaohongshu.com/")
    } else if WECHAT_IMAGE_HOSTS.contains(&lower.as_str()) {
        Some("https://mp.weixin.qq.com/")
    } else if host_matches(&lower, "zhimg.com") {
        Some("https://www.zhihu.com/")
    } else if host_matches(&lower, "twimg.com") {
        Some("https://x.com/")
    } else if host_matches(&lower, "unsplash.com") {
        Some("https://unsplash.com/")
    } else {
        None
    }
}

/// 根据图片 URL 返回防盗链兜底 Referer。
pub fn anti_hotlink_referer(image_url: &str) -> Option<&'static str> {
    let host = extract_http_host(image_url)?;
    anti_hotlink_referer_for_host(&host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_site_name_maps_canonical_domains_only() {
        assert_eq!(display_site_name(Some("https://x.com/alice/status/1")).as_deref(), Some("X"));
        assert_eq!(display_site_name(Some("https://mobile.twitter.com/a")).as_deref(), Some("X"));
        assert_eq!(
            display_site_name(Some("https://developer.x.com/docs")).as_deref(),
            Some("developer.x.com")
        );
        assert_eq!(
            display_site_name(Some("https://www.xiaohongshu.com/explore/1")).as_deref(),
            Some("小红书")
        );
        assert_eq!(
            display_site_name(Some("https://mp.weixin.qq.com/s/abc")).as_deref(),
            Some("微信公众号")
        );
        assert_eq!(
            display_site_name(Some("https://open.weixin.qq.com/x")).as_deref(),
            Some("open.weixin.qq.com")
        );
        assert_eq!(
            display_site_name(Some("https://b23.tv/abc")).as_deref(),
            Some("哔哩哔哩")
        );
        assert_eq!(
            display_site_name(Some("https://live.bilibili.com/1")).as_deref(),
            Some("live.bilibili.com")
        );
        assert_eq!(
            display_site_name(Some("https://images.unsplash.com/photo-1")).as_deref(),
            Some("Unsplash")
        );
        assert_eq!(
            display_site_name(Some("https://m.okjike.com/originalPosts/1")).as_deref(),
            Some("即刻")
        );
        assert_eq!(
            display_site_name(Some("https://t.me/telegram/400?embed=1")).as_deref(),
            Some("Telegram")
        );
        assert_eq!(
            display_site_name(Some("https://simonw.substack.com/p/example")).as_deref(),
            Some("Substack")
        );
        assert_eq!(
            display_site_name(Some("https://notes.example.com/p/example")).as_deref(),
            Some("notes.example.com")
        );
    }

    #[test]
    fn detect_video_platform_enforces_domain_boundaries() {
        assert_eq!(detect_video_platform("https://x.com/u/status/1"), Some("x"));
        assert_eq!(detect_video_platform("https://t.co/abc"), Some("x"));
        assert_eq!(detect_video_platform("https://m.weibo.cn/detail/1"), Some("weibo"));
        assert_eq!(detect_video_platform("https://xhslink.com/a/b"), Some("xiaohongshu"));
        assert_eq!(detect_video_platform("https://www.bilibili.com/video/BV1xx"), Some("bilibili"));
        assert_eq!(detect_video_platform("https://b23.tv/abc"), Some("bilibili"));
        assert_eq!(detect_video_platform("https://eviltwitter.com/x"), None);
        assert_eq!(detect_video_platform("https://evilbilibili.com/video"), None);
        assert_eq!(detect_video_platform("ftp://x.com/u"), None);
    }

    #[test]
    fn video_sessions_cover_all_supported_platforms() {
        for platform in ["x", "weibo", "xiaohongshu", "bilibili"] {
            assert!(
                video_platform_needs_session(platform),
                "{platform} 应允许一次性登录态转交"
            );
            assert!(video_platform_display_name(platform).is_some());
        }
        assert!(video_platform_needs_session(" Xiaohongshu "));
        assert!(!video_platform_needs_session("generic"));
        assert!(!video_platform_needs_session("tiktok"));
        // 提取器名称归一：XxxBilibili → bilibili，大小写不敏感。
        assert_eq!(normalize_video_extractor("Bilibili"), "bilibili");
        assert_eq!(normalize_video_extractor("BiliBiliBangumi"), "bilibili");
        assert_eq!(normalize_video_extractor("Twitter"), "x");
        assert_eq!(normalize_video_extractor("Weibo"), "weibo");
        assert_eq!(normalize_video_extractor("XiaoHongShu"), "xiaohongshu");
    }

    #[test]
    fn anti_hotlink_referer_matches_known_cdns_and_blocks_spoofs() {
        assert_eq!(
            anti_hotlink_referer("https://i0.hdslb.com/bfs/archive/1.jpg"),
            Some("https://www.bilibili.com/")
        );
        assert_eq!(anti_hotlink_referer("https://evil-hdslb.com/1.jpg"), None);
        assert_eq!(
            anti_hotlink_referer("https://mmbiz.qpic.cn/mmbiz_png/1"),
            Some("https://mp.weixin.qq.com/")
        );
        assert_eq!(anti_hotlink_referer("https://evil-mmbiz.qpic.cn/1"), None);
        assert_eq!(
            anti_hotlink_referer("https://sns-webpic-qc.xhscdn.com/1.jpg"),
            Some("https://www.xiaohongshu.com/")
        );
    }
}
