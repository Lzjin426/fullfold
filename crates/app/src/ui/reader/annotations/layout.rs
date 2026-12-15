//! 旁浮边注的几何与防重叠纵向推挤（纯函数，便于单测）。
//!
//! 静默克制：边注与正文共用画布底色，不加竖分隔线；宽屏把正文列整体左移，
//! 同时保持 `content_w` 不变，换行位置与图片版位零跳动。

use super::*;

/// 单张边注卡宽度（比旧抽屉 276 更轻盈）。
pub(crate) const MARGIN_NOTE_W: f32 = 236.0;
/// 正文右缘与卡片左缘的呼吸间距。
pub(crate) const MARGIN_GAP: f32 = 24.0;
/// 预留给 TextView 贴右缘原生滚动条，绝不遮挡拖动。
pub(crate) const SCROLLBAR_GUTTER: f32 = 16.0;
/// 目录刻度条贴左缘（10 + 28），正文最多左移到这里。
pub(crate) const LEFT_TOC_SAFE: f32 = 48.0;
/// 卡片间距。
pub(crate) const MARGIN_CARD_GAP: f32 = 10.0;
/// 卡片距阅读区上下安全线。
pub(crate) const MARGIN_SAFE_Y: f32 = 8.0;
/// 正文右缘与卡片之间需要的总预留。
pub(crate) const MARGIN_RESERVE: f32 = MARGIN_GAP + MARGIN_NOTE_W + SCROLLBAR_GUTTER;

/// 边注卡在窗口里的左缘。
pub(crate) fn margin_card_left(pane_left: f32, pane_w: f32) -> f32 {
    pane_left + (pane_w - SCROLLBAR_GUTTER - MARGIN_NOTE_W).max(0.0)
}

/// 当前面板宽度下是否放得下边注：对称居中放得下，或正文可左移仍保持版宽。
pub(crate) fn margin_notes_fit(pane_w: f32, max_w: f32, side_pad: f32) -> bool {
    let symmetric = pane_w + 0.01 >= max_w + 2.0 * MARGIN_RESERVE - 2.0 * side_pad;
    let content_w = (max_w.min(pane_w) - 2.0 * side_pad).max(0.0);
    let elastic = pane_w + 0.01 >= content_w + MARGIN_RESERVE + LEFT_TOC_SAFE;
    symmetric || elastic
}

/// 正文列左右内边距：边注可见时保持 `content_w` 不变，仅把右侧留白换成边注区。
///
/// 与 `reader_column_pads` 完全同源；边注不可见时逐像素等价，既有排版单测不变。
pub(crate) fn reader_column_pads_with_margin(
    pane_w: f32,
    max_w: f32,
    side_pad: f32,
    margin_visible: bool,
) -> (f32, f32) {
    let symmetric = reader_column_pads(pane_w, max_w, side_pad);
    if !margin_visible || !margin_notes_fit(pane_w, max_w, side_pad) {
        return symmetric;
    }
    let needs_shift = pane_w + 0.01 < max_w + 2.0 * MARGIN_RESERVE - 2.0 * side_pad;
    if !needs_shift {
        return symmetric;
    }
    let content_w = (max_w.min(pane_w) - 2.0 * side_pad).max(0.0);
    let left = (pane_w - content_w - MARGIN_RESERVE).max(LEFT_TOC_SAFE);
    (left, MARGIN_RESERVE)
}

/// 一张待排布的边注卡：锚点来自正文首行矩形，高度为估算值。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarginCard {
    /// 在渲染列表中的原始下标。
    pub index: usize,
    /// 期望顶部（正文锚点附近，窗口坐标）。
    pub anchor: f32,
    /// 估算卡片高度。
    pub height: f32,
}

/// 编辑态卡片的真实紧凑高度（自然贴合内容，不留底部大空白）。
///
/// 组成：上内边距 9 + 引文行 20 + 段距 4 + 输入壳 60（Textarea 58 + 上下描边）
/// + 段距 4 + 按钮行 24 + 下内边距 10 + 外框描边 2 ≈ 133，向上取整到 134 作为
/// 布局避让估算，保证下方卡片既不被遮压，也不会无谓留白。
pub(crate) const CARD_EDITOR_H: f32 = 134.0;

/// 估算卡片高度：引文固定一行，批注最多四行；编辑态按紧凑编辑卡高度计。
pub(crate) fn estimate_card_height(note: &str, quote: &str, editing: bool) -> f32 {
    // 编辑态不渲染批注正文块，高度与批注文本长短无关。
    if editing {
        return CARD_EDITOR_H;
    }
    let note_chars = note.chars().count();
    let note_lines = if note.trim().is_empty() {
        0.0
    } else {
        ((note_chars as f32) / 16.0).ceil().clamp(1.0, 4.0)
    };
    // 9px 上下内边距 + 引文行 + 批注行。
    let mut height = 18.0 + 20.0 + note_lines * 19.0;
    if !note.trim().is_empty() {
        height += 4.0;
    }
    let _ = quote;
    height.max(46.0)
}

/// 防重叠纵向推挤。
///
/// 激活卡拥有最高优先级：先钉在它对应的正文行，上方卡片向上让、下方卡片
/// 向下让；没有激活卡时按锚点自上而下顺排。返回与输入同序的 `(index, y)`。
pub(crate) fn layout_margin_cards(
    cards: &[MarginCard],
    active: Option<usize>,
    view_top: f32,
    view_bottom: f32,
    gap: f32,
) -> Vec<(usize, f32)> {
    if cards.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..cards.len()).collect();
    order.sort_by(|a, b| {
        cards[*a]
            .anchor
            .partial_cmp(&cards[*b].anchor)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| cards[*a].index.cmp(&cards[*b].index))
    });
    let usable_bottom = view_bottom.max(view_top + 1.0);
    let active_order = active.and_then(|active_index| {
        order
            .iter()
            .position(|ix| cards[*ix].index == active_index)
    });
    let mut placed: Vec<Option<f32>> = vec![None; cards.len()];

    let place = |card: &MarginCard, desired: f32| -> f32 {
        desired
            .max(view_top)
            .min((usable_bottom - card.height).max(view_top))
    };

    match active_order {
        Some(active_pos) => {
            let active_card = cards[order[active_pos]];
            let active_y = place(&active_card, active_card.anchor - 4.0);
            placed[order[active_pos]] = Some(active_y);

            // 上方：从激活卡往上倒排，后放的卡片保持在先放卡片之上。
            let mut ceiling = active_y - gap;
            for order_pos in (0..active_pos).rev() {
                let card = cards[order[order_pos]];
                let desired = card.anchor - 4.0;
                let y = place(&card, desired.min(ceiling - card.height)).max(view_top);
                placed[order[order_pos]] = Some(y);
                ceiling = y - gap;
            }

            // 下方：承接激活卡底部，锚点更靠下的卡片绝不回头覆盖已放卡片。
            let mut floor = active_y + active_card.height + gap;
            for order_pos in (active_pos + 1)..order.len() {
                let card = cards[order[order_pos]];
                let desired = card.anchor - 4.0;
                let mut y = desired.max(floor);
                if y + card.height > usable_bottom {
                    y = (usable_bottom - card.height).max(view_top);
                }
                placed[order[order_pos]] = Some(y);
                floor = (y + card.height + gap).max(floor);
            }
        }
        None => {
            let mut floor = view_top;
            for ix in &order {
                let card = cards[*ix];
                let desired = card.anchor - 4.0;
                let mut y = desired.max(floor);
                if y + card.height > usable_bottom {
                    y = (usable_bottom - card.height).max(view_top);
                }
                placed[*ix] = Some(y);
                floor = (y + card.height + gap).max(floor);
            }
        }
    }

    placed
        .into_iter()
        .enumerate()
        .map(|(ix, y)| (cards[ix].index, y.unwrap_or(view_top)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn margin_fits_symmetric_and_elastic_but_never_breaks_column() {
        // medium 版宽 740、常规侧距 28：1236 起完全居中；1008 起弹性左移。
        assert!(margin_notes_fit(1236.0, 740.0, 28.0));
        assert!(margin_notes_fit(1008.0, 740.0, 28.0));
        assert!(!margin_notes_fit(1007.0, 740.0, 28.0));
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
        assert!(editing > one + 40.0);
        assert!(editing < 168.0);
        // 编辑态高度不受批注文本长短影响。
        assert_eq!(
            estimate_card_height(&"字".repeat(100), "引文", true),
            editing
        );
        let long = estimate_card_height(&"字".repeat(100), "引文", false);
        assert!(long > one);
    }
}
