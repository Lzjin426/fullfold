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
