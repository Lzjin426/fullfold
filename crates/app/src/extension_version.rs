//! 内置浏览器插件版本与版本提醒判定。
//!
//! 编译期读取 `extension/public/manifest.json` 作为内置最新版本；桥按浏览器记录
//! 插件实际上报的版本（持久化在配置目录，不涉及用户图库）。
//!
//! 桌面端与扩展独立更新，连接状态与版本提醒分开判断：
//! - 低于最低兼容版本（或旧插件不带上报版本）＝不兼容，启动提醒、设置页与插件
//!   弹窗都明确「需要更新插件」并说明当前无法剪藏；
//! - 仍兼容但落后内置最新版＝轻提示「可更新」，两端只给非阻塞提示，仍可继续剪藏；
//!   普通更新不抢焦点，不在启动时弹提示；
//! - 达到或超过内置最新版＝已是最新。提醒只由该浏览器最新一次上报版本决定，
//!   更新未生效或只是重试检测都不会清除，只有收到对应的新版本上报后才消失。

use std::sync::OnceLock;
use web_time::SystemTime;

use fullfold_bridge::ExtensionBrowserReport;

/// 最低兼容插件版本：低于它才视为不兼容，需要提示升级。
///
/// 当前最新版本为 0.2.7，与现有桥协议兼容；仅当桥协议出现破坏性变更、必须要求
/// 用户升级到新版本时才抬高这个值。普通功能迭代只更新 manifest，不抬它。
pub(crate) const MIN_COMPATIBLE_VERSION: &str = "0.2.7";

/// 当前随包发布的离线扩展压缩包（手动加载兜底；与官网下载链接同源）。
pub(crate) const OFFLINE_EXTENSION_ZIP_URL: &str =
    "https://github.com/Lzjin426/fullfold/releases/download/v0.1.10/fullfold-extension-chromium-v0.1.10.zip";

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
    fullfold_bridge::parse_extension_version(version)
}

/// 已知插件版本是否真正不兼容（低于最低兼容版本）。
///
/// - 带版本且可解析：严格小于最低兼容版本才算不兼容；正常落后内置最新版但仍在
///   兼容线以上只算「可更新」轻提示，不算不兼容。
/// - 不带版本头：升级前的极老插件，视为不兼容（与最低兼容版本缺失时不误报）。
/// - 版本字符串异常：绝不误报。
pub(crate) fn is_incompatible(known: Option<&str>, min_compatible: Option<&str>) -> bool {
    fullfold_bridge::extension_version_incompatible(known, min_compatible)
}

/// 单浏览器的插件版本提醒级别；连接状态独立判断，提醒不改变授权与会话。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BrowserVersionNotice {
    /// 已是最新，或缺少可比较版本（不误报）。
    UpToDate,
    /// 仍兼容但落后随附版本：轻提示，可继续剪藏。
    UpdateAvailable { latest: String },
    /// 低于最低兼容版本或版本未知：需要更新插件，当前无法剪藏。
    Incompatible,
}

/// 判定单个浏览器上报版本所处的提醒级别。
///
/// 兼容性优先于「可更新」：低于最低兼容版本的插件只提示不兼容；达到兼容线但
/// 低于随附版本才提示可更新；版本或随附版本无法解析时不误报。
pub(crate) fn browser_version_notice(
    version: Option<&str>,
    bundled: Option<&str>,
    min_compatible: Option<&str>,
) -> BrowserVersionNotice {
    if is_incompatible(version, min_compatible) {
        return BrowserVersionNotice::Incompatible;
    }
    let (Some(current), Some(latest_text)) = (version.and_then(parse_version), bundled) else {
        return BrowserVersionNotice::UpToDate;
    };
    let Some(latest) = parse_version(latest_text) else {
        return BrowserVersionNotice::UpToDate;
    };
    if current < latest {
        BrowserVersionNotice::UpdateAvailable {
            latest: latest_text.to_string(),
        }
    } else {
        BrowserVersionNotice::UpToDate
    }
}

/// 一个仍兼容、但落后随附最新版的浏览器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdateAvailableBrowser {
    /// 浏览器标识（`chrome` / `edge` / ...）。
    pub browser: String,
    /// 当前上报版本。
    pub version: String,
    /// 随附最新版本。
    pub latest: String,
}

/// 找出可轻提示更新的兼容浏览器；不兼容与已是最新的浏览器都不在列表里。
pub(crate) fn update_available_browsers(
    reports: &[ExtensionBrowserReport],
    min_compatible: Option<&str>,
    bundled: Option<&str>,
) -> Vec<UpdateAvailableBrowser> {
    let mut out: Vec<UpdateAvailableBrowser> = reports
        .iter()
        .filter_map(|report| {
            match browser_version_notice(report.version.as_deref(), bundled, min_compatible) {
                BrowserVersionNotice::UpdateAvailable { latest } => Some(UpdateAvailableBrowser {
                    browser: report.browser.clone(),
                    version: report.version.clone().unwrap_or_default(),
                    latest,
                }),
                _ => None,
            }
        })
        .collect();
    out.sort_by(|a, b| a.browser.cmp(&b.browser));
    out
}

/// 一个不再兼容当前桌面端的浏览器插件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IncompatibleBrowser {
    /// 浏览器标识（`chrome` / `edge` / ...）。
    pub browser: String,
    /// 已知版本；老插件不带版本头时为 `None`。
    pub version: Option<String>,
}

/// 找出所有真正不兼容的浏览器：版本低于最低兼容版本，或是不带版本头的老插件。
///
/// 最低兼容版本不可解析 / 缺失时一律返回空列表（没有兼容线就不误报）。
pub(crate) fn incompatible_browsers(
    reports: &[ExtensionBrowserReport],
    min_compatible: Option<&str>,
) -> Vec<IncompatibleBrowser> {
    if min_compatible.and_then(parse_version).is_none() {
        return Vec::new();
    }
    let mut incompatible: Vec<IncompatibleBrowser> = reports
        .iter()
        .filter(|report| is_incompatible(report.version.as_deref(), min_compatible))
        .map(|report| IncompatibleBrowser {
            browser: report.browser.clone(),
            version: report.version.clone(),
        })
        .collect();
    incompatible.sort_by(|a, b| a.browser.cmp(&b.browser));
    incompatible
}

/// 同一批（最低兼容版本 + 不兼容浏览器集合）的提示签名；版本不变就不重复打扰。
pub(crate) fn prompt_signature(
    incompatible: &[IncompatibleBrowser],
    min_compatible: &str,
) -> String {
    let items = incompatible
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
    format!("{min_compatible}|{items}")
}

/// 启动提示决策：有不兼容浏览器且这一批版本没提示过时返回要记录的签名。
pub(crate) fn startup_prompt(
    reports: &[ExtensionBrowserReport],
    min_compatible: Option<&str>,
    prompted: Option<&str>,
) -> Option<String> {
    let min_compatible = min_compatible?;
    let incompatible = incompatible_browsers(reports, Some(min_compatible));
    if incompatible.is_empty() {
        return None;
    }
    let signature = prompt_signature(&incompatible, min_compatible);
    (prompted != Some(signature.as_str())).then_some(signature)
}

/// 移除单条浏览器记录后重算「已提示批次」签名。
///
/// 仅当此前提示的正是变更前这批不兼容浏览器时，才把签名收缩为剩余集合（或清空），
/// 避免重启后对同一批再弹一次；未提示过、或移除的是无关/兼容浏览器时保持原签名，
/// 不压制剩余不兼容浏览器的提示。之后若有浏览器真正重新上报，签名变化会允许再次提示。
pub(crate) fn prompted_after_removal(
    incompatible_before: &[IncompatibleBrowser],
    incompatible_after: &[IncompatibleBrowser],
    min_compatible: Option<&str>,
    prompted: Option<&str>,
) -> Option<String> {
    let Some(min_compatible) = min_compatible else {
        return prompted.map(str::to_string);
    };
    if incompatible_before.is_empty() {
        return prompted.map(str::to_string);
    }
    let before_signature = prompt_signature(incompatible_before, min_compatible);
    if prompted != Some(before_signature.as_str()) {
        return prompted.map(str::to_string);
    }
    if incompatible_after.is_empty() {
        None
    } else {
        Some(prompt_signature(incompatible_after, min_compatible))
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
    min_compatible: Option<&str>,
    prompted: Option<&str>,
) -> ExtensionClearSync {
    let incompatible_before = incompatible_browsers(before_reports, min_compatible);
    let incompatible_after = incompatible_browsers(after_reports, min_compatible);
    let remove_update_card =
        incompatible_after.is_empty() || incompatible_after != incompatible_before;
    let prompted = if incompatible_after.is_empty() {
        None
    } else {
        prompted_after_removal(
            &incompatible_before,
            &incompatible_after,
            min_compatible,
            prompted,
        )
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

/// 不兼容插件摘要，如「Chrome 0.2.0、Edge（版本未知）」。
pub(crate) fn incompatible_summary(incompatible: &[IncompatibleBrowser]) -> String {
    incompatible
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
