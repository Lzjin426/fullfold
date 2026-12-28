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
fn card_palette_uses_all_eight_colors_and_keeps_legacy_readable() {
    // 标注卡换色排保留全部 8 色（含旧数据的红 / 橙 / 灰），与共享色表同源同序。
    let keys: Vec<&str> = super::annotations::palette::colors()
        .iter()
        .map(|spec| spec.key)
        .collect();
    assert_eq!(
        keys,
        vec!["yellow", "red", "green", "blue", "purple", "gray", "orange", "pink"]
    );
    for legacy in ["red", "orange", "gray"] {
        assert!(super::annotations::palette::background(legacy, false).a > 0.15);
        assert!(super::annotations::palette::halo(legacy, true).a > 0.1);
        assert!(super::annotations::palette::dot(legacy).a > 0.9);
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
    let delete_step = history.record_step(&original).expect("delete step recorded");
    assert_eq!(history.top_undo_step(), Some(delete_step));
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
    // 顶部轻提示条：删除绑定当前文章历史步骤，撤销后原地变为已恢复。
    let mut notices = crate::ui::notifications::NoticeCenter::default();
    let now = web_time::Instant::now();
    let toast_id = notices.push_undo_bound(
        "已删除标注".into(),
        crate::ui::notifications::ToastUndoBinding::Annotation {
            item_id: "cap_1".into(),
            step_id: delete_step,
        },
        now,
    );
    assert!(notices.undo_active());
    assert!(notices.resolve_undo_for(toast_id, "已恢复", now));
    assert!(!notices.undo_active());
    // 本地历史对称：撤销后重做仍恢复删除后的列表，且可再次撤回原样。
    let redone = history.redo(&restored).expect("redo delete");
    assert_eq!(redone, deleted);
    let again = history.undo(&redone).expect("undo delete again");
    assert_eq!(again, original);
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
        "在文章中查找",
        "无匹配",
        "写批注",
        "写批注，回车保存",
        "阅读器设置",
        "草稿 · {0}",
        "{n} 条草稿",
        "划词标注",
        "复制全部标注",
        "在左侧选中文字，即可高亮并添加批注",
    ] {
        let en = crate::i18n::t(zh);
        assert_ne!(en, zh, "缺少英文译文：{zh}");
        assert!(!en.is_empty());
    }
    crate::i18n::set_lang(crate::i18n::Lang::ZhCn);
}


#[::core::prelude::v1::test]
fn annotation_drawer_entry_visibility_follows_article_highlights_and_snapshot() {
    use super::annotations::layout::annotation_drawer_needed;
    use super::annotations::margin::margin_toggle_visible;
    // 顶栏「标注 (N)」入口在文章阅读态常驻（含 0 条标注，打开后显示空态），非文章隐藏。
    assert!(margin_toggle_visible(true, false, 0));
    assert!(margin_toggle_visible(true, false, 3));
    assert!(margin_toggle_visible(true, true, 0));
    assert!(margin_toggle_visible(true, true, 3));
    assert!(!margin_toggle_visible(false, true, 3));

    // 右侧抽屉只在文章纯净阅读放不下边注时承接标注；快照、非文章、宽窗边注可见时不打开。
    assert!(annotation_drawer_needed(true, true, false, false));
    assert!(!annotation_drawer_needed(false, true, false, false));
    assert!(!annotation_drawer_needed(true, false, false, false));
    assert!(!annotation_drawer_needed(true, true, true, false));
    assert!(!annotation_drawer_needed(true, true, false, true));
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
    assert!(super::annotations::layout::estimate_unanchored_height("批注", false) > 46.0);
    assert!(super::annotations::layout::estimate_unanchored_height("批注", true) > 100.0);
}

#[::core::prelude::v1::test]
fn switching_mode_clears_all_transient_annotation_state() {
    let mut clip = ClipReaderState::loading("cap_a".into());
    clip.pending_sel = Some(PendingSelection {
        start: 1,
        end: 3,
        quote: "引".into(),
    });
    clip.active_hl_id = Some("h1".into());
    clip.active_hl_pill_open = true;
    clip.peek_hl_id = Some("h1".into());
    clip.hovered_hl_id = Some("h1".into());
    clip.anno_palette_id = Some("h1".into());
    clip.hl_note_cancel = true;
    let gen_before = clip.hover_gen;
    clip.clear_annotation_transients();
    assert!(clip.pending_sel.is_none());
    assert!(clip.editing_hl.is_none());
    assert!(!clip.hl_note_cancel);
    assert!(clip.active_hl_id.is_none());
    assert!(!clip.active_hl_pill_open);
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
    // 删除也只写当前文章本地历史：新建 → 删除 → 连续撤销只逐步回退本地栈，
    // 不触碰全局图库撤回栈（全局栈已不再有标注恢复变体）。
    let mut local_history = HighlightHistory::default();
    let empty: Vec<Highlight> = Vec::new();
    let with_one = vec![hl("h1", 0, 2)];
    local_history.record(&empty);
    local_history.record(&with_one);
    assert_eq!(local_history.undo(&empty).expect("undo delete"), with_one);
    assert_eq!(local_history.undo(&with_one).expect("undo create"), empty);
    assert!(local_history.undo(&empty).is_none());
    assert!(history_restore_guard_rejects_other_article());
}

fn history_restore_guard_rejects_other_article() -> bool {
    use super::annotations::highlight_restore_targets_article;
    !highlight_restore_targets_article(Some("cap_b"), Some("cap_b"), "cap_a")
        && !highlight_restore_targets_article(None, None, "cap_a")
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
    assert_eq!(payload["ui"]["add_note"], "Write note");
    assert_eq!(payload["ui"]["edit_note"], "Edit note");
    assert_eq!(payload["ui"]["style_underline"], "Underline");
    assert!(payload["ui"].get("style_wavy").is_none(), "新浮条不再下发波浪线入口");
    assert_eq!(payload["palette"][0]["label"], "Warm yellow");
    let payload_zh: serde_json::Value = serde_json::from_str(
        &crate::snapshot_webview::annotations_js::annotations_sync_payload_for_lang(
            &[hl("h1", 0, 2)],
            false,
            crate::i18n::Lang::ZhCn,
        ),
    )
    .unwrap();
    assert_eq!(payload_zh["ui"]["add_note"], "写批注");
    assert_eq!(payload_zh["ui"]["edit_note"], "改批注");
    assert_eq!(payload_zh["ui"]["style_underline"], "下划线");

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
    let unanchored = super::annotations::layout::estimate_unanchored_height("批注", true);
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
    clip.active_hl_pill_open = true;
    clip.peek_hl_id = Some("h1".into());
    clip.hovered_hl_id = Some("h1".into());
    clip.hover_gen = 7;

    clip.note_article_scroll();
    assert!(clip.pending_sel.is_none());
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
fn annotation_panel_is_quiet_in_canvas_margin_not_a_side_drawer() {
    use super::annotations::layout::{
        annotation_drawer_needed, margin_layer_should_render, margin_notes_fit,
        reader_column_pads_with_margin, MARGIN_NOTE_W, SCROLLBAR_GUTTER,
    };
    // 宽窗：同画布随文边注，放在右侧留白，查找/排版弹层打开时让位。
    let wide = 1800.0_f32;
    assert!(margin_notes_fit(wide, 740.0, 28.0));
    let (l, r) = reader_column_pads_with_margin(wide, 740.0, 28.0, true);
    let base = reader_column_pads(wide, 740.0, 28.0);
    assert_eq!((l, r), base, "宽窗边注可见时正文几何与关闭时一致，不挤压正文");
    assert_eq!(wide - SCROLLBAR_GUTTER - MARGIN_NOTE_W, 1520.0);
    assert!(margin_layer_should_render(true, false, false));
    assert!(!margin_layer_should_render(true, true, false));

    // 中等窗：可左移正文保版宽，正文右缘不压卡片。
    let (l, r) = reader_column_pads_with_margin(1100.0, 740.0, 28.0, true);
    let content = 1100.0 - l - r;
    assert!((content - 684.0).abs() < 0.01, "版宽保持 {content}");
    assert!(1100.0 - r <= 1100.0 - SCROLLBAR_GUTTER - MARGIN_NOTE_W);

    // 窄窗与快照：不退回独立右栏，窄窗纯净阅读由右侧抽屉承接；关闭后正文几何与未开面板一致。
    let narrow = 800.0_f32;
    let fits = margin_notes_fit(narrow, 740.0, 28.0);
    assert!(!fits);
    assert!(annotation_drawer_needed(true, true, false, fits));
    assert!(!annotation_drawer_needed(true, true, true, true), "快照不再用 GPUI 抽屉，由快照页内随文边注层承接");
    assert_eq!(
        reader_column_pads_with_margin(narrow, 740.0, 28.0, true),
        reader_column_pads(narrow, 740.0, 28.0),
        "放不下边注时不移动正文"
    );
}

#[::core::prelude::v1::test]
fn annotation_drawer_entry_visibility_follows_clean_and_snapshot_rules() {
    use super::annotations::layout::annotation_drawer_needed;
    use super::annotations::margin::margin_toggle_visible;
    // 纯净阅读与快照文章都常驻顶栏入口（0 条标注也可打开查看空态）；非文章不出现。
    assert!(margin_toggle_visible(true, true, 0));
    assert!(margin_toggle_visible(true, false, 3));
    assert!(margin_toggle_visible(true, false, 0));
    assert!(!margin_toggle_visible(false, true, 0));
    assert!(!annotation_drawer_needed(true, true, true, false));
}

#[::core::prelude::v1::test]
fn annotation_drawer_width_slide_and_scrim_contract() {
    use super::annotations::layout::{
        annotation_drawer_scrim_alpha, annotation_drawer_slide_offset, annotation_drawer_width,
        DRAWER_MAX_W, DRAWER_MIN_W, DRAWER_PANE_INSET,
    };
    // 宽度档位：常规面板按 58% 取档并夹在 260–352，小面板收窄仍给遮罩留边。
    assert_eq!(annotation_drawer_width(360.0), DRAWER_MIN_W);
    assert_eq!(annotation_drawer_width(600.0), 348.0);
    assert_eq!(annotation_drawer_width(800.0), DRAWER_MAX_W);
    assert_eq!(annotation_drawer_width(1400.0), DRAWER_MAX_W);
    let tiny = annotation_drawer_width(300.0);
    assert!(tiny > 0.0 && tiny <= 300.0 - DRAWER_PANE_INSET + 0.01);
    assert_eq!(annotation_drawer_width(f32::NAN), DRAWER_MIN_W);

    // 滑入位移：progress=0 完全藏在右缘外，progress=1 零位移；进度越界会被夹紧。
    assert_eq!(annotation_drawer_slide_offset(300.0, 0.0), 300.0);
    assert_eq!(annotation_drawer_slide_offset(300.0, 1.0), 0.0);
    assert_eq!(annotation_drawer_slide_offset(300.0, -1.0), 300.0);
    assert_eq!(annotation_drawer_slide_offset(300.0, 2.0), 0.0);
    let mid = annotation_drawer_slide_offset(300.0, 0.5);
    assert!((mid - 150.0).abs() < 0.01);

    // 轻遮罩：浅色更轻、暗色略深，均保持可见但不遮死正文。
    let light = annotation_drawer_scrim_alpha(false);
    let dark = annotation_drawer_scrim_alpha(true);
    assert!(light > 0.05 && dark > light && dark < 0.5);
}

#[::core::prelude::v1::test]
fn reader_typography_scales_headings_and_paragraph_rhythm() {
    use super::reader_typography::{
        heading_font_px, paragraph_gap_rems, reader_text_view_style, READER_BODY_BASE_PX,
    };
    use crate::palette::Palette;
    for body in [13.0_f32, 15.0, 18.0, 22.0] {
        let h1 = heading_font_px(1, body);
        let h2 = heading_font_px(2, body);
        let h3 = heading_font_px(3, body);
        let h4 = heading_font_px(4, body);
        assert!(h1 > h2 && h2 > h3 && h3 > h4 && h4 >= body.min(11.0), "body={body}");
        assert!(h4 > heading_font_px(5, body));
    }
    assert_eq!(heading_font_px(1, 15.0), 26.0);
    assert_eq!(heading_font_px(1, 0.0), heading_font_px(1, READER_BODY_BASE_PX));
    assert_eq!(heading_font_px(1, f32::NAN), heading_font_px(1, READER_BODY_BASE_PX));
    assert_eq!(heading_font_px(6, 1.0), 11.0);
    let gap = paragraph_gap_rems(15.0);
    assert!(gap > 0.9 && gap < 1.2);
    assert!(paragraph_gap_rems(22.0) >= paragraph_gap_rems(15.0));
    assert!(paragraph_gap_rems(0.0) > 0.0);
    assert!(paragraph_gap_rems(f32::NAN) > 0.0);

    let light = Palette::light();
    let dark = Palette::dark();
    let style = reader_text_view_style(&light, 15.0);
    assert!(!style.is_dark);
    assert!(style.heading_font_size.is_some());
    assert!(reader_text_view_style(&dark, 15.0).is_dark);
    let h = style.heading_font_size.as_ref().unwrap();
    assert_eq!(h(1, px(14.0)), px(26.0));
}

#[::core::prelude::v1::test]
fn head_block_leading_composition_keeps_head_first() {
    use super::head_block::{
        leading_block_for_item, READER_HEAD_COMMENT, READER_HEAD_MARKER,
    };
    use super::social::{SOCIAL_DECK_COMMENT, SOCIAL_DECK_MARKER};
    assert!(super::head_block::is_reader_head_comment(READER_HEAD_COMMENT));
    assert!(super::head_block::is_reader_head_comment(
        "  <!--fullfold-reader-head-->\n"
    ));
    assert!(!super::head_block::is_reader_head_comment(SOCIAL_DECK_COMMENT));
    assert_eq!(leading_block_for_item(true, ""), READER_HEAD_MARKER);
    assert_eq!(
        leading_block_for_item(true, SOCIAL_DECK_MARKER),
        format!("{READER_HEAD_MARKER}{SOCIAL_DECK_MARKER}")
    );
    assert_eq!(
        leading_block_for_item(false, SOCIAL_DECK_MARKER),
        SOCIAL_DECK_MARKER
    );
    assert_eq!(leading_block_for_item(false, ""), "");
}

#[::core::prelude::v1::test]
fn wide_zero_highlight_drawer_shares_one_visibility_state_with_esc() {
    use super::annotations::layout::{annotation_drawer_needed, margin_notes_fit};
    // 宽窗放得下边注：有标注时走随文边注（margin_visible=true），不渲染抽屉。
    let wide_fits = margin_notes_fit(1800.0, 740.0, 28.0);
    assert!(wide_fits);
    assert!(!annotation_drawer_needed(true, true, false, true));
    // 纯函数兜底：margin_visible=false 时（窄窗）打开态由抽屉承接；宽窗 0 标注的真实
    // 状态计算已改为 margin_notes_visible_for 恒不含 highlights 条件（见下方源码守卫）。
    assert!(annotation_drawer_needed(true, true, false, false));
    assert!(!annotation_drawer_needed(false, true, false, false));
    // 窄窗有/无标注都由抽屉承接；关闭时不渲染。
    let narrow_fits = margin_notes_fit(800.0, 740.0, 28.0);
    assert!(!narrow_fits);
    assert!(annotation_drawer_needed(true, true, false, narrow_fits));
    assert!(!annotation_drawer_needed(false, true, false, narrow_fits));

    // 源码级防漂移：pane 渲染必须复用 annotation_drawer_visible，且其判定必须基于
    // 与宽屏边注同源的 margin_notes_visible_for，而不是旧的 margin_notes_fit_here。
    let src = |rel: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/reader").join(rel),
        )
        .expect("read reader source")
    };
    let pane = src("pane.rs");
    assert!(pane.contains("let drawer_open = self.annotation_drawer_visible();"));
    let margin = src("annotations/margin.rs");
    let body_ix = margin.find("pub(crate) fn annotation_drawer_visible").expect("drawer visible fn");
    let body = &margin[body_ix..];
    let end = body.find("\n    /// ").or_else(|| body.find("\n    }\n")).unwrap_or(body.len());
    let body = &body[..end];
    assert!(body.contains("margin_notes_visible_for"), "Esc 判定必须与宽屏边注同源");
    assert!(body.contains("annotation_drawer_needed"));
    assert!(!body.contains("margin_notes_fit_here()"), "不得再用与渲染不一致的 fit 判定");

    // 宽屏 0 标注与 N 标注统一走透明留白面板：宽屏可见性不得再按 highlights 数量分裂。
    let vis_ix = margin
        .find("pub(crate) fn margin_notes_visible_for")
        .expect("margin visible fn");
    let vis_tail = &margin[vis_ix..];
    let vis_end = vis_tail[1..]
        .find("\n    /// ")
        .or_else(|| vis_tail[1..].find("\n    }\n"))
        .map(|i| i + 1)
        .unwrap_or(vis_tail.len());
    let vis_body = &vis_tail[..vis_end];
    assert!(
        !vis_body.contains("highlights.is_empty()"),
        "宽屏 0 标注不得因无高点而退回抽屉"
    );
    let header = src("header_layout.rs");
    let clean_ix = header
        .find("let clean_article = clip.is_some_and")
        .expect("clean article gate");
    let clean_tail = &header[clean_ix..];
    let clean_end = clean_tail.find("});").map(|i| i + 3).unwrap_or(clean_tail.len());
    assert!(
        !clean_tail[..clean_end].contains("highlights.is_empty()"),
        "宽屏面板形态不得按标注数量分裂"
    );

    // 抽屉内「定位」：必须先收起抽屉遮罩，再滚动正文并保持激活强调，不能再调用会重开抽屉的激活路径。
    let card = src("annotations/card.rs");
    let locate_ix = card.find("IconName::LocateFixed").expect("locate button");
    let locate_tail = &card[locate_ix..];
    assert!(locate_tail.contains("locate_annotation_from_card(&id_locate"));
    assert!(!locate_tail.contains("reveal_highlight(&id_locate"));
    let highlights = src("highlights.rs");
    let fn_ix = highlights.find("pub(crate) fn locate_annotation_from_card").expect("locate fn");
    let fn_end = highlights[fn_ix + 1..]
        .find("\n    /// ")
        .map(|i| fn_ix + 1 + i)
        .unwrap_or(highlights.len());
    let fn_body = &highlights[fn_ix..fn_end];
    let close_ix = fn_body.find("set_reader_annotations_visible(false, cx)").expect("close drawer");
    let scroll_ix = fn_body.find("reveal_highlight_scroll(hl_id, cx)").expect("scroll body");
    assert!(close_ix < scroll_ix, "必须先关闭抽屉再滚动正文");
    assert!(!fn_body.contains("activate_annotation"), "抽屉定位不得重新打开抽屉");
}


#[::core::prelude::v1::test]
fn annotation_hover_wait_only_resets_when_intent_changes() {
    use super::AnnotationHoverWait;
    let mut clip = super::ClipReaderState::loading("cap_hover_wait".into());
    let first = clip.advance_annotation_hover_wait(AnnotationHoverWait::ShowPeek("h1".into()));
    assert!(first.is_some());
    let generation = clip.hover_gen;
    // 同一标注上继续移动鼠标：不得重启 300ms 计时。
    for _ in 0..20 {
        assert_eq!(
            clip.advance_annotation_hover_wait(AnnotationHoverWait::ShowPeek("h1".into())),
            None
        );
        assert_eq!(clip.hover_gen, generation);
    }
    // 切换到另一条或收起意图才推进代次并替换计时器。
    assert!(clip.advance_annotation_hover_wait(AnnotationHoverWait::ShowPeek("h2".into())).is_some());
    assert_eq!(clip.hover_gen, generation + 1);
    assert!(clip.advance_annotation_hover_wait(AnnotationHoverWait::HidePeek).is_some());
    assert_eq!(clip.advance_annotation_hover_wait(AnnotationHoverWait::Idle), None);
    clip.cancel_annotation_hover_wait();
    assert_eq!(clip.hover_wait, AnnotationHoverWait::Idle);
    assert_eq!(clip.hover_gen, generation + 3);
}

#[::core::prelude::v1::test]
fn annotation_panel_has_no_subheader_and_header_build_ignores_annotation_state() {
    let src = |rel: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/ui/reader")
                .join(rel),
        )
        .expect("read reader source")
    };
    let pane = src("pane.rs");
    let toolbar = src("toolbar.rs");
    let header = src("header_layout.rs");
    let panel = src("annotations/panel.rs");
    let margin = src("annotations/margin.rs");
    let layout = src("annotations/layout.rs");

    // 结构守卫（直击原始回归）：顶栏构建片段不得出现任何标注状态/面板渲染。
    let header_start = pane.find("let mut header = h_flex()").expect("header builder");
    let header_end = pane[header_start..]
        .find("outer = outer.child(header);")
        .map(|i| header_start + i)
        .expect("header append");
    let header_slice = &pane[header_start..header_end];
    for forbidden in [
        "annotations_open",
        "margin_notes_on",
        "annotations::",
        "render_annotation_margin",
        "margin_panel",
    ] {
        assert!(!header_slice.contains(forbidden), "顶栏构建不得依赖标注状态: {forbidden}");
    }
    // 宽屏面板在 main_row（顶栏下方内容区）之后挂载；顶栏与面板计划来自统一生产入口。
    let main_row_ix = pane.find("outer = outer.child(main_row);").expect("main_row append");
    let panel_call_ix = pane.find("render_annotation_margin_panel(").expect("panel call");
    assert!(panel_call_ix > main_row_ix, "宽屏面板必须在顶栏/正文行之后挂载");
    assert!(pane.contains("self.reader_chrome_plan("), "顶栏与面板计划必须走统一生产入口");
    assert!(!pane.contains("render_annotation_margin_header"));
    assert!(!pane.contains("margin_header"));
    assert!(header.contains("pub(crate) const READER_HEADER_H: f32 = 52.0;"));

    // ReaderHeaderInput 不得回流出 margin/panel 槽位字段；生产计划函数必须消费 annotations_open 与面板几何。
    let input_start = header.find("pub(crate) struct ReaderHeaderInput").expect("input struct");
    let input_end = header[input_start..]
        .find("\n}")
        .map(|i| input_start + i + 2)
        .expect("input struct end");
    let input_struct = &header[input_start..input_end];
    assert!(!input_struct.contains("margin"), "ReaderHeaderInput 不得含 margin 面板槽位字段");
    assert!(!input_struct.contains("panel"), "ReaderHeaderInput 不得含 panel 槽位字段");
    assert!(!header.contains("margin_header"));
    let plan_ix = header.find("pub(crate) fn plan_reader_chrome").expect("plan fn");
    let plan_slice = &header[plan_ix..];
    assert!(plan_slice.contains("input.annotations_open"));
    assert!(plan_slice.contains("margin_panel_geometry"));
    assert!(header.contains("from_reader_state"));

    // 标注区整条移除右上角孤立 ❐/× 子顶栏：面板与抽屉都不再有顶条 helper/按钮/草稿占位。
    assert!(!panel.contains("标注 ({n})"), "面板源码不得再输出「标注 (N)」");
    assert!(!panel.contains("head_title_and_count"));
    assert!(!panel.contains("render_annotation_panel_head"), "不得再保留面板子顶条 helper");
    assert!(!panel.contains("panel_head_icon"), "不得再保留子顶栏图标按钮");
    assert!(!panel.contains("anno:margin-copy") && !panel.contains("anno:margin-close"));
    assert!(!panel.contains("anno:drawer-copy") && !panel.contains("anno:drawer-close"));
    assert!(!panel.contains("IconName::Copy") && !panel.contains("IconName::X"));
    assert!(!panel.contains("条草稿"), "不再保留孤立的草稿计数子顶条");
    assert!(!panel.contains("PANEL_HEAD_H"), "不再预留 44px 子顶条高度");
    assert!(
        panel.contains("在左侧选中文字，即可高亮并添加批注"),
        "0 标注宽屏留白需轻放淡灰提示"
    );
    assert!(panel.contains("item.highlights.is_empty()"), "空态提示仅在 0 标注时显示");
    assert!(panel.contains(".text_color(p.text_tertiary)"), "空态提示走语义淡灰");
    assert!(!panel.contains("divider") && !panel.contains("border_b_1"));

    // 宽屏面板与抽屉均无边框/无分割线；面板透明融入画布，几何在顶栏底线以下、滚动条槽留在面板外。
    assert!(
        !panel.contains(".border_l_1()") && !panel.contains("border_color(divider)"),
        "标注面板/抽屉不得再加左侧竖线或 divider 参数"
    );
    assert!(!panel.contains("panel_plan.divider") && !panel.contains("p.divider"));
    assert!(panel.contains("MARGIN_PANEL_PAD_R"));
    assert!(layout.contains("let right = (pane_w - SCROLLBAR_GUTTER).max(0.0);"));
    assert!(layout.contains("pub(crate) const MARGIN_PANEL_W: f32 = MARGIN_PANEL_PAD_L + MARGIN_NOTE_W;"));
    assert!(!layout.contains("PANEL_HEAD_H"), "布局不再保留子顶条高度常量");
    assert!(
        layout.contains("cards_top: top + MARGIN_SAFE_Y"),
        "卡片/提示从顶栏下安全线直接起始"
    );
    assert!(margin.contains("panel_geo.cards_top"));
    let shell_start = panel
        .find("pub(crate) fn render_annotation_margin_panel")
        .expect("margin panel fn");
    let shell_end = panel[shell_start..]
        .find("/// 窄窗右侧滑出抽屉")
        .map(|i| shell_start + i)
        .unwrap_or(panel.len());
    let shell = &panel[shell_start..shell_end];
    assert!(!shell.contains(".border_l_1()"), "宽屏面板壳不得有左侧竖线");
    assert!(!shell.contains(".bg(p.canvas)"), "宽屏面板壳必须透明融入阅读画布");
    assert!(!shell.contains(".border_color"), "宽屏面板壳不得带描边/分割线");
    assert!(shell.contains(".occlude()"), "面板仍只拦截自身范围点击");
    assert!(!shell.contains(".shadow("), "宽屏面板壳透明无阴影");
    assert!(!shell.contains(".border_b_1()"), "宽屏面板壳不得有顶条横线");
    assert!(!shell.contains("0x"), "面板必须走 Palette token，不得写私有色值");

    // 窄窗抽屉保留抬起底色 + 柔和阴影的浮层质感，但无左竖线、无顶条横线、无子顶栏。
    let drawer_start = panel.find("pub(crate) fn render_annotation_drawer").expect("drawer fn");
    let drawer = &panel[drawer_start..];
    assert!(drawer.contains(".bg(p.raised)"));
    assert!(drawer.contains(".shadow(popup_shadow(p.is_dark))"));
    assert!(!drawer.contains(".border_l_1()"), "窄窗抽屉不得有左侧竖线");
    assert!(!drawer.contains(".border_b_1()"), "抽屉不得有横分割线");
    assert!(!drawer.contains(".child(head)"), "抽屉不得再挂子顶栏");
    assert!(!drawer.contains("render_annotation_panel_head"));
    assert!(!drawer.contains("anno:drawer-copy") && !drawer.contains("anno:drawer-close"));
    assert!(drawer.contains("在左侧选中文字，即可高亮并添加批注"), "0 标注抽屉显示空态提示");

    // 卡片无外扩阴影：圆角 + p.raised 底色 + border_1 细描边（高亮描边走 mix），不再挂 pill_shadow/shadow。
    let card = src("annotations/card.rs");
    assert!(!card.contains("pill_shadow"), "标注卡片不得使用 pill_shadow");
    assert!(!card.contains(".shadow("), "标注卡片不得挂常驻或高亮外扩阴影");
    assert!(card.contains(".border_1()"), "卡片保持 1px 细描边");
    assert!(card.contains(".bg(p.raised)"), "卡片保持抬起底色");
    assert!(card.contains("mix(p.border, dot, 0.30)"), "高亮时保留描边混色");
    assert!(card.contains(".rounded(px(11.))"), "卡片保持圆角");
    assert!(!card.contains("0x"), "卡片颜色必须走 Palette token");

    // 面板计划不再携带已废弃的分隔线色。
    assert!(!header.contains("divider"), "ReaderChrome 计划不得再携带分隔线 token");

    // 顶栏工具 rect 探针：逐个核对真实 tile_rect_probe 调用及其所属函数。
    // 不能只看标签映射（toolbar.rs 的标签表包含全部 key，但只有 focus 在这里真正挂探针）。
    fn function_body<'a>(source: &'a str, name: &str) -> &'a str {
        let needle = format!("fn {name}(");
        let start = source
            .find(&needle)
            .unwrap_or_else(|| panic!("找不到函数 {name}"));
        let line_start = source[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let indent = source[line_start..start]
            .chars()
            .take_while(|c| *c == ' ')
            .count();
        let closing = format!("{}}}", " ".repeat(indent));
        let mut pos = source[start..]
            .find('\n')
            .map(|i| start + i + 1)
            .unwrap_or(source.len());
        while pos < source.len() {
            let next = source[pos..]
                .find('\n')
                .map(|i| pos + i)
                .unwrap_or(source.len());
            let line = source[pos..next].trim_end_matches('\r');
            if line == closing {
                return &source[start..next];
            }
            pos = next + 1;
        }
        &source[start..]
    }
    fn has_function_probe(source: &str, function: &str, key: &str) -> bool {
        let body = function_body(source, function);
        let quoted = format!("\"{key}\"");
        body.match_indices("tile_rect_probe").any(|(ix, _)| {
            let call = &body[ix..];
            let end = call.find(')').map(|i| i + 1).unwrap_or(call.len());
            call[..end].contains(&quoted)
        })
    }
    for (source, function, key) in [
        (toolbar.as_str(), "reader_focus_button", "rp:focus"),
        (pane.as_str(), "render_reader_pane", "rp:find"),
        (margin.as_str(), "render_margin_toggle", "rp:annotations"),
        (pane.as_str(), "render_reader_pane", "rp:archive"),
        (pane.as_str(), "render_reader_pane", "rp:inspector"),
    ] {
        assert!(
            has_function_probe(source, function, key),
            "缺少真实顶栏按钮探针 key={key} function={function}"
        );
    }
    // 内存负例：只保留标签映射而删掉真实探针调用时，必须有检查失败。
    assert!(
        !has_function_probe(
            &toolbar.replace("tile_rect_probe(", "probe_removed("),
            "reader_focus_button",
            "rp:focus"
        ),
        "只剩标签映射不应通过 focus 探针检查"
    );
    let pane_no_probe = pane.replace("tile_rect_probe(", "probe_removed(");
    for key in ["rp:find", "rp:archive", "rp:inspector"] {
        assert!(
            !has_function_probe(&pane_no_probe, "render_reader_pane", key),
            "去掉真实探针后不应通过 key={key}"
        );
    }
    assert!(
        !has_function_probe(
            &margin.replace("tile_rect_probe(", "probe_removed("),
            "render_margin_toggle",
            "rp:annotations"
        ),
        "去掉 annotations 真实探针后不应通过"
    );
}


#[::core::prelude::v1::test]
fn copy_all_highlights_lives_in_reader_more_menu() {
    use crate::ui::content::reader_more_copy_highlights_visible;
    assert!(reader_more_copy_highlights_visible(true, true));
    assert!(!reader_more_copy_highlights_visible(true, false), "0 标注不占菜单位");
    assert!(!reader_more_copy_highlights_visible(false, true), "非文章不提供复制全部标注");
    let more = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/ui/content/reader_more.rs"),
    )
    .expect("read reader_more");
    assert!(more.contains("复制全部标注"), "更多菜单需提供「复制全部标注」");
    assert!(more.contains("this.copy_all_highlights_md(cx)"), "复用现有复制全部标注实现");
    assert!(more.contains("reader_more_copy_highlights_visible"));
    // 旧子顶栏的复制/关闭回调已清理，能力不丢失。
    assert!(!more.contains("anno:margin-copy") && !more.contains("anno:drawer-copy"));
}

