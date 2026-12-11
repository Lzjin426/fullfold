//! 内置浏览器插件版本与「旧插件」判定。
//!
//! 编译期读取 `extension/public/manifest.json` 作为内置最新版本；桥按浏览器记录
//! 插件实际上报的版本（持久化在配置目录，不涉及用户图库）。设置页与启动提示都
//! 以「浏览器列表」为单位判定，任何一台浏览器落后都算旧，避免一个浏览器的更新
//! 掩盖另一个。

use std::sync::OnceLock;
use std::time::SystemTime;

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
        "other" => "其他浏览器".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "其他浏览器".to_string(),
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
            None => format!("{}（版本未知）", browser_label(&browser.browser)),
        })
        .collect::<Vec<_>>()
        .join("、")
}

/// 最近连接时间的简短相对文案；系统时钟回拨时按「刚刚」处理。
pub(crate) fn seen_age(now: SystemTime, seen: SystemTime) -> String {
    let secs = now.duration_since(seen).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => "刚刚".to_string(),
        60..=3599 => format!("{} 分钟前", secs / 60),
        3600..=86_399 => format!("{} 小时前", secs / 3600),
        86_400..=2_591_999 => format!("{} 天前", secs / 86_400),
        _ => format!("{} 个月前", secs / 2_592_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn report(browser: &str, version: Option<&str>) -> ExtensionBrowserReport {
        ExtensionBrowserReport {
            browser: browser.to_string(),
            version: version.map(str::to_string),
            seen_at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        }
    }

    #[test]
    fn manifest_version_parses_three_segments_only() {
        assert_eq!(
            super::parse_manifest_version(r#"{"version": "0.2.1"}"#).as_deref(),
            Some("0.2.1")
        );
        assert_eq!(
            super::parse_manifest_version(r#"{"version": " 0.2.1 "}"#).as_deref(),
            Some("0.2.1")
        );
        assert_eq!(super::parse_manifest_version(r#"{"version": "0.2"}"#), None);
        assert_eq!(
            super::parse_manifest_version(r#"{"version": "0.2.1.4"}"#),
            None
        );
        assert_eq!(
            super::parse_manifest_version(r#"{"version": "v0.2.1"}"#),
            None
        );
        assert_eq!(super::parse_manifest_version(r#"{"version": 2}"#), None);
        assert_eq!(super::parse_manifest_version(r#"{"name": "x"}"#), None);
        assert_eq!(super::parse_manifest_version("not json"), None);
    }

    #[test]
    fn update_prompt_only_when_known_is_older() {
        // 未知（旧插件不带版本头）不参与数字比较，但不等于“不提示”。
        assert!(!super::should_prompt_update(None, Some("0.2.1")));
        // 更旧 → 提示。
        assert!(super::should_prompt_update(Some("0.2.0"), Some("0.2.1")));
        assert!(super::should_prompt_update(Some("0.1.9"), Some("0.2.0")));
        assert!(super::should_prompt_update(Some("1.0.0"), Some("1.0.1")));
        // 相同或更新 → 不提示。
        assert!(!super::should_prompt_update(Some("0.2.1"), Some("0.2.1")));
        assert!(!super::should_prompt_update(Some("0.2.2"), Some("0.2.1")));
        assert!(!super::should_prompt_update(Some("0.3.0"), Some("0.2.9")));
        // 内置版本未知或格式异常 → 不提示。
        assert!(!super::should_prompt_update(Some("0.2.0"), None));
        assert!(!super::should_prompt_update(Some("0.2.0"), Some("latest")));
        assert!(!super::should_prompt_update(Some("bad"), Some("0.2.1")));
    }

    #[test]
    fn outdated_browsers_mix_versions_without_masking() {
        let reports = vec![
            report("chrome", Some("0.2.0")),
            report("edge", Some("0.2.1")),
            report("firefox", Some("0.1.9")),
            report("safari", None),
        ];
        let outdated = super::outdated_browsers(&reports, Some("0.2.1"));
        assert_eq!(
            outdated,
            vec![
                super::OutdatedBrowser {
                    browser: "chrome".into(),
                    version: Some("0.2.0".into())
                },
                super::OutdatedBrowser {
                    browser: "firefox".into(),
                    version: Some("0.1.9".into())
                },
                super::OutdatedBrowser {
                    browser: "safari".into(),
                    version: None
                },
            ],
            "只要有一个浏览器旧就提示，更新过的 Edge 不能掩盖其它"
        );
        // 全部最新 → 空。
        assert!(super::outdated_browsers(
            &[report("chrome", Some("0.2.1"))],
            Some("0.2.1")
        )
        .is_empty());
        // 内置版本不可用 → 一律不报。
        assert!(super::outdated_browsers(&reports, None).is_empty());
        assert!(super::outdated_browsers(&reports, Some("latest")).is_empty());
    }

    #[test]
    fn startup_prompt_only_fires_once_per_version_batch() {
        let reports = vec![report("chrome", Some("0.2.0")), report("edge", Some("0.2.1"))];
        let signature = super::startup_prompt(&reports, Some("0.2.1"), None).expect("首次应提示");
        assert_eq!(signature, "0.2.1|chrome=0.2.0");
        // 同一批版本再次启动：安静。
        assert_eq!(
            super::startup_prompt(&reports, Some("0.2.1"), Some(&signature)),
            None
        );
        // 另一个浏览器也落后：批次变化，重新提示。
        let reports = vec![
            report("chrome", Some("0.2.0")),
            report("edge", Some("0.2.0")),
        ];
        let next = super::startup_prompt(&reports, Some("0.2.1"), Some(&signature))
            .expect("批次变化应再次提示");
        assert_eq!(next, "0.2.1|chrome=0.2.0,edge=0.2.0");
        // 内置版本升级：签名变化，再次提示。
        let next = super::startup_prompt(&reports, Some("0.2.2"), Some(&next))
            .expect("内置版本升级应再次提示");
        assert_eq!(next, "0.2.2|chrome=0.2.0,edge=0.2.0");
        // 没有落后浏览器：不提示。
        assert_eq!(
            super::startup_prompt(
                &[report("chrome", Some("0.2.1"))],
                Some("0.2.1"),
                None
            ),
            None
        );
        // 内置版本解析失败：不提示。
        assert_eq!(super::startup_prompt(&reports, Some("latest"), None), None);
        assert_eq!(super::startup_prompt(&reports, None, None), None);
    }

    #[test]
    fn prompt_signature_is_stable_and_ordered() {
        let outdated = vec![
            super::OutdatedBrowser {
                browser: "edge".into(),
                version: Some("0.2.0".into()),
            },
            super::OutdatedBrowser {
                browser: "chrome".into(),
                version: None,
            },
        ];
        assert_eq!(
            super::prompt_signature(&outdated, "0.2.1"),
            "0.2.1|edge=0.2.0,chrome=unknown"
        );
    }

    #[test]
    fn browser_labels_and_summary_are_human_readable() {
        assert_eq!(super::browser_label("chrome"), "Chrome");
        assert_eq!(super::browser_label("edge"), "Edge");
        assert_eq!(super::browser_label("firefox"), "Firefox");
        assert_eq!(super::browser_label("safari"), "Safari");
        assert_eq!(super::browser_label("ego"), "ego");
        assert_eq!(super::browser_label("arc"), "Arc");
        assert_eq!(super::browser_label("other"), "其他浏览器");
        let summary = super::outdated_summary(&[
            super::OutdatedBrowser {
                browser: "chrome".into(),
                version: Some("0.2.0".into()),
            },
            super::OutdatedBrowser {
                browser: "edge".into(),
                version: None,
            },
        ]);
        assert_eq!(summary, "Chrome v0.2.0、Edge（版本未知）");
    }

    #[test]
    fn seen_age_is_short_and_never_negative() {
        let now = UNIX_EPOCH + Duration::from_secs(10_000_000);
        assert_eq!(super::seen_age(now, now), "刚刚");
        assert_eq!(
            super::seen_age(now, now - Duration::from_secs(120)),
            "2 分钟前"
        );
        assert_eq!(
            super::seen_age(now, now - Duration::from_secs(7_200)),
            "2 小时前"
        );
        assert_eq!(
            super::seen_age(now, now - Duration::from_secs(3 * 86_400)),
            "3 天前"
        );
        assert_eq!(
            super::seen_age(now, now - Duration::from_secs(70 * 86_400)),
            "2 个月前"
        );
        // 系统时钟回拨：未来时间按「刚刚」。
        assert_eq!(
            super::seen_age(now, now + Duration::from_secs(60)),
            "刚刚"
        );
    }

    #[test]
    fn bundled_manifest_is_present_and_well_formed() {
        let version = super::bundled_version().expect("内置 manifest 必须能解析出版本");
        assert!(
            super::parse_version(version).is_some(),
            "内置插件版本必须是三段式数字：{version}"
        );
    }
}
