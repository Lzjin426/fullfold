//! 阅读标注（方案 B）纯逻辑回归：8 色双主题、命中解析、边注推挤、删除撤回与宽窄防挤。

use super::*;

fn hl(id: &str, start: usize, end: usize) -> Highlight {
    Highlight {
        id: id.into(),
        start,
        end,
        quote: "引文".into(),
        color: "yellow".into(),
        style: HighlightStyle::Highlight,
        note: String::new(),
        created_at: 1,
        prefix: String::new(),
        suffix: String::new(),
    }
}

#[::core::prelude::v1::test]
fn eight_color_palette_renders_distinctly_in_light_and_dark() {
    let colors = super::annotations::palette::colors();
    assert_eq!(colors.len(), 8);
    let mut seen = std::collections::HashSet::new();
    for spec in colors {
        assert!(seen.insert(spec.key), "颜色键重复：{}", spec.key);
        let light = super::annotations::palette::background(spec.key, false);
        let dark = super::annotations::palette::background(spec.key, true);
        assert!(light.a > 0.15 && dark.a > 0.15);
        assert_eq!(light.a, spec.light_bg_alpha);
        assert_eq!(dark.a, spec.dark_bg_alpha);
        let halo_l = super::annotations::palette::halo(spec.key, false);
        let halo_d = super::annotations::palette::halo(spec.key, true);
        assert!(halo_l.a > 0.1 && halo_d.a > 0.1);
        assert_ne!(
            super::annotations::palette::line(spec.key, false),
            super::annotations::palette::line(spec.key, true)
        );
    }
}

#[::core::prelude::v1::test]
fn point_to_source_hit_prefers_narrow_overlapping_annotation() {
    let ranges = vec![
        ("wide".to_string(), 0..100),
        ("narrow".to_string(), 20..30),
    ];
    assert_eq!(
        super::annotations::hit_annotation(&ranges, 24, false).as_deref(),
        Some("narrow")
    );
    assert_eq!(
        super::annotations::hit_annotation(&ranges, 30, true).as_deref(),
        Some("narrow"),
        "点击窄标注最后一字右缘也应命中"
    );
    assert_eq!(super::annotations::hit_annotation(&ranges, 150, false), None);
    // 坏区间不会让整篇命中失效。
    let mixed = vec![("bad".to_string(), 8..2), ("ok".to_string(), 1..3)];
    assert_eq!(
        super::annotations::hit_annotation(&mixed, 2, false).as_deref(),
        Some("ok")
    );
}

#[::core::prelude::v1::test]
fn margin_layout_pins_active_card_and_never_overlaps() {
    use super::annotations::layout::{
        layout_margin_cards, reader_column_pads_with_margin, MarginCard, MARGIN_RESERVE,
    };
    use super::reader_column_pads;
    let cards = [
        MarginCard { index: 0, anchor: 100.0, height: 50.0 },
        MarginCard { index: 1, anchor: 130.0, height: 90.0 },
        MarginCard { index: 2, anchor: 165.0, height: 60.0 },
        MarginCard { index: 3, anchor: 190.0, height: 50.0 },
    ];
    let placed = layout_margin_cards(&cards, Some(1), 60.0, 700.0, 10.0);
    assert_eq!(placed[1].1, 126.0, "激活卡优先钉回对应正文行");
    for pair in placed.windows(2) {
        assert!(
            pair[0].1 + cards[pair[0].0].height + 10.0 <= pair[1].1 + 0.01,
            "卡片重叠：{placed:?}"
        );
    }
    // 没有激活卡时自上而下顺排，同样不重叠。
    let plain = layout_margin_cards(&cards, None, 60.0, 700.0, 10.0);
    for pair in plain.windows(2) {
        assert!(pair[0].1 + cards[pair[0].0].height + 10.0 <= pair[1].1 + 0.01);
    }
    // 宽屏自动展示与窄屏自动收拢：正文版宽保持不变。
    assert!(super::annotations::layout::margin_notes_fit(1500.0, 740.0, 28.0));
    assert!(!super::annotations::layout::margin_notes_fit(800.0, 740.0, 28.0));
    let (l, r) = reader_column_pads_with_margin(1100.0, 740.0, 28.0, true);
    assert_eq!(r, MARGIN_RESERVE);
    assert_eq!(1100.0 - l - r, 740.0 - 56.0, "启用边注不改变正文列宽");
    assert_eq!(
        reader_column_pads_with_margin(800.0, 740.0, 28.0, true),
        reader_column_pads(800.0, 740.0, 28.0),
        "窄屏收拢后正文居中"
    );
}

#[::core::prelude::v1::test]
fn delete_and_undo_restores_style_color_and_note() {
    let mut history = HighlightHistory::default();
    let original = vec![
        Highlight {
            id: "h1".into(),
            start: 0,
            end: 2,
            quote: "第一".into(),
            color: "purple".into(),
            style: HighlightStyle::Wavy,
            note: "批注".into(),
            created_at: 1,
            prefix: String::new(),
            suffix: String::new(),
        },
        hl("h2", 4, 6),
    ];
    history.record(&original);
    let deleted: Vec<Highlight> = original
        .iter()
        .filter(|h| h.id != "h1")
        .cloned()
        .collect();
    assert_eq!(deleted.len(), 1);
    // 撤回：整组快照原样恢复，样式/8 色/批注一个不丢。
    let restored = history.undo(&deleted).expect("undo delete");
    assert_eq!(restored, original);
    assert_eq!(restored[0].style, HighlightStyle::Wavy);
    assert_eq!(restored[0].color, "purple");
    assert_eq!(restored[0].note, "批注");
    // 顶部轻提示条：删除后可撤回，撤销后原地变为已恢复。
    let mut notices = crate::ui::notifications::NoticeCenter::default();
    let now = web_time::Instant::now();
    notices.push_undo("已删除标注".into(), now);
    assert!(notices.undo_active());
    assert!(notices.resolve_undo("已恢复", now));
    assert!(!notices.undo_active());
    // Ctrl+Z 的恢复动作承载整组标注快照。
    let action = crate::UndoAction::HighlightsRestore {
        item_id: "cap_1".into(),
        highlights: restored.clone(),
    };
    match action {
        crate::UndoAction::HighlightsRestore { highlights, .. } => {
            assert_eq!(highlights, original)
        }
        _ => panic!("expected highlight restore"),
    }
}

#[::core::prelude::v1::test]
fn new_annotation_i18n_keys_have_english_translations() {
    crate::i18n::set_lang(crate::i18n::Lang::En);
    for zh in [
        "加批注",
        "收起边注 · {n}",
        "展开边注 · {n}",
        "仅网页快照",
        "高亮",
        "横线",
        "波浪",
        "（纯标注，暂无批注文字）",
        "已删除标注",
    ] {
        let en = crate::i18n::t(zh);
        assert_ne!(en, zh, "缺少英文译文：{zh}");
        assert!(!en.is_empty());
    }
    crate::i18n::set_lang(crate::i18n::Lang::ZhCn);
}
