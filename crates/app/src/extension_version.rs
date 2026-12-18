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

/// 桥未启动时只从持久化文件移除单个浏览器记录（不触碰任何 token/授权）。
pub(crate) fn remove_report_record(browser: &str) -> Result<bool, String> {
    let Some(path) = reports_path() else {
        return Ok(false);
    };
    fullfold_bridge::remove_extension_report(&path, browser)
}

/// 桥未启动/无库时清空持久化浏览器记录与节流状态（不触碰任何 token/授权）。
pub(crate) fn clear_report_records() -> Result<(), String> {
    let Some(path) = reports_path() else {
        return Ok(());
    };
    fullfold_bridge::clear_extension_reports(&path)
}

/// 读取库内 token 文件，按 TokenStore 同一校验规则判断是否仍有有效授权。
pub(crate) fn token_file_has_tokens(path: &std::path::Path) -> bool {
    fullfold_bridge::token_file_has_active_tokens(path)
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

/// 移除单条浏览器记录后重算「已提示批次」签名。
///
/// 仅当此前提示的正是变更前这批落后浏览器时，才把签名收缩为剩余集合（或清空），
/// 避免重启后对同一批再弹一次；未提示过、或移除的是无关/较新浏览器时保持原签名，
/// 不压制剩余浏览器的提示。之后若有浏览器真正重新上报，签名变化会允许再次提示。
pub(crate) fn prompted_after_removal(
    outdated_before: &[OutdatedBrowser],
    outdated_after: &[OutdatedBrowser],
    bundled: Option<&str>,
    prompted: Option<&str>,
) -> Option<String> {
    let Some(bundled) = bundled else {
        return prompted.map(str::to_string);
    };
    if outdated_before.is_empty() {
        return prompted.map(str::to_string);
    }
    let before_signature = prompt_signature(outdated_before, bundled);
    if prompted != Some(before_signature.as_str()) {
        return prompted.map(str::to_string);
    }
    if outdated_after.is_empty() {
        None
    } else {
        Some(prompt_signature(outdated_after, bundled))
    }
}

/// 清除全部后按实际授权与记录同步 App 状态所需的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtensionClearSync {
    /// 当前库是否仍存在实际授权 token。
    pub auth_remaining: bool,
    /// 是否仍有浏览器版本记录（App 缓存按实际记录同步）。
    pub reports_remaining: bool,
    /// 同步后的「已提示批次」签名；`None` 表示清掉升级提示签名。
    pub prompted: Option<String>,
    /// 是否需要移除旧的升级通知卡。
    pub remove_update_card: bool,
}

/// 清除全部（含失败回读）后，根据清除前后的实际记录与授权重算 App 侧状态。
pub(crate) fn sync_after_clear(
    before_reports: &[ExtensionBrowserReport],
    after_reports: &[ExtensionBrowserReport],
    auth_remaining: bool,
    bundled: Option<&str>,
    prompted: Option<&str>,
) -> ExtensionClearSync {
    let outdated_before = outdated_browsers(before_reports, bundled);
    let outdated_after = outdated_browsers(after_reports, bundled);
    let remove_update_card = outdated_after.is_empty() || outdated_after != outdated_before;
    let prompted = if outdated_after.is_empty() {
        None
    } else {
        prompted_after_removal(&outdated_before, &outdated_after, bundled, prompted)
    };
    ExtensionClearSync {
        auth_remaining,
        reports_remaining: !after_reports.is_empty(),
        prompted,
        remove_update_card,
    }
}

/// 清除全部返回错误时按实际授权与记录生成的如实文案。
pub(crate) fn clear_failure_copy(
    error: &str,
    auth_remaining: bool,
    reports_remaining: bool,
) -> String {
    let error = error.to_string();
    match (auth_remaining, reports_remaining) {
        (true, true) => crate::i18n::tf(
            "清除全部未完成：浏览器插件记录仍保留，当前库的配对授权仍有效：{error}",
            &[("error", error)],
        ),
        (true, false) => crate::i18n::tf(
            "清除全部部分完成：浏览器插件记录已清空，但当前库的配对授权仍有效：{error}",
            &[("error", error)],
        ),
        (false, true) => crate::i18n::tf(
            "清除全部部分完成：当前库的配对授权已撤销，但浏览器插件记录仍保留：{error}",
            &[("error", error)],
        ),
        (false, false) => crate::i18n::tf(
            "清除全部已清空记录与授权，但操作返回错误：{error}",
            &[("error", error)],
        ),
    }
}

/// 无桥/无库时记录已清空但当前库仍有无法撤销的授权：明确部分结果。
pub(crate) fn clear_partial_records_copy(reason: &str) -> String {
    crate::i18n::tf(
        "已清空浏览器插件记录和升级提醒，但当前库仍有配对授权未能撤销：{error}；请修复后重试",
        &[("error", reason.to_string())],
    )
}

/// 无桥/无库时记录已清空且当前没有需要撤销的授权。
pub(crate) fn clear_no_auth_copy() -> String {
    crate::i18n::t("已清除全部浏览器插件记录和升级提醒；当前没有需要撤销的配对授权").to_string()
}

/// 连接徽标/检测判定：桥未运行一律视为未连接（残留授权由部分失败文案说明）。
pub(crate) fn connection_ready(bridge_running: bool, auth_remaining: bool) -> bool {
    bridge_running && auth_remaining
}

/// 单条移除记录的反馈文案：记录不存在时不得误报“已移除”。
pub(crate) fn removed_record_copy(label: &str, removed: bool) -> String {
    if removed {
        crate::i18n::tf(
            "已移除 {label} 的历史记录，配对授权保持不变",
            &[("label", label.to_string())],
        )
    } else {
        crate::i18n::tf(
            "未找到 {label} 的历史记录",
            &[("label", label.to_string())],
        )
    }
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
