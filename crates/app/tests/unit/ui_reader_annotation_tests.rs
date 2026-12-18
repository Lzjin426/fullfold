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
    // 点击标注左侧紧邻字符的左半边不得被向右探一格误命中。
    let only_narrow = vec![("narrow".to_string(), 20..30)];
    assert_eq!(
        super::annotations::hit_annotation(&only_narrow, 19, false),
        None
    );
    assert_eq!(
        super::annotations::hit_annotation(&only_narrow, 20, true),
        None
    );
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
        "仅网页快照标注 · {n}",
        "已切换到其他文章，无法撤销该标注",
        "草稿",
        "（草稿已清空，未保存）",
        "已复制 {n} 条标注",
        "已复制 {n} 条标注，含 {m} 条草稿",
        "已复制选中文字，含 {m} 条草稿",
        "划词标注（{n}）· {m} 条草稿",
    ] {
        let en = crate::i18n::t(zh);
        assert_ne!(en, zh, "缺少英文译文：{zh}");
        assert!(!en.is_empty());
    }
    crate::i18n::set_lang(crate::i18n::Lang::ZhCn);
}


#[::core::prelude::v1::test]
fn widening_from_panel_restores_inline_margin_and_snapshot_keeps_panel() {
    use super::annotations::margin::normalize_annotation_state;
    // 窄屏打开面板：保持面板打开与用户原收起状态。
    assert_eq!(normalize_annotation_state(false, false, true, false), (true, false));
    assert_eq!(normalize_annotation_state(false, false, true, true), (true, true));
    // 窗口变宽：自动退出窄屏面板并恢复随文边注（连早先收起也复位，保证可恢复）。
    assert_eq!(normalize_annotation_state(false, true, true, false), (false, false));
    assert_eq!(normalize_annotation_state(false, true, true, true), (false, false));
    // 宽屏用户主动收起随文边注时保持收起；再次点击顶栏入口可恢复。
    assert_eq!(normalize_annotation_state(false, true, false, true), (false, true));
    // 快照并排面板保持打开；切回宽屏纯净阅读时再自动归一为随文边注。
    assert_eq!(normalize_annotation_state(true, true, true, false), (true, false));
    assert_eq!(normalize_annotation_state(true, true, true, true), (true, true));
    assert_eq!(normalize_annotation_state(true, true, false, true), (false, true));
}

#[::core::prelude::v1::test]
fn margin_toggle_click_roundtrips_and_snapshot_entry_always_visible() {
    use super::annotations::margin::{margin_toggle_visible, MarginToggleState};
    // 宽屏：点一次收起，再点一次展开，语义绝不取反。
    let mut wide = MarginToggleState {
        snapshot_mode: false,
        fits: true,
        annotations_open: false,
        user_collapsed: false,
    };
    assert!(wide.margin_visible() && wide.active());
    wide.click();
    assert!(wide.user_collapsed && !wide.margin_visible() && !wide.active());
    wide.click();
    assert!(!wide.user_collapsed && wide.margin_visible() && wide.active());
    // 窄屏：同一入口往返开合抽屉。
    let mut narrow = MarginToggleState { fits: false, ..wide };
    narrow.click();
    assert!(narrow.annotations_open && narrow.active());
    narrow.click();
    assert!(!narrow.annotations_open && !narrow.active());
    // 抽屉经快捷键打开时与边注互斥；点击入口收起抽屉后边注恢复。
    let mut exclusive = MarginToggleState {
        snapshot_mode: false,
        fits: true,
        annotations_open: true,
        user_collapsed: false,
    };
    assert!(!exclusive.margin_visible() && exclusive.active());
    exclusive.click();
    assert!(!exclusive.annotations_open && exclusive.margin_visible());
    // 快照态无论标注数多少都保留唯一入口，且点击开合抽屉。
    assert!(margin_toggle_visible(true, true, 0));
    assert!(margin_toggle_visible(true, true, 3));
    assert!(!margin_toggle_visible(true, false, 0));
    assert!(margin_toggle_visible(true, false, 3));
    let mut snap = MarginToggleState {
        snapshot_mode: true,
        fits: true,
        annotations_open: false,
        user_collapsed: false,
    };
    snap.click();
    assert!(snap.annotations_open);
    snap.click();
    assert!(!snap.annotations_open);
}

#[::core::prelude::v1::test]
fn unanchored_snapshot_views_route_to_quiet_bottom_section() {
    use super::annotations::split_unanchored_views;
    use super::annotations::AnnotationView;
    let anchored = AnnotationView {
        id: "a1".into(),
        display: Some(0..4),
        quote: "正文".into(),
        note: String::new(),
        color: "yellow".into(),
        style: HighlightStyle::Highlight,
        snapshot_only: false,
    };
    let snapshot_only = AnnotationView {
        id: "s1".into(),
        display: None,
        quote: "仅快照引文".into(),
        note: "批注".into(),
        color: "purple".into(),
        style: HighlightStyle::Wavy,
        snapshot_only: true,
    };
    let (anchored_out, unanchored_out) =
        split_unanchored_views(vec![anchored.clone(), snapshot_only.clone()]);
    assert_eq!(anchored_out.len(), 1);
    assert_eq!(anchored_out[0].id, "a1");
    assert_eq!(unanchored_out.len(), 1);
    assert_eq!(unanchored_out[0].id, "s1");
    assert!(unanchored_out[0].snapshot_only && unanchored_out[0].display.is_none());
    assert!(super::annotations::margin::estimate_unanchored_height("批注", false) > 46.0);
    assert!(super::annotations::margin::estimate_unanchored_height("批注", true) > 100.0);
}

#[::core::prelude::v1::test]
fn switching_mode_clears_all_transient_annotation_state() {
    let mut clip = ClipReaderState::loading("cap_a".into());
    clip.pending_sel = Some(PendingSelection {
        start: 1,
        end: 3,
        quote: "引".into(),
    });
    clip.sel_popover_pos = Some(point(px(10.), px(20.)));
    clip.active_hl_id = Some("h1".into());
    clip.active_hl_pill_open = true;
    clip.active_hl_pill_anchor = Some(point(px(1.), px(2.)));
    clip.peek_hl_id = Some("h1".into());
    clip.hovered_hl_id = Some("h1".into());
    clip.anno_palette_id = Some("h1".into());
    clip.hl_note_cancel = true;
    let gen_before = clip.hover_gen;
    clip.clear_annotation_transients();
    assert!(clip.pending_sel.is_none());
    assert!(clip.sel_popover_pos.is_none());
    assert!(clip.editing_hl.is_none());
    assert!(!clip.hl_note_cancel);
    assert!(clip.active_hl_id.is_none());
    assert!(!clip.active_hl_pill_open);
    assert!(clip.active_hl_pill_anchor.is_none());
    assert!(clip.peek_hl_id.is_none());
    assert!(clip.hovered_hl_id.is_none());
    assert!(clip.anno_palette_id.is_none());
    assert_ne!(clip.hover_gen, gen_before);
}

#[::core::prelude::v1::test]
fn delete_undo_is_single_path_and_never_crosses_articles() {
    use super::annotations::highlight_restore_targets_article;
    // 跨文章：Action 指向 A，但当前打开 B / A 仍在加载过渡期，一律拒绝。
    assert!(!highlight_restore_targets_article(
        Some("cap_b"),
        Some("cap_b"),
        "cap_a"
    ));
    assert!(!highlight_restore_targets_article(
        Some("cap_b"),
        Some("cap_a"),
        "cap_a"
    ));
    assert!(!highlight_restore_targets_article(None, None, "cap_a"));
    assert!(highlight_restore_targets_article(
        Some("cap_a"),
        Some("cap_a"),
        "cap_a"
    ));
    // 连续两次 Ctrl+Z：删除只压全局单槽；第一次恢复后槽为空，第二次不会从本地历史
    // 再反向跳回删除态（删除不再写本地 hl_history，恢复也不再写）。
    let mut undo_stack = vec![crate::UndoAction::HighlightsRestore {
        item_id: "cap_a".into(),
        highlights: vec![hl("h1", 0, 2)],
    }];
    let mut local_history = HighlightHistory::default();
    let first_allowed = matches!(
        undo_stack.last(),
        Some(crate::UndoAction::HighlightsRestore { item_id, .. })
            if highlight_restore_targets_article(Some("cap_a"), Some("cap_a"), item_id)
    );
    assert!(first_allowed);
    undo_stack.pop();
    let second_allowed = matches!(
        undo_stack.last(),
        Some(crate::UndoAction::HighlightsRestore { item_id, .. })
            if highlight_restore_targets_article(Some("cap_a"), Some("cap_a"), item_id)
    );
    assert!(!second_allowed);
    assert!(undo_stack.is_empty());
    assert!(!local_history.can_undo());
    // 切到 B 时栈顶 A 动作不被消费、不修改 A。
    let stack_a = vec![crate::UndoAction::HighlightsRestore {
        item_id: "cap_a".into(),
        highlights: vec![hl("h1", 0, 2)],
    }];
    let blocked = matches!(
        stack_a.last(),
        Some(crate::UndoAction::HighlightsRestore { item_id, .. })
            if !highlight_restore_targets_article(Some("cap_b"), Some("cap_b"), item_id)
    );
    assert!(blocked);
}

#[::core::prelude::v1::test]
fn snapshot_payload_injects_localized_ui_and_script_behaviour_passes_node_tests() {
    let payload: serde_json::Value = serde_json::from_str(
        &crate::snapshot_webview::annotations_js::annotations_sync_payload_for_lang(
            &[hl("h1", 0, 2)],
            false,
            crate::i18n::Lang::En,
        ),
    )
    .unwrap();
    assert_eq!(payload["ui"]["add_note"], "Add note");
    assert_eq!(payload["ui"]["edit_note"], "Edit note");
    assert_eq!(payload["ui"]["style_wavy"], "Wavy");
    assert_eq!(payload["palette"][0]["label"], "Warm yellow");
    let payload_zh: serde_json::Value = serde_json::from_str(
        &crate::snapshot_webview::annotations_js::annotations_sync_payload_for_lang(
            &[hl("h1", 0, 2)],
            false,
            crate::i18n::Lang::ZhCn,
        ),
    )
    .unwrap();
    assert_eq!(payload_zh["ui"]["add_note"], "加批注");
    assert_eq!(payload_zh["ui"]["edit_note"], "改批注");

    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("annotations.js");
    std::fs::write(&script_path, crate::snapshot_webview::annotations_js()).unwrap();
    let harness = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/js/annotations_snapshot_dom_test.cjs");
    let output = match std::process::Command::new("node")
        .arg(&harness)
        .arg(&script_path)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skip node DOM harness: node not found");
            return;
        }
        Err(err) => panic!("failed to launch node DOM harness: {err}"),
    };
    assert!(
        output.status.success(),
        "snapshot JS DOM harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}


#[::core::prelude::v1::test]
fn pending_selection_source_range_clamps_to_utf8_boundaries() {
    let text = "甲😀乙";
    let inside = 1..7; // start 落在「甲」末字节附近，end 落在 emoji 边界
    let clamped = clamp_byte_range(text, inside);
    assert_eq!(clamped, 0..7);
    assert_eq!(&text[clamped], "甲😀");
    let emoji = clamp_byte_range(text, 4..6);
    assert_eq!(emoji, 3..7);
    assert_eq!(&text[emoji], "😀");
    assert_eq!(clamp_byte_range(text, 999..999), text.len()..text.len());
    assert_eq!(clamp_byte_range(text, 8..4), 7..7);
}

#[::core::prelude::v1::test]
fn editing_margin_card_height_is_compact_and_never_overlaps_next_card() {
    use super::annotations::layout::{
        CARD_EDITOR_H, MarginCard, estimate_card_height, layout_margin_cards,
    };
    // 编辑态卡片自然贴合内容：与批注长短无关，远小于旧固定高度（46 + 122）。
    let editing = estimate_card_height("一句很长的批注".repeat(4).as_str(), "引文", true);
    assert_eq!(editing, CARD_EDITOR_H);
    assert!((128.0..=140.0).contains(&editing), "editing={editing}");
    assert!(editing < 160.0, "编辑态不能保留旧的大块底部空白");
    // 编辑卡（选中的激活卡）与下一张卡之间按紧凑高度避让，互不遮压。
    let cards = [
        MarginCard { index: 0, anchor: 100.0, height: editing },
        MarginCard { index: 1, anchor: 118.0, height: 46.0 },
    ];
    let placed = layout_margin_cards(&cards, Some(0), 60.0, 600.0, 10.0);
    assert!(
        placed[0].1 + CARD_EDITOR_H + 10.0 <= placed[1].1 + 0.01,
        "下方卡片被编辑卡遮压：{placed:?}"
    );
    // 仅快照降级卡编辑态同样紧凑。
    let unanchored = super::annotations::margin::estimate_unanchored_height("批注", true);
    assert_eq!(unanchored, CARD_EDITOR_H);
}

#[::core::prelude::v1::test]
fn reader_scroll_clears_transient_overlays_and_requests_one_safe_followup_frame() {
    let mut clip = super::ClipReaderState::loading("cap_scroll_followup_test".into());
    clip.pending_sel = Some(super::PendingSelection {
        start: 0,
        end: 2,
        quote: "引文".into(),
    });
    clip.sel_popover_pos = Some(point(px(1.0), px(2.0)));
    clip.active_hl_pill_open = true;
    clip.peek_hl_id = Some("h1".into());
    clip.hovered_hl_id = Some("h1".into());
    clip.hover_gen = 7;

    clip.note_article_scroll();
    assert!(clip.pending_sel.is_none());
    assert!(clip.sel_popover_pos.is_none());
    assert!(!clip.active_hl_pill_open);
    assert!(clip.peek_hl_id.is_none());
    assert!(clip.hovered_hl_id.is_none());
    assert_eq!(clip.hover_gen, 8);

    // 渲染帧消费一次补帧标记：本帧补 1 帧，下一帧立即归零，绝不无限刷新。
    assert!(clip.take_scroll_followup_frame());
    assert!(!clip.take_scroll_followup_frame());
    // 只有下一次真实滚动才会重新登记补帧。
    clip.note_article_scroll();
    assert!(clip.take_scroll_followup_frame());
    assert!(!clip.take_scroll_followup_frame());
}

#[::core::prelude::v1::test]
fn annotation_panel_is_always_side_by_side_and_reflows_body() {
    use super::annotations::layout::reader_column_pads_with_margin;
    use super::{annotation_panel_mode, AnnoDrawerMode, ANNO_DRAWER_W};
    // 纯净阅读与网页快照打开面板都走同一右栏并排，不再出现覆盖浮层硬裁正文。
    assert_eq!(annotation_panel_mode(false), None);
    assert_eq!(annotation_panel_mode(true), Some(AnnoDrawerMode::SideBySide));

    // 按布局几何复算：面板占右侧 ANNO_DRAWER_W，正文 flex 区收窄后重排；
    // 标题/正文/图片共用同一对左右内边距，内容右缘不得越过面板左缘。
    let cases = [
        (574.5_f32, 740.0_f32, 234.5_f32), // 1751 信息栏并开时的阅读面板宽
        (800.0, 740.0, 460.0),             // 1751 正常 1360 窗口、无信息栏
        (1000.0, 740.0, 660.0),            // 加宽窗口（724 − 2×32）
        (1200.0, 880.0, 824.0),            // wide 档（924 居中 880 − 2×28）
    ];
    for (pane_w, max_w, expected_content) in cases {
        let body_w = (pane_w - ANNO_DRAWER_W).max(0.0);
        let side_pad = reader_side_pad(body_w);
        let (l, r) = reader_column_pads(body_w, max_w, side_pad);
        let (pl, pr) = reader_column_pads_with_margin(body_w, max_w, side_pad, false);
        assert_eq!((l, r), (pl, pr), "面板打开时边缘间距与正文排版同源");
        assert_eq!((l, r), (l, l), "左右内边距对称");
        let content_w = (body_w - l - r).max(0.0);
        assert!(
            (content_w - expected_content).abs() < 0.01,
            "pane={pane_w} content={content_w} expected={expected_content}"
        );
        assert!(
            l + content_w + r <= body_w + 0.01,
            "正文/图片右缘越过面板左缘：pane={pane_w}"
        );
        assert!(
            (body_w + ANNO_DRAWER_W - pane_w).abs() < 0.01,
            "正文区与面板宽度之和须等于阅读面板宽"
        );
    }
    // 1360 标准窗无信息栏：正文 524 − 2×32 = 460，图片版位随之重建不越界。
    assert_eq!(800.0 - ANNO_DRAWER_W, 524.0);
}
