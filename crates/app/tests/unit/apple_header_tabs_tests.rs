//! iCloud 照片顶栏「全部照片 / 个人收藏」分段标签：纯图标 + 文案、无计数、切换零宽度跳变。

use super::*;

#[test]
fn view_tabs_have_no_count_digits_and_constant_width() {
    let count_w = 5.0 + est_text_width("99999", 11.0);
    let no_count_w = |lang: Lang| -> f32 {
        let all = view_tab_text_w(lang, "全部照片");
        let fav = view_tab_text_w(lang, "个人收藏");
        (4.0 + 2.0 + (37.5 + all) + (37.5 + fav)).ceil() + 2.0
    };
    let with_count_w = |lang: Lang| -> f32 {
        let all = view_tab_text_w(lang, "全部照片");
        let fav = view_tab_text_w(lang, "个人收藏");
        (4.0 + 2.0 + (37.5 + all) + (37.5 + fav) + count_w).ceil() + 2.0
    };
    for lang in [Lang::ZhCn, Lang::En] {
        for label in ["全部照片", "个人收藏"] {
            let text = apple_view_tab_label(lang, label);
            assert!(!text.is_empty());
            assert!(
                !text.chars().any(|ch| ch.is_ascii_digit()),
                "视图标签不得夹带计数数字：{text}"
            );
            // 同一标签在选中 / 未选中态都取同一份纯文案，宽度恒定。
            assert_eq!(apple_view_tab_label(lang, label), text);
        }
        assert_eq!(tabs_full_w(lang), no_count_w(lang));
        assert!(
            tabs_full_w(lang) < with_count_w(lang),
            "去掉计数占位后宽度预算必须更紧凑：lang={lang:?}"
        );
    }
    assert!(tabs_full_w(Lang::En) > tabs_full_w(Lang::ZhCn));

    // 宽窗保留完整视图标签时去掉计数占位，面包屑余量仍不小于最小可见宽度。
    for lang in [Lang::ZhCn, Lang::En] {
        let wide = plan_apple_header(1136.0, 16.0, 16.0, false, false, false, lang);
        assert!(wide.show_title, "宽窗应保留标题：lang={lang:?} {wide:?}");
        assert!(
            wide.crumb_budget >= MIN_CRUMB_W,
            "去掉计数后宽窗仍需保证最小面包屑余量：lang={lang:?} {wide:?}"
        );
        // 相同宽度下重复计算结果恒定（不依赖当前选中视图或计数）。
        let again = plan_apple_header(1136.0, 16.0, 16.0, false, false, false, lang);
        assert_eq!(wide.crumb_budget, again.crumb_budget);
    }
}
