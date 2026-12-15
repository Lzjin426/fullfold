//! 界面语言偏好的稳定取值与规范化（桌面端、CLI 与网页演示共用）。
//!
//! `auto` 跟随系统，`zh-CN` 与 `en` 为显式锁定；未知值一律回退 `auto`。

/// 跟随系统语言。
pub const AUTO: &str = "auto";
/// 简体中文。
pub const ZH_CN: &str = "zh-CN";
/// English。
pub const EN: &str = "en";

/// 把任意输入规范成合法语言偏好；未知值回退 `auto`（兼容旧配置缺省）。
pub fn normalize_pref(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh-hans-cn" => ZH_CN.to_string(),
        "en" | "en-us" | "en_us" | "en-gb" => EN.to_string(),
        _ => AUTO.to_string(),
    }
}

/// 按语言偏好与探测到的系统 locale 解析出最终语言：`zh` 开头为简体中文，其余 English；
/// 探测失败（`None`）默认简体中文以保零回归。
pub fn resolve(pref: &str, detected: Option<&str>) -> &'static str {
    match normalize_pref(pref).as_str() {
        ZH_CN => ZH_CN,
        EN => EN,
        _ => match detected.map(|v| v.trim().to_ascii_lowercase()) {
            Some(loc) if !loc.is_empty() => {
                if loc.starts_with("zh") {
                    ZH_CN
                } else {
                    EN
                }
            }
            _ => ZH_CN,
        },
    }
}
