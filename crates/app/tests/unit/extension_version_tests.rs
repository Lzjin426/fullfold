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
fn prompt_signature_recalculates_after_removing_a_record() {
    // 现场：Chrome 0.2.9（已最新）+ 已卸载 Safari 0.2.6；旧批次已提示过。
    let before = vec![
        report("chrome", Some("0.2.9")),
        report("safari", Some("0.2.6")),
    ];
    let outdated_before = super::outdated_browsers(&before, Some("0.2.9"));
    let old_signature = super::prompt_signature(&outdated_before, "0.2.9");
    assert_eq!(old_signature, "0.2.9|safari=0.2.6");
    let after = vec![report("chrome", Some("0.2.9"))];
    let outdated_after = super::outdated_browsers(&after, Some("0.2.9"));
    let next = super::prompted_after_removal(
        &outdated_before,
        &outdated_after,
        Some("0.2.9"),
        Some(&old_signature),
    );
    assert_eq!(next, None, "全部移除后签名必须清空");
    assert_eq!(
        super::startup_prompt(&after, Some("0.2.9"), next.as_deref()),
        None,
        "移除 Safari 后重启不得再弹升级提示"
    );
    // 仍活跃的 Safari 真正重新上报后，允许重新提示。
    let reported_again = vec![
        report("chrome", Some("0.2.9")),
        report("safari", Some("0.2.6")),
    ];
    assert_eq!(
        super::startup_prompt(&reported_again, Some("0.2.9"), next.as_deref()),
        Some(old_signature),
        "活跃浏览器重新上报应能再次提示"
    );
}

#[test]
fn prompt_signature_shrinks_to_remaining_browsers_without_rebound() {
    let before = vec![
        report("chrome", Some("0.2.8")),
        report("safari", Some("0.2.6")),
    ];
    let outdated_before = super::outdated_browsers(&before, Some("0.2.9"));
    let old_signature = super::prompt_signature(&outdated_before, "0.2.9");
    assert_eq!(old_signature, "0.2.9|chrome=0.2.8,safari=0.2.6");

    let after = vec![report("chrome", Some("0.2.8"))];
    let outdated_after = super::outdated_browsers(&after, Some("0.2.9"));
    let next = super::prompted_after_removal(
        &outdated_before,
        &outdated_after,
        Some("0.2.9"),
        Some(&old_signature),
    );
    assert_eq!(
        next.as_deref(),
        Some("0.2.9|chrome=0.2.8"),
        "签名应重算为剩余落后浏览器，重启不再弹"
    );
    assert_eq!(
        super::startup_prompt(&after, Some("0.2.9"), next.as_deref()),
        None
    );
    // Safari 重新上报后落后集合变化，允许再次提示。
    let reported_again = vec![
        report("chrome", Some("0.2.8")),
        report("safari", Some("0.2.6")),
    ];
    assert_eq!(
        super::startup_prompt(&reported_again, Some("0.2.9"), next.as_deref()),
        Some(old_signature)
    );
}

#[test]
fn removing_unrelated_record_keeps_prompt_state_for_other_browsers() {
    // 删除已最新的 Chrome 不应影响仍落后的 Safari 的提示状态。
    let before = vec![
        report("chrome", Some("0.2.9")),
        report("safari", Some("0.2.6")),
    ];
    let outdated_before = super::outdated_browsers(&before, Some("0.2.9"));
    let old_signature = super::prompt_signature(&outdated_before, "0.2.9");
    let after = vec![report("safari", Some("0.2.6"))];
    let outdated_after = super::outdated_browsers(&after, Some("0.2.9"));
    assert_eq!(outdated_before, outdated_after);
    let next = super::prompted_after_removal(
        &outdated_before,
        &outdated_after,
        Some("0.2.9"),
        Some(&old_signature),
    );
    assert_eq!(next.as_deref(), Some(old_signature.as_str()));

    // 未提示过时，移除记录不应把剩余浏览器误标成已提示。
    let untouched = super::prompted_after_removal(
        &outdated_before,
        &outdated_after,
        Some("0.2.9"),
        None,
    );
    assert_eq!(untouched, None);
    // 内置版本缺失时保留原值。
    assert_eq!(
        super::prompted_after_removal(
            &outdated_before,
            &outdated_after,
            None,
            Some("legacy")
        )
        .as_deref(),
        Some("legacy")
    );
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
fn clear_sync_reflects_actual_auth_and_reports_after_failure_and_no_bridge() {
    let before = vec![
        report("chrome", Some("0.2.9")),
        report("safari", Some("0.2.6")),
    ];
    let old_sig = super::prompt_signature(
        &super::outdated_browsers(&before, Some("0.2.9")),
        "0.2.9",
    );
    // 无桥/无库：记录已清空，但当前库仍有 token 授权残留。
    let sync = super::sync_after_clear(&before, &[], true, Some("0.2.9"), Some(&old_sig));
    assert!(
        sync.auth_remaining,
        "无桥清记录后实际授权仍存在，同步与文案必须如实说明"
    );
    assert!(!sync.reports_remaining);
    assert_eq!(sync.prompted, None, "记录清空后升级提示签名必须清掉");
    assert!(sync.remove_update_card);
    let partial = super::clear_partial_records_copy("连接服务未启动");
    assert!(partial.contains("仍有配对授权未能撤销") && !partial.contains("所有配对已断开"));

    // 无桥/无库且无授权：完全清空。
    let sync = super::sync_after_clear(&before, &[], false, Some("0.2.9"), Some(&old_sig));
    assert!(!sync.auth_remaining);
    assert!(sync.remove_update_card);
    assert_eq!(sync.prompted, None);
    assert!(!super::clear_no_auth_copy().contains("已断开"));

    // 清除+回滚双失败：实际授权已撤销，但记录保留（回读实际状态，不谎报也不丢记录）。
    let sync = super::sync_after_clear(&before, &before, false, Some("0.2.9"), Some(&old_sig));
    assert!(!sync.auth_remaining, "双失败后 token 实际已撤销");
    assert!(sync.reports_remaining, "记录未清掉，缓存必须保留");
    assert_eq!(
        sync.prompted.as_deref(),
        Some(old_sig.as_str()),
        "仍落后的记录保留原提示状态"
    );
    assert!(!sync.remove_update_card);
    let copy = super::clear_failure_copy("回滚写盘失败", false, true);
    assert!(copy.contains("配对授权已撤销") && copy.contains("记录仍保留"));
    assert!(!copy.contains("授权仍有效") && !copy.contains("所有配对已断开"));
    // 记录清空失败且授权已恢复：两者都保留。
    let copy = super::clear_failure_copy("写盘失败", true, true);
    assert!(copy.contains("记录仍保留") && copy.contains("授权仍有效"));
    // 记录已清但授权仍有效。
    let copy = super::clear_failure_copy("写盘失败", true, false);
    assert!(copy.contains("记录已清空") && copy.contains("授权仍有效"));
}

#[test]
fn token_file_detection_matches_residual_authorization_state() {
    let dir = tempfile::tempdir().expect("临时目录");
    let path = dir.path().join("bridge.json");
    assert!(!super::token_file_has_tokens(&path), "缺失 token 文件视为无授权");
    std::fs::write(&path, b"not json").unwrap();
    assert!(!super::token_file_has_tokens(&path), "损坏文件不得误判有授权");
    std::fs::write(&path, br#"{"schema_version":1,"tokens":[]}"#).unwrap();
    assert!(!super::token_file_has_tokens(&path), "清空后的空数组视为无授权");
    // 残留授权必须按 TokenStore 同一校验规则过滤：非法长度/非十六进制不算授权。
    std::fs::write(&path, br#"{"schema_version":1,"tokens":["short","../evil"]}"#).unwrap();
    assert!(!super::token_file_has_tokens(&path), "非法 token 不得误判有授权");
    let bad_hex = "z".repeat(64);
    std::fs::write(&path, format!(r#"{{"schema_version":1,"tokens":["{bad_hex}"]}}"#)).unwrap();
    assert!(!super::token_file_has_tokens(&path), "非十六进制 64 位串不算授权");
    let token = "a".repeat(64);
    std::fs::write(&path, format!(r#"{{"schema_version":1,"tokens":["short","{token}"]}}"#)).unwrap();
    assert!(super::token_file_has_tokens(&path), "含有效 token 时必须判为存在授权");
    let upper = "A".repeat(64);
    std::fs::write(&path, format!(r#"{{"schema_version":1,"tokens":["{upper}"]}}"#)).unwrap();
    assert!(super::token_file_has_tokens(&path), "TokenStore 接受大写十六进制");
}

#[test]
fn connection_badge_and_removed_copy_reflect_truth() {
    assert!(!super::connection_ready(false, true), "无桥时检测不得报连接正常");
    assert!(!super::connection_ready(false, false));
    assert!(super::connection_ready(true, true));
    assert!(!super::connection_ready(true, false));
    let removed = super::removed_record_copy("Safari", true);
    assert!(removed.contains("已移除"));
    let missing = super::removed_record_copy("Safari", false);
    assert!(missing.contains("未找到") && !missing.contains("已移除"));
}

#[test]
fn bundled_manifest_is_present_and_well_formed() {
    let version = super::bundled_version().expect("内置 manifest 必须能解析出版本");
    assert!(
        super::parse_version(version).is_some(),
        "内置插件版本必须是三段式数字：{version}"
    );
}
