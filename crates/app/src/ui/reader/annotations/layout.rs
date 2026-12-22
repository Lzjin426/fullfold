//! Quiet 风格随文边注的几何、防重叠纵向推挤与窄窗右侧抽屉（纯函数，便于单测）。
//!
//! 宽屏面板只在阅读顶栏底线以下的内容区展开，无边框、无分割线、透明融入画布；面板本体止于
//! 右侧 16px 原生滚动条槽之前，滚动条槽完全留在面板外、不被遮挡或拦截。空间足够时
//! 边注贴在右侧留白并保持正文列宽不变；放不下时默认收拢为行侧标记，按需从右侧
//! 滑出抽屉，绝不把标注堆到正文底部。

use super::*;

/// 单张边注卡宽度（对齐参考 03 右侧留白边注尺度）。
pub(crate) const MARGIN_NOTE_W: f32 = 264.0;
/// 右侧标注面板顶条高度（宽屏随文边注面板与窄窗抽屉共用）。
pub(crate) const PANEL_HEAD_H: f32 = 44.0;
/// 宽屏标注面板左侧内边距：面板左缘与浮动卡片之间留出呼吸间距。
pub(crate) const MARGIN_PANEL_PAD_L: f32 = 12.0;
/// 宽屏标注面板顶条右侧内边距（保持在面板内部，不越出到滚动条槽）。
pub(crate) const MARGIN_PANEL_PAD_R: f32 = 12.0;
/// 宽屏标注面板总宽 = 左内边距 + 卡片宽；右侧 16px 滚动条槽留在面板外。
pub(crate) const MARGIN_PANEL_W: f32 = MARGIN_PANEL_PAD_L + MARGIN_NOTE_W;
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

/// 窄窗右侧抽屉宽度上限 / 下限（逻辑 px）。
pub(crate) const DRAWER_MIN_W: f32 = 260.0;
pub(crate) const DRAWER_MAX_W: f32 = 352.0;
/// 抽屉与阅读面板右缘的呼吸距离（左侧轻遮罩仍可见）。
pub(crate) const DRAWER_PANE_INSET: f32 = 16.0;
/// 抽屉滑入时长（ms），与既有浮层动效同一节奏。
pub(crate) const DRAWER_SLIDE_MS: f32 = 180.0;

/// 窄窗右侧抽屉宽度：按面板宽约 58% 取档，夹在 260–352 并给轻遮罩留出边缘。
pub(crate) fn annotation_drawer_width(pane_w: f32) -> f32 {
    if !pane_w.is_finite() {
        return DRAWER_MIN_W;
    }
    let pane = pane_w.max(0.0);
    let fit = (pane - DRAWER_PANE_INSET).max(220.0);
    (pane * 0.58)
        .clamp(DRAWER_MIN_W, DRAWER_MAX_W)
        .min(fit)
        .min(pane.max(160.0))
}

/// 抽屉滑入位移：progress=0 完全藏在右缘外，progress=1 落位。
pub(crate) fn annotation_drawer_slide_offset(width: f32, progress: f32) -> f32 {
    (1.0 - progress.clamp(0.0, 1.0)) * width.max(0.0)
}

/// 抽屉轻遮罩强度：暗色略深、浅色更轻。
pub(crate) fn annotation_drawer_scrim_alpha(is_dark: bool) -> f32 {
    if is_dark { 0.34 } else { 0.18 }
}

/// 随文边注卡片层是否应绘制：查找条或排版弹层打开时暂时让位，
/// 正文仍保留边注区留白，避免开关浮层造成正文重排跳动。
pub(crate) fn margin_layer_should_render(
    margin_visible: bool,
    find_open: bool,
    typography_open: bool,
) -> bool {
    margin_visible && !find_open && !typography_open
}

/// 窄窗右侧抽屉是否打开：只有纯净阅读放不下随文边注时，用右侧滑出抽屉承接，
/// 绝不退回独立右栏或堆到正文底部；网页快照由快照页内同画布随文边注层 / 窄窗浮层承载。
pub(crate) fn annotation_drawer_needed(
    annotations_open: bool,
    is_article: bool,
    snapshot_mode: bool,
    margin_visible: bool,
) -> bool {
    annotations_open && is_article && !snapshot_mode && !margin_visible
}

/// 窄窗收拢态的行侧标记是否显示：标注面板关闭且放不下边注时出现，
/// 点击或按顶栏入口后展开右侧标注抽屉。
pub(crate) fn annotation_fold_marks_visible(
    annotations_open: bool,
    fits: bool,
    has_highlights: bool,
) -> bool {
    has_highlights && !annotations_open && !fits
}

/// 边注卡在窗口里的左缘。
pub(crate) fn margin_card_left(pane_left: f32, pane_w: f32) -> f32 {
    pane_left + (pane_w - SCROLLBAR_GUTTER - MARGIN_NOTE_W).max(0.0)
}

/// 宽屏右侧标注面板几何（相对阅读面板左上角）：顶边严格在顶栏底线以下，底边到归类栏上缘。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarginPanelGeometry {
    pub rect: crate::overlay_pos::Rect,
    /// 面板顶条底边（相对阅读面板顶）。
    pub head_bottom: f32,
    /// 边注卡区可用顶边（面板顶条下方留安全线，绝不与顶条重叠）。
    pub cards_top: f32,
}

pub(crate) fn margin_panel_geometry(pane_w: f32, viewport_h: f32) -> MarginPanelGeometry {
    let top = crate::ui::reader_pane::header_layout::READER_HEADER_H;
    let bottom = (viewport_h - crate::ui::reader_pane::READER_BOTTOM_BAR_H).max(top);
    // 面板右缘止于原生滚动条槽左侧：16px 滚动条槽保持透明且不被面板拦截。
    let right = (pane_w - SCROLLBAR_GUTTER).max(0.0);
    let width = MARGIN_PANEL_W.min(right);
    let left = (right - width).max(0.0);
    MarginPanelGeometry {
        rect: crate::overlay_pos::Rect::new(left, top, width, (bottom - top).max(0.0)),
        head_bottom: top + PANEL_HEAD_H,
        cards_top: top + PANEL_HEAD_H + MARGIN_SAFE_Y,
    }
}

/// 窄窗行侧折叠标记左缘：按真实阅读面板宽夹紧，标记（约 20px）不越过 pane 右缘。
pub(crate) fn fold_mark_left(pane_left: f32, pane_w: f32) -> f32 {
    pane_left + (pane_w - 28.0).max(0.0)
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
/// 组成：上内边距 12 + 引文至多两行 37 + 段距 7 + 输入壳 28
/// + 段距 6 + 按钮行 24 + 下内边距 12 + 外框描边 2 ≈ 128，向上取整到 134 作为
/// 布局避让估算，保证下方卡片既不被遮压，也不会无谓留白。
pub(crate) const CARD_EDITOR_H: f32 = 134.0;

/// 批注正文最大可视高度（对齐主稿 `max-height:145px; overflow:auto`），超出改内部滚动。
pub(crate) const NOTE_BODY_MAX_H: f32 = 145.0;
/// 卡片底部常显操作行高度（8 色点 + 复制 / 定位 / 编辑 / 删除）。
pub(crate) const CARD_ACTION_ROW_H: f32 = 24.0;
const QUOTE_LINE_H: f32 = 18.6;
const NOTE_LINE_H: f32 = 21.45;

fn weighted_lines(text: &str, cols_per_line: f32) -> f32 {
    let lines: f32 = text
        .lines()
        .map(|line| {
            let cols: usize = line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            ((cols.max(1) as f32) / cols_per_line).ceil()
        })
        .sum();
    lines.max(1.0)
}

/// 估算卡片高度：引文完整换行不截断；批注按加权行数估算且正文封顶 `NOTE_BODY_MAX_H`
/// （超出内部滚动）；底部常显操作行固定 24px + 8px 上间距；编辑态按紧凑编辑卡高度计。
pub(crate) fn estimate_card_height(note: &str, quote: &str, editing: bool) -> f32 {
    // 编辑态不渲染批注正文块与操作行，高度与批注文本长短无关。
    if editing {
        return CARD_EDITOR_H;
    }
    let quote_lines = weighted_lines(quote, 38.0);
    // 12px 上下内边距 + 2px 边框 + 引文行 + 批注块 + 常显操作行。
    let mut height = 26.0 + quote_lines * QUOTE_LINE_H;
    if !note.trim().is_empty() {
        let note_h = (weighted_lines(note, 36.0) * NOTE_LINE_H).min(NOTE_BODY_MAX_H);
        height += 8.0 + note_h;
    }
    height += 8.0 + CARD_ACTION_ROW_H;
    height.max(46.0)
}

/// 仅网页快照的未锚定卡片：比常规卡多一行「仅网页快照」标记。
pub(crate) fn estimate_unanchored_height(note: &str, editing: bool) -> f32 {
    let base = estimate_card_height(note, "", editing);
    if editing { base } else { base + 22.0 }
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

/// 收拢态手边轻预览宽度（与卡片内左右 10px 内边距同源）。
pub(crate) const PEEK_W: f32 = 276.0;
/// 收拢态手边输入卡宽度。
pub(crate) const HAND_EDITOR_W: f32 = 300.0;
/// 手边编辑卡输入框高度。
pub(crate) const HAND_EDITOR_TEXTAREA_H: f32 = 72.0;
const PEEK_PAD: f32 = 10.0;
const PEEK_QUOTE_LINE_H: f32 = 16.0;
const PEEK_NOTE_LINE_H: f32 = 18.75;
const PEEK_GAP: f32 = 6.0;
const PEEK_ACTION_H: f32 = 24.0;
const EDITOR_GAP: f32 = 7.0;

/// 收拢态轻预览按实际批注内容与宽度估算高度；正文超出 `NOTE_BODY_MAX_H` 时内部限高滚动。
pub(crate) fn peek_card_height(note: &str) -> f32 {
    let note_lines = if note.trim().is_empty() {
        1.0
    } else {
        weighted_lines(note, 40.0)
    };
    let note_h = (note_lines * PEEK_NOTE_LINE_H).min(NOTE_BODY_MAX_H);
    2.0 * PEEK_PAD + PEEK_QUOTE_LINE_H + PEEK_GAP + note_h
}

/// 手边编辑卡按真实结构高度累加（上下内边距 + 单行引文 + 输入框 + 按钮行 + 间距）。
pub(crate) fn hand_editor_card_height() -> f32 {
    2.0 * PEEK_PAD + PEEK_QUOTE_LINE_H + 2.0 * EDITOR_GAP + HAND_EDITOR_TEXTAREA_H + PEEK_ACTION_H
}

/// 批注浮层定位结果：保留真实尺寸与可用区域限高，供渲染与单测共用。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AnnotationFloaterLayout {
    pub placed: crate::overlay_pos::Placed,
    pub width: f32,
    pub height: f32,
}

/// 手边轻预览：锚定高亮真实行框，按实际批注估算高度翻面并夹进阅读区可用矩形。
pub(crate) fn layout_annotation_peek(
    anchor: crate::overlay_pos::Rect,
    note: &str,
    view: crate::overlay_pos::Rect,
) -> AnnotationFloaterLayout {
    let height = peek_card_height(note);
    let width = PEEK_W.min(view.inset(crate::overlay_pos::SAFE_MARGIN).w);
    let placed = crate::overlay_pos::place(
        anchor,
        (width, height),
        view,
        crate::overlay_pos::Side::Bottom,
    );
    AnnotationFloaterLayout {
        placed,
        width,
        height,
    }
}

/// 手边编辑卡：锚定高亮真实行框，按真实结构高度翻面并夹进阅读区可用矩形。
pub(crate) fn layout_annotation_editor(
    anchor: crate::overlay_pos::Rect,
    view: crate::overlay_pos::Rect,
) -> AnnotationFloaterLayout {
    let height = hand_editor_card_height();
    let width = HAND_EDITOR_W.min(view.inset(crate::overlay_pos::SAFE_MARGIN).w);
    let placed = crate::overlay_pos::place(
        anchor,
        (width, height),
        view,
        crate::overlay_pos::Side::Bottom,
    );
    AnnotationFloaterLayout {
        placed,
        width,
        height,
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui_reader_margin_layout_tests.rs"]
mod tests;
