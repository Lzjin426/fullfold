//! 内置浏览器插件版本与「旧插件」判定。
//!
//! 编译期读取 `extension/public/manifest.json` 作为内置最新版本；桥按浏览器记录
//! 插件实际上报的版本（持久化在配置目录，不涉及用户图库）。设置页与启动提示都
//! 以「浏览器列表」为单位判定，任何一台浏览器落后都算旧，避免一个浏览器的更新
//! 掩盖另一个。

use std::sync::OnceLock;
use web_time::SystemTime;

use fullfold_bridge::ExtensionBrowserReport;

/// 编译期内置的插件清单版本；解析失败时为 `None`。
pub(crate) fn bundled_version() -> Option<&'static str> {
    static BUNDLED: OnceLock<Option<String>> = OnceLock::new();
    BUNDLED
        .get_or_init(|| {
            parse_manifest_version(include_str!("../../../extension/public/manifest.json"))
        })
        .as_deref()
}

/// 配置目录里的浏览器上报文件路径（与 `settings.json` 同目录，与用户图库无关）。
pub(crate) fn reports_path() -> Option<std::path::PathBuf> {
    crate::settings::config_dir().map(|dir| fullfold_bridge::reports_path(dir))
}

/// 读取上次会话记录的浏览器插件版本；文件缺失或损坏时返回空列表。
pub(crate) fn load_reports() -> Vec<ExtensionBrowserReport> {
    reports_path()
        .map(|path| fullfold_bridge::load_extension_reports(&path))
        .unwrap_or_default()
}

/// 从 manifest JSON 文本里取三段式版本号；缺失或格式不对返回 `None`。
pub(crate) fn parse_manifest_version(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let version = value.get("version")?.as_str()?.trim();
    parse_version(version)?;
    Some(version.to_string())
}

/// 按「数字.数字.数字」解析版本；其他写法返回 `None`。
fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 已知插件版本是否比内置最新版旧；任一版本未知或解析失败都不提示（绝不误报）。
pub(crate) fn should_prompt_update(known: Option<&str>, bundled: Option<&str>) -> bool {
    match (
        known.and_then(parse_version),
        bundled.and_then(parse_version),
    ) {
        (Some(known), Some(bundled)) => known < bundled,
        _ => false,
    }
}

/// 一个落后于内置版本的浏览器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutdatedBrowser {
    /// 浏览器标识（`chrome` / `edge` / ...）。
    pub browser: String,
    /// 已知版本；老插件不带版本头时为 `None`。
    pub version: Option<String>,
}

/// 找出所有落后的浏览器：版本更旧，或是升级前不带版本头的老插件。
///
/// 内置版本不可解析 / 缺失时一律返回空列表（没有目标版本就不误报）。
pub(crate) fn outdated_browsers(
    reports: &[ExtensionBrowserReport],
    bundled: Option<&str>,
) -> Vec<OutdatedBrowser> {
    if bundled.and_then(parse_version).is_none() {
        return Vec::new();
    }
    let mut outdated: Vec<OutdatedBrowser> = reports
        .iter()
        .filter_map(|report| match report.version.as_deref() {
            Some(_) => should_prompt_update(report.version.as_deref(), bundled).then(|| {
                OutdatedBrowser {
                    browser: report.browser.clone(),
                    version: report.version.clone(),
                }
            }),
            // 不带版本头的插件必然是升级前的老版本；只有内置版本可解析时才算数。
            None => Some(OutdatedBrowser {
                browser: report.browser.clone(),
                version: None,
            }),
        })
        .collect();
    outdated.sort_by(|a, b| a.browser.cmp(&b.browser));
    outdated
}

/// 同一批（内置版本 + 各浏览器版本）的提示签名；版本不变就不重复打扰。
pub(crate) fn prompt_signature(outdated: &[OutdatedBrowser], bundled: &str) -> String {
    let items = outdated
        .iter()
        .map(|browser| {
            format!(
                "{}={}",
                browser.browser,
                browser.version.as_deref().unwrap_or("unknown")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{bundled}|{items}")
}

/// 启动提示决策：有落后浏览器且这一批版本没提示过时返回要记录的签名。
pub(crate) fn startup_prompt(
    reports: &[ExtensionBrowserReport],
    bundled: Option<&str>,
    prompted: Option<&str>,
) -> Option<String> {
    let bundled = bundled?;
    let outdated = outdated_browsers(reports, Some(bundled));
    if outdated.is_empty() {
        return None;
    }
    let signature = prompt_signature(&outdated, bundled);
    (prompted != Some(signature.as_str())).then_some(signature)
}

/// 面向界面的浏览器名。
pub(crate) fn browser_label(browser: &str) -> String {
    match browser {
        "chrome" => "Chrome".to_string(),
        "edge" => "Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "safari" => "Safari".to_string(),
        "ego" => "ego".to_string(),
        "opera" => "Opera".to_string(),
        "other" => crate::i18n::t("其他浏览器").to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => crate::i18n::t("其他浏览器").to_string(),
            }
        }
    }
}

/// 旧插件摘要，如「Chrome v0.2.0、Edge（版本未知）」。
pub(crate) fn outdated_summary(outdated: &[OutdatedBrowser]) -> String {
    outdated
        .iter()
        .map(|browser| match &browser.version {
            Some(version) => format!("{} v{version}", browser_label(&browser.browser)),
            None => crate::i18n::tf("{}（版本未知）", &[("0", format!("{}", browser_label(&browser.browser)))]),
        })
        .collect::<Vec<_>>()
        .join("、")
}

/// 最近连接时间的简短相对文案；系统时钟回拨时按「刚刚」处理。
pub(crate) fn seen_age(now: SystemTime, seen: SystemTime) -> String {
    let secs = now.duration_since(seen).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => crate::i18n::t("刚刚").to_string(),
        60..=3599 => crate::i18n::tf("{} 分钟前", &[("0", format!("{}", secs / 60))]),
        3600..=86_399 => crate::i18n::tf("{} 小时前", &[("0", format!("{}", secs / 3600))]),
        86_400..=2_591_999 => crate::i18n::tf("{} 天前", &[("0", format!("{}", secs / 86_400))]),
        _ => crate::i18n::tf("{} 个月前", &[("0", format!("{}", secs / 2_592_000))]),
    }
}

#[cfg(test)]
#[path = "../tests/unit/extension_version_tests.rs"]
mod tests;
