use super::*;

#[::core::prelude::v1::test]
fn margin_fits_symmetric_and_elastic_but_never_breaks_column() {
    // medium 版宽 740、常规侧距 28：按 MARGIN_RESERVE 计算 1292 起完全居中；1036 起弹性左移。
    assert!(margin_notes_fit(1292.0, 740.0, 28.0));
    assert!(margin_notes_fit(1036.0, 740.0, 28.0));
    assert!(!margin_notes_fit(1035.0, 740.0, 28.0));
    let (l, r) = reader_column_pads_with_margin(1500.0, 740.0, 28.0, true);
    let (sl, sr) = reader_column_pads(1500.0, 740.0, 28.0);
    assert_eq!((l, r), (sl, sr), "对称区间不移动正文");
    let (l, r) = reader_column_pads_with_margin(1100.0, 740.0, 28.0, true);
    assert_eq!(r, MARGIN_RESERVE);
    assert_eq!(1100.0 - l - r, 740.0 - 56.0, "版宽保持");
    assert!(l >= LEFT_TOC_SAFE);
    // 边注不可见：与旧几何逐像素一致。
    assert_eq!(
        reader_column_pads_with_margin(1100.0, 740.0, 28.0, false),
        reader_column_pads(1100.0, 740.0, 28.0)
    );
}

#[::core::prelude::v1::test]
fn active_card_is_pinned_and_others_move_without_overlap() {
    let cards = [
        MarginCard { index: 0, anchor: 100.0, height: 50.0 },
        MarginCard { index: 1, anchor: 140.0, height: 80.0 },
        MarginCard { index: 2, anchor: 200.0, height: 60.0 },
    ];
    let placed = layout_margin_cards(&cards, Some(1), 60.0, 600.0, 10.0);
    assert_eq!(placed[1].1, 136.0, "激活卡钉在锚点");
    assert!(placed[0].1 + 50.0 + 10.0 <= placed[1].1);
    assert!(placed[1].1 + 80.0 + 10.0 <= placed[2].1);
    // 输入顺序不变，渲染可按下标直接取。
    assert_eq!(placed.iter().map(|(ix, _)| *ix).collect::<Vec<_>>(), vec![0, 1, 2]);
}

#[::core::prelude::v1::test]
fn cards_push_down_when_anchors_are_too_close() {
    let cards = [
        MarginCard { index: 0, anchor: 100.0, height: 50.0 },
        MarginCard { index: 1, anchor: 105.0, height: 50.0 },
        MarginCard { index: 2, anchor: 110.0, height: 50.0 },
    ];
    let placed = layout_margin_cards(&cards, None, 60.0, 600.0, 10.0);
    for pair in placed.windows(2) {
        assert!(pair[0].1 + 50.0 + 10.0 <= pair[1].1 + 0.01, "{placed:?}");
    }
}

#[::core::prelude::v1::test]
fn card_height_estimate_has_room_for_notes_and_compact_editor() {
    assert!(estimate_card_height("", "引文", false) >= 46.0);
    let one = estimate_card_height("一句批注", "引文", false);
    let editing = estimate_card_height("一句批注", "引文", true);
    // 编辑态是紧凑自然高度（旧估算 46+122=168 会在按钮下方留出约 38px 空白）。
    assert_eq!(editing, CARD_EDITOR_H);
    assert!((128.0..=140.0).contains(&editing), "editing={editing}");
    assert!(editing > one + 20.0);
    assert!(editing < 168.0);
    // 编辑态高度不受批注文本长短影响。
    assert_eq!(
        estimate_card_height(&"字".repeat(100), "引文", true),
        editing
    );
    let long = estimate_card_height(&"字".repeat(100), "引文", false);
    assert!(long > one);
    // 超长中文批注正文封顶 NOTE_BODY_MAX_H（超出由卡片内部滚动承接），不再无限撑高卡片。
    let huge_note = (0..40).map(|_| "这是一段超长中文批注测试").collect::<Vec<_>>().join("\n");
    let h0 = estimate_card_height(&huge_note, "引文", false);
    let h1 = estimate_card_height(&huge_note, "引文", false);
    let capped = 26.0 + 18.6 + 8.0 + NOTE_BODY_MAX_H + 8.0 + CARD_ACTION_ROW_H;
    assert!(h0 <= capped + 0.01, "长批注正文高度应封顶: h0={h0}");
    assert!((h0 - capped).abs() < 0.01, "长批注应封顶到可滚视口: h0={h0}, capped={capped}");
    assert_eq!(h0, h1);
    // 封顶后多卡防重叠间距仍严格成立。
    let placed = layout_margin_cards(
        &[
            MarginCard { index: 0, anchor: 100.0, height: h0 },
            MarginCard { index: 1, anchor: 110.0, height: h1 },
        ],
        None,
        0.0,
        5000.0,
        MARGIN_CARD_GAP,
    );
    assert!(placed[1].1 - placed[0].1 >= h0 + MARGIN_CARD_GAP - 0.01);
}

#[::core::prelude::v1::test]
fn card_height_wraps_full_quote_and_reserves_always_visible_action_row() {
    assert_eq!(CARD_ACTION_ROW_H, 24.0);
    // 底部常显操作行（8 色点 + 4 个图标按钮）固定占 8px 段距 + 24px 行高。
    let base = estimate_card_height("", "引文", false);
    assert!((base - (26.0 + 18.6 + 8.0 + CARD_ACTION_ROW_H)).abs() < 0.01);
    let with_note = estimate_card_height("批注", "引文", false);
    assert!((with_note - base - (8.0 + 21.45)).abs() < 0.01);
    // 引文完整换行，不截断为两行：长引文按加权行数计入高度。
    let short_quote = "一句引文";
    let long_quote = "这一句引文故意写得非常长用来验证完整换行不会被截断".repeat(4);
    let short_h = estimate_card_height("批注", short_quote, false);
    let long_h = estimate_card_height("批注", &long_quote, false);
    assert!(long_h > short_h + 18.6 * 4.0, "长引文必须按完整换行撑高: {short_h} -> {long_h}");
}

fn assert_no_overlap(cards: &[MarginCard], placed: &[(usize, f32)], gap: f32) {
    let mut sorted: Vec<(f32, f32)> = placed
        .iter()
        .map(|(ix, y)| (*y, cards[*ix].height))
        .collect();
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    for pair in sorted.windows(2) {
        assert!(
            pair[0].0 + pair[0].1 + gap <= pair[1].0 + 0.01,
            "overlap detected: {sorted:?}"
        );
    }
}

#[::core::prelude::v1::test]
fn real_viewports_1040x660_and_1360x860_never_overlap() {
    // 1040×660 可用高度 [60, 584] (524px)；1360×860 可用高度 [60, 784] (724px)。
    for &(top, bottom) in &[(60.0_f32, 584.0_f32), (60.0_f32, 784.0_f32)] {
        // 1. 单卡超高（1200px > 可用高度）+ 第二张卡
        let tall = [
            MarginCard { index: 0, anchor: 100.0, height: 1200.0 },
            MarginCard { index: 1, anchor: 200.0, height: 120.0 },
        ];
        let p_tall = layout_margin_cards(&tall, None, top, bottom, MARGIN_CARD_GAP);
        assert_eq!(p_tall[0].1, top);
        assert_no_overlap(&tall, &p_tall, MARGIN_CARD_GAP);

        // 2. 多卡挤在底部（总高超过可用高度）：绝不压回顶部重叠
        let crowded: Vec<MarginCard> = (0..6)
            .map(|i| MarginCard { index: i, anchor: bottom - 30.0 + i as f32 * 4.0, height: 150.0 })
            .collect();
        let p_crowded = layout_margin_cards(&crowded, None, top, bottom, MARGIN_CARD_GAP);
        assert_eq!(p_crowded[0].1, top);
        assert_no_overlap(&crowded, &p_crowded, MARGIN_CARD_GAP);

        // 3. 多卡挤在底部但总高可容纳：向上利用余量留在视口内且不重叠
        let fit_bottom = [
            MarginCard { index: 0, anchor: bottom - 20.0, height: 100.0 },
            MarginCard { index: 1, anchor: bottom - 15.0, height: 100.0 },
            MarginCard { index: 2, anchor: bottom - 10.0, height: 100.0 },
        ];
        let p_fit = layout_margin_cards(&fit_bottom, None, top, bottom, MARGIN_CARD_GAP);
        assert_no_overlap(&fit_bottom, &p_fit, MARGIN_CARD_GAP);
        assert!(p_fit[2].1 + 100.0 <= bottom + 0.01);
        assert!(p_fit[0].1 >= top - 0.01);

        // 4. 编辑态激活卡在底部/顶部，上下各有卡片：严格不重叠
        let active_cases = [
            MarginCard { index: 0, anchor: top + 10.0, height: 140.0 },
            MarginCard { index: 1, anchor: top + 20.0, height: 140.0 },
            MarginCard { index: 2, anchor: bottom - 10.0, height: CARD_EDITOR_H },
            MarginCard { index: 3, anchor: bottom - 5.0, height: 140.0 },
        ];
        for act in [0usize, 1, 2, 3] {
            let p_act = layout_margin_cards(&active_cases, Some(act), top, bottom, MARGIN_CARD_GAP);
            assert_no_overlap(&active_cases, &p_act, MARGIN_CARD_GAP);
        }

        // 5. 长文滚动：锚点逐步上移过程中始终不重叠
        for step in 0..8 {
            let scroll = step as f32 * 90.0;
            let scrolling = [
                MarginCard { index: 0, anchor: 300.0 - scroll, height: 220.0 },
                MarginCard { index: 1, anchor: 420.0 - scroll, height: 260.0 },
                MarginCard { index: 2, anchor: 540.0 - scroll, height: 180.0 },
            ];
            let p_scr = layout_margin_cards(&scrolling, None, top, bottom, MARGIN_CARD_GAP);
            assert_no_overlap(&scrolling, &p_scr, MARGIN_CARD_GAP);
        }
    }
}

#[::core::prelude::v1::test]
fn margin_budgets_keep_anchored_and_unanchored_disjoint() {
    for &(top, bottom) in &[(60.0_f32, 584.0_f32), (60.0_f32, 784.0_f32)] {
        // 1. 仅锚定
        let b_only_a = compute_margin_budgets(top, bottom, true, 0.0, MARGIN_CARD_GAP);
        assert_eq!(b_only_a.anchored_bottom, bottom);
        assert_eq!(b_only_a.anchored_max_card_h, bottom - top);

        // 2. 锚定 + 超高未锚定（800px > 视口）：锚定区保留 >= 160px 且与未锚定区严格相隔 gap
        let b_huge_u = compute_margin_budgets(top, bottom, true, 800.0, MARGIN_CARD_GAP);
        assert!(b_huge_u.anchored_bottom - top >= 160.0 - 0.01);
        assert!(b_huge_u.unanchored_top >= b_huge_u.anchored_bottom + MARGIN_CARD_GAP - 0.01);
        assert_eq!(b_huge_u.anchored_max_card_h, b_huge_u.anchored_bottom - top);
        assert!(b_huge_u.unanchored_max_card_h <= (bottom - b_huge_u.unanchored_top) - 24.0 + 0.01);
        // 编辑态（134px）在 1040×660 下仍可完整落在锚定预算内
        assert!(CARD_EDITOR_H <= b_huge_u.anchored_max_card_h);

        // 3. 锚定 + 适中未锚定（120px）：未锚定不被挤压，锚定底边精确扣减
        let b_small_u = compute_margin_budgets(top, bottom, true, 120.0, MARGIN_CARD_GAP);
        assert!((bottom - b_small_u.unanchored_top - 120.0).abs() < 0.01);
        assert!((b_small_u.anchored_bottom - (bottom - 120.0 - MARGIN_CARD_GAP)).abs() < 0.01);

        // 4. 仅未锚定（800px）：吃满视口，单卡上限严格 <= total_h - 24
        let b_only_u = compute_margin_budgets(top, bottom, false, 800.0, MARGIN_CARD_GAP);
        assert_eq!(b_only_u.unanchored_top, top);
        assert_eq!(b_only_u.unanchored_max_card_h, (bottom - top) - 24.0);
    }
}

#[::core::prelude::v1::test]
fn scroll_plan_has_non_negative_coords_scroll_range_and_reaches_first_last_active() {
    for &(top, bottom) in &[(60.0_f32, 584.0_f32), (60.0_f32, 784.0_f32)] {
        let vh = bottom - top;
        // 1. 激活卡在顶部（index=2），上方 2 张卡原本被推到负 y；归一化后全非负、首末卡均可达、激活卡滚入视野。
        let cards = [
            MarginCard { index: 0, anchor: top + 2.0, height: 140.0 },
            MarginCard { index: 1, anchor: top + 6.0, height: 140.0 },
            MarginCard { index: 2, anchor: top + 10.0, height: CARD_EDITOR_H },
            MarginCard { index: 3, anchor: top + 14.0, height: 180.0 },
            MarginCard { index: 4, anchor: top + 18.0, height: 180.0 },
        ];
        let plan = build_margin_scroll_plan(&cards, Some(2), top, bottom, MARGIN_CARD_GAP, 0.0);
        assert_eq!(plan.items.len(), 5);
        for &(_, y) in &plan.items {
            assert!(y >= 0.0, "存在不可达负 y: {y}");
        }
        // 首卡在 scroll=0 可见（y==0），末卡底边在 scroll=max_scroll 可达。
        let first_y = plan.items[0].1;
        let last_y = plan.items[4].1;
        assert_eq!(first_y, 0.0, "首卡应归零以便滚到顶可达");
        assert!(plan.content_height >= last_y + 180.0 - 0.01);
        assert!(plan.max_scroll > 0.0, "溢出总高应产生正可滚范围");
        assert!(last_y + 180.0 <= plan.max_scroll + vh + 0.01, "末卡底边应在 max_scroll 内可达");

        // 激活卡（index=2）被下移后若部分/完全在视口外，target_scroll 应将其滚入视野。
        let act_y = plan.items[2].1;
        let sy = plan.target_scroll.unwrap_or(0.0);
        assert!(sy >= 0.0 && sy <= plan.max_scroll);
        assert!(act_y >= sy - 0.01 && act_y + CARD_EDITOR_H <= sy + vh + 0.01);

        // 2. 6 张卡无激活挤在底部：首卡 y==0，末卡底边 <= max_scroll + vh，且 content_height > vh。
        let crowded: Vec<MarginCard> = (0..6)
            .map(|i| MarginCard { index: i, anchor: bottom - 20.0 + i as f32 * 2.0, height: 150.0 })
            .collect();
        let p_crowd = build_margin_scroll_plan(&crowded, None, top, bottom, MARGIN_CARD_GAP, 0.0);
        assert_eq!(p_crowd.items[0].1, 0.0);
        assert!(p_crowd.content_height > vh);
        assert!(p_crowd.max_scroll > 0.0);
        assert!(p_crowd.items[5].1 + 150.0 <= p_crowd.max_scroll + vh + 0.01);

        // 3. 不溢出时 max_scroll == 0，且超界 current_scroll 会被夹回 0。
        let small = [MarginCard { index: 0, anchor: top + 20.0, height: 80.0 }];
        let p_small = build_margin_scroll_plan(&small, None, top, bottom, MARGIN_CARD_GAP, 300.0);
        assert_eq!(p_small.max_scroll, 0.0);
        assert_eq!(p_small.target_scroll, Some(0.0));
    }
}

#[::core::prelude::v1::test]
fn fold_mark_left_stays_inside_real_narrow_pane() {
    use super::fold_mark_left;
    // 1040×660 展开信息栏时真实阅读面板约 283（x0=460）：标记 20px 必须完全落在 pane 内，不压信息栏。
    let pane_x0 = 460.0_f32;
    let pane_w = 283.0_f32;
    let left = fold_mark_left(pane_x0, pane_w);
    assert!(left + 20.0 <= pane_x0 + pane_w + 0.01, "fold mark right {}", left + 20.0);
    assert!(left >= pane_x0 + pane_w - 28.0 - 0.01);
    for pane_w in [120.0_f32, 180.0, 283.0, 400.0] {
        let l = fold_mark_left(100.0, pane_w);
        assert!(l + 20.0 <= 100.0 + pane_w + 0.01 || pane_w < 20.0);
        assert!(l >= 100.0 - 0.01);
    }
}


#[::core::prelude::v1::test]
fn annotation_floaters_use_real_bounds_and_computed_heights_not_fixed_numbers() {
    use super::{
        NOTE_BODY_MAX_H, PEEK_W, HAND_EDITOR_W, hand_editor_card_height,
        layout_annotation_editor, layout_annotation_peek, peek_card_height,
    };
    // 内容越长估算越高，但正文高度封顶到可滚动上限。
    let short = peek_card_height("短批注");
    let long = peek_card_height(&"这是一段很长的批注内容".repeat(80));
    assert!(long > short);
    assert!(long <= 2.0 * 10.0 + 16.0 + 6.0 + NOTE_BODY_MAX_H + 6.0 + 24.0 + 0.01);
    // 高亮真实行框（带宽高）靠近阅读区底部时，按真实高度翻面到上方。
    let view = crate::overlay_pos::Rect::new(100.0, 52.0, 700.0, 500.0);
    let anchor = crate::overlay_pos::Rect::new(220.0, 500.0, 180.0, 26.0);
    let peek = layout_annotation_peek(anchor, &"批注内容".repeat(20), view);
    assert_eq!(peek.width, PEEK_W);
    assert!(peek.placed.flipped);
    assert!(peek.placed.y + peek.height <= view.bottom() - crate::overlay_pos::SAFE_MARGIN + 0.01);
    assert!(peek.placed.x >= view.x + crate::overlay_pos::SAFE_MARGIN);
    let editor = layout_annotation_editor(anchor, view);
    assert_eq!(editor.width, HAND_EDITOR_W);
    assert!(editor.height > 120.0);
    assert_eq!(editor.height, hand_editor_card_height());
    assert!(editor.placed.flipped);
    // 视口太矮时给出 max_height 让渲染层内部滚动，而不是假装放得下。
    let tiny = crate::overlay_pos::Rect::new(0.0, 0.0, 320.0, 90.0);
    let clipped = layout_annotation_peek(
        crate::overlay_pos::Rect::new(40.0, 30.0, 100.0, 20.0),
        "很长的批注",
        tiny,
    );
    assert!(clipped.placed.max_height.is_some());
}

#[::core::prelude::v1::test]
fn margin_panel_starts_below_header_clears_head_and_keeps_scrollbar_gutter() {
    use super::{
        layout_margin_cards, margin_card_left, margin_notes_fit, margin_panel_geometry, MarginCard,
        MARGIN_NOTE_W, MARGIN_PANEL_PAD_L, MARGIN_PANEL_PAD_R, MARGIN_PANEL_W, MARGIN_SAFE_Y,
        PANEL_HEAD_H, SCROLLBAR_GUTTER,
    };
    use crate::ui::reader_pane::header_layout::READER_HEADER_H;
    use crate::ui::reader_pane::READER_BOTTOM_BAR_H;

    // 面板宽度只含左内边距 + 卡片宽；右侧 16px 滚动条槽必须完整留在面板外。
    assert_eq!(MARGIN_PANEL_W, MARGIN_PANEL_PAD_L + MARGIN_NOTE_W);
    assert!(MARGIN_PANEL_PAD_L + MARGIN_PANEL_PAD_R < MARGIN_PANEL_W);
    for (pane_w, viewport_h) in [
        (292.0_f32, 720.0_f32),
        (300.0, 720.0),
        (600.0, 720.0),
        (1040.0, 600.0),
        (1168.0, 900.0),
        (1392.0, 720.0),
    ] {
        let geo = margin_panel_geometry(pane_w, viewport_h);
        let scrollbar_slot_left = pane_w - SCROLLBAR_GUTTER;
        // 顶边严格在顶栏底线以下，底边止于底部归类栏上缘。
        assert_eq!(geo.rect.y, READER_HEADER_H);
        assert_eq!(geo.head_bottom, READER_HEADER_H + PANEL_HEAD_H);
        assert_eq!(geo.cards_top, geo.head_bottom + MARGIN_SAFE_Y);
        assert!(geo.cards_top > READER_HEADER_H);
        assert!((geo.rect.bottom() - (viewport_h - READER_BOTTOM_BAR_H)).abs() < 0.01);
        // 面板右缘绝不进入右侧 16px 原生滚动条槽区间 [pane_w - 16, pane_w]。
        assert!(
            geo.rect.right() <= scrollbar_slot_left + 0.01,
            "pane={pane_w} panel 侵入滚动条槽: {:?}",
            geo.rect
        );
        assert!((geo.rect.right() - scrollbar_slot_left).abs() < 0.01, "面板右缘贴齐滚动条槽左缘");
        assert!(geo.rect.x >= 0.0 && geo.rect.x + geo.rect.w <= pane_w + 0.01);
        // 卡片左缘仍与 margin_card_left 同源（含面板左内边距），左缘在面板内部。
        let card_left_local = margin_card_left(0.0, pane_w);
        assert!((geo.rect.x + MARGIN_PANEL_PAD_L - card_left_local).abs() < 0.01);
        assert!((margin_card_left(460.0, pane_w) - 460.0 - card_left_local).abs() < 0.01);
        assert!(geo.rect.x <= card_left_local && card_left_local + MARGIN_NOTE_W <= geo.rect.right() + 0.01);
        assert!((card_left_local + MARGIN_NOTE_W - geo.rect.right()).abs() < 0.01);
        // 顶条左右内边距均落在面板内部（不越出到滚动条槽）。
        assert!(MARGIN_PANEL_PAD_L > 0.0 && MARGIN_PANEL_PAD_R > 0.0);
        assert!(MARGIN_PANEL_PAD_L + MARGIN_PANEL_PAD_R < geo.rect.w);
        assert!(geo.rect.right() - MARGIN_PANEL_PAD_R > geo.rect.x + MARGIN_PANEL_PAD_L);

        let bottom = geo.rect.bottom() - MARGIN_SAFE_Y;
        // 正文锚点落在面板顶条区域时，卡片夹到顶条下方：顶端无异常空白且绝不压住顶条。
        let top_anchor = [MarginCard {
            index: 0,
            anchor: READER_HEADER_H + 4.0,
            height: 80.0,
        }];
        let placed = layout_margin_cards(&top_anchor, None, geo.cards_top, bottom, 10.0);
        assert_eq!(placed[0].1, geo.cards_top);
        assert!(placed[0].1 >= geo.head_bottom);
        // 锚点在视口内较下方时保留「跟随正文锚点」语义，但永远从面板顶条之下起始。
        let lower_anchor = geo.cards_top + 120.0;
        let lower = [MarginCard {
            index: 1,
            anchor: lower_anchor,
            height: 80.0,
        }];
        let placed_lower = layout_margin_cards(&lower, None, geo.cards_top, bottom, 10.0);
        assert!((placed_lower[0].1 - (lower_anchor - 4.0)).abs() < 0.01);
        assert!(placed_lower[0].1 >= geo.head_bottom);
    }
    // 宽窗/窄窗阈值：窄窗不分配宽屏面板（由抽屉/行侧标记承接）。
    assert!(margin_notes_fit(1168.0, 740.0, 28.0));
    assert!(!margin_notes_fit(900.0, 740.0, 28.0));
}
