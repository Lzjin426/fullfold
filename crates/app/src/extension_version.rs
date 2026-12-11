//! 内置浏览器插件版本：编译期读取 `extension/public/manifest.json`。
//!
//! 设置页用它对比扩展最近上报的版本，提醒用户更新本地加载的插件。
//! 插件版本独立编号，与桌面端版本无关；manifest 解析失败时安全降级为 `None`
//! （不崩溃，也不误报更新）。

use std::sync::OnceLock;

/// 编译期内置的插件清单版本；解析失败时为 `None`。
pub(crate) fn bundled_version() -> Option<&'static str> {
    static BUNDLED: OnceLock<Option<String>> = OnceLock::new();
    BUNDLED
        .get_or_init(|| {
            parse_manifest_version(include_str!("../../../extension/public/manifest.json"))
        })
        .as_deref()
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

/// 设置页要展示的插件更新提示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateHint {
    /// 不需要提示（版本相同/更新、内置版本未知或解析失败）。
    None,
    /// 已配对但从未收到版本头：多半是升级前、不带版本头的旧插件。
    UnknownVersion,
    /// 已知版本比内置最新版旧。
    Older,
}

/// 更新提示决策：版本明显更旧 → `Older`；配过对却拿不到版本 → `UnknownVersion`；
/// 其余（相同/更新/内置版本不可用）一律不提示。
pub(crate) fn update_hint(known: Option<&str>, bundled: Option<&str>, paired: bool) -> UpdateHint {
    match (known, bundled) {
        (Some(known), Some(bundled)) => {
            if should_prompt_update(Some(known), Some(bundled)) {
                UpdateHint::Older
            } else {
                UpdateHint::None
            }
        }
        // manifest 解析失败（bundled 为 None）时保持安静，不给出无目标版本的提示。
        (None, Some(_)) if paired => UpdateHint::UnknownVersion,
        _ => UpdateHint::None,
    }
}

#[cfg(test)]
mod tests {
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
    fn update_hint_covers_unknown_older_equal_and_newer() {
        // 未知 + 已配对：提示可能是旧版（升级前的插件不带版本头）。
        assert_eq!(
            super::update_hint(None, Some("0.2.1"), true),
            super::UpdateHint::UnknownVersion
        );
        // 未知但从未配对：不打扰。
        assert_eq!(
            super::update_hint(None, Some("0.2.1"), false),
            super::UpdateHint::None
        );
        // 明显更旧：给出带版本号的升级提示。
        assert_eq!(
            super::update_hint(Some("0.2.0"), Some("0.2.1"), true),
            super::UpdateHint::Older
        );
        assert_eq!(
            super::update_hint(Some("0.1.9"), Some("0.2.1"), false),
            super::UpdateHint::Older
        );
        // 相同 / 更新：不提示。
        assert_eq!(
            super::update_hint(Some("0.2.1"), Some("0.2.1"), true),
            super::UpdateHint::None
        );
        assert_eq!(
            super::update_hint(Some("0.2.2"), Some("0.2.1"), true),
            super::UpdateHint::None
        );
        // 内置版本解析失败：安全降级，任何情况都不提示。
        assert_eq!(
            super::update_hint(None, None, true),
            super::UpdateHint::None
        );
        assert_eq!(
            super::update_hint(Some("0.2.0"), Some("latest"), true),
            super::UpdateHint::None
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
