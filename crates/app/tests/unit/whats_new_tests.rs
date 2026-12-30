    use super::*;

    #[test]
    fn fresh_install_requires_no_last_library_too() {
        assert!(is_fresh_install(true, None));
        assert!(!is_fresh_install(false, None), "有历史库的老用户不是新装");
        assert!(
            !is_fresh_install(true, Some("C:\\Users\\a\\Library")),
            "上次库路径还在时，重选库不能被当成新装"
        );
    }

    #[test]
    fn fade_only_while_content_overflows_and_not_at_bottom() {
        assert!(!fade_visible(0.0, 0.0), "不溢出时没有渐隐");
        assert!(!fade_visible(1.0, 0.0), "1px 抖动不算溢出");
        assert!(fade_visible(120.0, 0.0), "溢出且停在顶部时显示渐隐");
        assert!(fade_visible(120.0, -60.0), "滚到中间仍有渐隐");
        assert!(!fade_visible(120.0, -120.0), "滚到底渐隐必须消失");
        assert!(!fade_visible(120.0, -119.0), "距底部 1px 内视为到底");
    }

    #[test]
    fn parses_plain_and_v_prefixed_versions() {
        assert_eq!(parse_version("0.0.2"), Some((0, 0, 2)));
        assert_eq!(parse_version("v1.2.30"), Some((1, 2, 30)));
        assert_eq!(parse_version(" 0.1.0 "), Some((0, 1, 0)));
        assert_eq!(parse_version("0.0"), None);
        assert_eq!(parse_version("0.0.2.1"), None);
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version("0.0.x"), None);
    }

    #[test]
    fn fresh_install_records_silently_without_showing() {
        let t = decide(None, "0.0.2", true, false, false);
        assert!(!t.show, "全新安装绝不展示更新卡");
        assert!(t.record, "全新安装要静默记录当前版本");
    }

    #[test]
    fn onboarding_records_silently_without_showing() {
        let t = decide(None, "0.0.2", false, true, false);
        assert!(!t.show);
        assert!(t.record);
    }

    #[test]
    fn upgrade_shows_once_then_stays_quiet_across_restarts() {
        let first = decide(Some("0.0.1"), "0.0.2", false, false, false);
        assert!(first.show, "旧版升新版应展示一次");
        assert!(first.record, "一展示就要把当前版本落盘");
        let restart = decide(Some("0.0.2"), "0.0.2", false, false, false);
        assert!(!restart.show, "重启后同版不应复现");
        assert!(!restart.record);
    }

    #[test]
    fn legacy_user_without_field_sees_card_once() {
        let t = decide(None, "0.0.2", false, false, false);
        assert!(t.show, "已有图库的老用户首次引入字段应看到一次");
        assert!(t.record);
    }

    #[test]
    fn same_or_downgraded_version_never_shows() {
        assert!(!decide(Some("0.0.2"), "0.0.2", false, false, false).show);
        assert!(!decide(Some("0.0.3"), "0.0.2", false, false, false).show);
    }

    #[test]
    fn multi_version_jump_shows_latest_release_only() {
        let t = decide(
            Some("0.0.0"),
            env!("CARGO_PKG_VERSION"),
            false,
            false,
            false,
        );
        assert!(t.show);
        // 卡片数据只取当前版本这一条，不逐版回放。
        assert!(release_for("0.0.0").is_none());
        assert_eq!(
            current_release().map(|r| r.version),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn invalid_versions_fall_back_safely() {
        // 旧值非法：当作没记录过，展示一次并写入当前版本。
        let broken_old = decide(Some("nightly"), "0.0.2", false, false, false);
        assert!(broken_old.show);
        assert!(broken_old.record);
        // 当前值非法：不展示也不写。
        let broken_current = decide(Some("0.0.1"), "dev", false, false, false);
        assert!(!broken_current.show);
        assert!(!broken_current.record);
    }

    #[test]
    fn perf_mode_never_shows_or_records() {
        let t = decide(None, "0.0.2", false, false, true);
        assert!(!t.show);
        assert!(!t.record);
    }

    #[test]
    fn every_registered_release_has_nonempty_highlights() {
        for release in RELEASES {
            assert!(
                !release.highlights.is_empty(),
                "版本 {} 缺少更新内容",
                release.version
            );
            for highlight in release.highlights {
                assert!(!highlight.title.trim().is_empty());
                assert!(!highlight.detail.trim().is_empty());
            }
        }
    }

    #[test]
    fn release_0_1_3_card_summary_is_separate_from_full_history() {
        let release = release_for("0.1.3").expect("0.1.3 必须内置");
        let card = release.card.expect("0.1.3 卡片应使用独立摘要");
        assert_eq!(card.len(), 10);
        assert!(card.iter().all(|title| !title.trim().is_empty()));
        assert_eq!(release.highlights.len(), 42, "版本历史保留全部 42 项");
        assert_eq!(release.update_count(), 42, "查看全部 N 自动取完整历史条数");
        assert!(release
            .highlights
            .iter()
            .all(|h| !h.title.trim().is_empty() && !h.detail.trim().is_empty()));
    }

    #[test]
    fn older_releases_without_card_fall_back_to_highlight_titles() {
        let old = release_for("0.1.2").expect("0.1.2 保留");
        assert!(old.card.is_none(), "旧版本卡片回退展示亮点标题");
        assert_eq!(old.update_count(), old.highlights.len());
    }

    #[test]
    fn release_copy_has_english_translations() {
        use crate::i18n::{has_key, translate_for, Lang};
        for version in ["0.1.11", "0.1.10", "0.1.9", "0.1.8", "0.1.7", "0.1.6", "0.1.5", "0.1.4", "0.1.3"] {
            let release = release_for(version).expect("版本必须内置");
            let keys = release
                .highlights
                .iter()
                .flat_map(|highlight| [highlight.title, highlight.detail])
                .chain(release.card.unwrap_or_default().iter().copied());
            for key in keys {
                assert!(has_key(key), "缺少英文词典：{key}");
                let en = translate_for(Lang::En, key);
                assert!(!en.trim().is_empty() && en != key, "英文译文缺失：{key}");
            }
        }
        assert_eq!(
            translate_for(Lang::En, "查看全部 {} 项更新"),
            "View all {0} updates"
        );
        for (zh, en) in [("新增", "New"), ("改进", "Improved"), ("修复", "Fixed"), ("移除", "Removed")] {
            assert_eq!(translate_for(Lang::En, zh), en, "分类标题英文译文缺失：{zh}");
        }
    }

    #[test]
    fn current_release_highlights_are_classified_and_grouped_in_order() {
        let release = current_release().expect("当前版本必须内置");
        assert!(
            release.highlights.iter().all(|highlight| highlight.kind.is_some()),
            "当前版本全部条目必须带分类"
        );
        let groups = release.groups();
        let kinds: Vec<ChangeKind> = groups.iter().filter_map(|(kind, _)| *kind).collect();
        let mut expected: Vec<ChangeKind> = ChangeKind::ORDER.to_vec();
        expected.retain(|kind| release.highlights.iter().any(|item| item.kind == Some(*kind)));
        assert_eq!(kinds, expected, "分类必须按新增/改进/修复/移除固定顺序出现");
        assert!(groups.iter().all(|(_, items)| !items.is_empty()));
        assert_eq!(
            groups.iter().map(|(_, items)| items.len()).sum::<usize>(),
            release.highlights.len()
        );

        // 旧版本保持平铺展示，不追改历史条目。
        let old = release_for("0.1.4").expect("0.1.4 保留");
        assert!(old.highlights.iter().all(|item| item.kind.is_none()));
        let old_groups = old.groups();
        assert_eq!(old_groups.len(), 1);
        assert_eq!(old_groups[0].0, None);
        assert_eq!(old_groups[0].1.len(), old.highlights.len());
    }

    #[test]
    fn current_version_is_registered() {
        assert!(
            current_release().is_some(),
            "当前版本 {} 尚未在 whats_new.rs 登记亮点",
            env!("CARGO_PKG_VERSION")
        );
    }

    #[test]
    fn current_release_copy_is_minimal_and_within_budget() {
        let release = current_release().expect("当前版本必须内置");
        let count = release.highlights.len();
        assert!(
            (3..=6).contains(&count),
            "当前版本亮点限 3～6 条，实际 {count}"
        );
        for highlight in release.highlights {
            let line = format!("{}：{}", highlight.title, highlight.detail);
            let chars = line.chars().count();
            assert!(chars <= 40, "中文亮点每条需 ≤40 字，实际 {chars} 字：{line}");
            assert_eq!(
                highlight.detail.matches('。').count(),
                1,
                "每条只需一句说明：{line}"
            );
        }
        assert_eq!(
            release.highlights.last().map(|highlight| highlight.title),
            Some("其他"),
            "所有小修合并到最后一条「其他」"
        );
    }
