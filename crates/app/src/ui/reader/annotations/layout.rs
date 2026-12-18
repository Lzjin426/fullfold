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

/// 锚定边注区与底部「仅网页快照」未锚定区的统一可用高度预算（布局与渲染共用同一真相源）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarginBudgets {
    /// 锚定边注区底边（窗口坐标）。
    pub anchored_bottom: f32,
    /// 锚定区单卡最大高度（非编辑态超长卡在此高度内提供内部滚动）。
    pub anchored_max_card_h: f32,
    /// 未锚定区顶边（窗口坐标，与 `anchored_bottom` 至少间隔 `gap`）。
    pub unanchored_top: f32,
    /// 未锚定区单卡最大高度。
    pub unanchored_max_card_h: f32,
}

/// 计算锚定与未锚定区互不重叠的可用高度预算。
pub(crate) fn compute_margin_budgets(
    view_top: f32,
    view_bottom: f32,
    has_anchored: bool,
    unanchored_raw_h: f32,
    gap: f32,
) -> MarginBudgets {
    let total_h = (view_bottom - view_top).max(0.0);
    if unanchored_raw_h <= 0.0 {
        return MarginBudgets {
            anchored_bottom: view_bottom,
            anchored_max_card_h: total_h.max(46.0),
            unanchored_top: view_bottom,
            unanchored_max_card_h: 0.0,
        };
    }
    if !has_anchored {
        let used = unanchored_raw_h.min(total_h);
        return MarginBudgets {
            anchored_bottom: view_top,
            anchored_max_card_h: 0.0,
            unanchored_top: (view_bottom - used).max(view_top),
            unanchored_max_card_h: (used - 24.0).max(46.0),
        };
    }
    let eff_gap = gap.max(0.0).min(total_h);
    let min_anchored = (total_h * 0.45).min(160.0).min((total_h - eff_gap) * 0.5).max(0.0);
    let max_unanchored = (total_h - min_anchored - eff_gap).max(0.0);
    let unanchored_h = unanchored_raw_h.min(max_unanchored);
    let unanchored_top = (view_bottom - unanchored_h).max(view_top + min_anchored + eff_gap).min(view_bottom);
    let anchored_bottom = (unanchored_top - eff_gap).max(view_top);
    MarginBudgets {
        anchored_bottom,
        anchored_max_card_h: (anchored_bottom - view_top).max(46.0),
        unanchored_top,
        unanchored_max_card_h: (unanchored_h - 24.0).max(46.0),
    }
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

/// 估算卡片高度：引文固定一行，批注按完整 CJK 加权行数估算（不截断上限，避免超长多卡 `.min_h` 撑开后重叠）；编辑态按紧凑编辑卡高度计。
pub(crate) fn estimate_card_height(note: &str, quote: &str, editing: bool) -> f32 {
    // 编辑态不渲染批注正文块，高度与批注文本长短无关。
    if editing {
        return CARD_EDITOR_H;
    }
    let note_lines = if note.trim().is_empty() {
        0.0
    } else {
        let lines: f32 = note
            .lines()
            .map(|line| {
                let cols: usize = line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
                ((cols.max(1)) as f32 / 22.0).ceil()
            })
            .sum();
        lines.max(1.0)
    };
    // 9px 上下内边距 + 2px 边框 + 引文行 + 批注行（略留余量防止 `.min_h` 超过估算导致多卡重叠）。
    let mut height = 20.0 + 20.0 + note_lines * 19.5;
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

            // 上方：严格保持在 ceiling 之上，绝不因 view_top 夹取压回激活卡重叠。
            let mut ceiling = active_y - gap;
            for order_pos in (0..active_pos).rev() {
                let card = cards[order[order_pos]];
                let desired = (card.anchor - 4.0).max(view_top);
                let y = desired.min(ceiling - card.height);
                placed[order[order_pos]] = Some(y);
                ceiling = y - gap;
            }

            // 下方：严格承接 floor 之下，绝不因底部夹取压回激活卡重叠。
            let mut floor = active_y + active_card.height + gap;
            for order_pos in (active_pos + 1)..order.len() {
                let card = cards[order[order_pos]];
                let y = (card.anchor - 4.0).max(floor);
                placed[order[order_pos]] = Some(y);
                floor = y + card.height + gap;
            }
        }
        None => {
            // 第一遍：自上而下按锚点顺排，严格保证相邻卡片间距 >= gap。
            let n = order.len();
            let mut ys = vec![0.0_f32; n];
            let mut floor = view_top;
            for (pos, &ix) in order.iter().enumerate() {
                let card = cards[ix];
                let y = (card.anchor - 4.0).max(floor);
                ys[pos] = y;
                floor = y + card.height + gap;
            }
            // 第二遍：若底部溢出且上方有余量，整体向前回拉利用余量；仍超出则允许向下溢出，绝不压回重叠。
            let last_h = cards[order[n - 1]].height;
            if ys[n - 1] + last_h > usable_bottom {
                ys[n - 1] = (usable_bottom - last_h).min(ys[n - 1]);
                for pos in (0..(n - 1)).rev() {
                    let h = cards[order[pos]].height;
                    ys[pos] = ys[pos].min(ys[pos + 1] - gap - h);
                }
                if ys[0] < view_top {
                    let shift = view_top - ys[0];
                    for y in &mut ys {
                        *y += shift;
                    }
                }
            }
            for (pos, &ix) in order.iter().enumerate() {
                placed[ix] = Some(ys[pos]);
            }
        }
    }

    placed
        .into_iter()
        .enumerate()
        .map(|(ix, y)| (cards[ix].index, y.unwrap_or(view_top)))
        .collect()
}

/// 边注滚动容器的完整布局计划（非负局部坐标 + 真实占位高度 + 可滚范围 + 激活卡滚入视野目标）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MarginScrollPlan {
    /// 与输入 `cards` 同序的 `(index, y_local)`，严格满足 `y_local >= 0.0`。
    pub items: Vec<(usize, f32)>,
    /// 容器内真实占位内容高度（至少 `viewport_h`，且 `>=` 末卡底边）。
    pub content_height: f32,
    /// 最大可滚距离 `(content_height - viewport_h).max(0.0)`。
    pub max_scroll: f32,
    /// 当 `active` 落在当前视口外时，给出将其滚入视野的新 `scroll_y`（已夹紧到 `[0.0, max_scroll]`）。
    pub target_scroll: Option<f32>,
}

/// 将 `layout_margin_cards` 的窗口坐标归一化为滚动容器内的非负坐标，
/// 若激活卡把上方卡片推至 `view_top` 之上（负 `y`），整体下移使所有卡片均可通过向上滚动到达。
pub(crate) fn build_margin_scroll_plan(
    cards: &[MarginCard],
    active: Option<usize>,
    view_top: f32,
    view_bottom: f32,
    gap: f32,
    current_scroll: f32,
) -> MarginScrollPlan {
    let viewport_h = (view_bottom - view_top).max(0.0);
    if cards.is_empty() {
        return MarginScrollPlan {
            items: Vec::new(),
            content_height: viewport_h,
            max_scroll: 0.0,
            target_scroll: (current_scroll > 0.5).then_some(0.0),
        };
    }
    let raw = layout_margin_cards(cards, active, view_top, view_bottom, gap);
    let min_local = raw
        .iter()
        .map(|(_, y)| *y - view_top)
        .fold(0.0_f32, f32::min);
    let shift = if min_local < 0.0 { -min_local } else { 0.0 };
    let items: Vec<(usize, f32)> = raw
        .into_iter()
        .map(|(ix, y)| (ix, (y - view_top + shift).max(0.0)))
        .collect();
    let max_bottom = items
        .iter()
        .map(|(ix, y)| {
            let h = cards.iter().find(|c| c.index == *ix).map(|c| c.height).unwrap_or(0.0);
            *y + h
        })
        .fold(0.0_f32, f32::max);
    let content_height = max_bottom.max(viewport_h);
    let max_scroll = (content_height - viewport_h).max(0.0);
    let cur = current_scroll.clamp(0.0, max_scroll);
    let mut target_scroll = ((cur - current_scroll).abs() > 0.5).then_some(cur);
    if let Some(act_ix) = active
        && let Some((_, act_y)) = items.iter().find(|(ix, _)| *ix == act_ix)
        && let Some(act_card) = cards.iter().find(|c| c.index == act_ix)
    {
        let desired = if *act_y < cur {
            *act_y
        } else if *act_y + act_card.height > cur + viewport_h {
            (*act_y + act_card.height - viewport_h).min(*act_y)
        } else {
            cur
        }
        .clamp(0.0, max_scroll);
        if (desired - cur).abs() > 0.5 || target_scroll.is_some() {
            target_scroll = Some(desired);
        }
    }
    MarginScrollPlan {
        items,
        content_height,
        max_scroll,
        target_scroll,
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui_reader_margin_layout_tests.rs"]
mod tests;
