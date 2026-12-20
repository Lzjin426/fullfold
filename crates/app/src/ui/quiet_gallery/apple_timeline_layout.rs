//! iCloud 照片时间线虚拟布局纯模型（四模式 × 三种排列）。
//!
//! 布局一次性算出全部行高与前缀坐标并缓存；界面只用虚拟列表渲染视口附近行，
//! 自动补图 / 预取 / 滚动锚点也读同一份几何，避免“整段带区当可见”。

use std::rc::Rc;

use fullfold_core::quiet_gallery::QuietImage;
use gpui_kit::{Pixels, Size, px, size};

use crate::MASONRY_BAND;
use crate::masonry::owner_band;

use super::model::*;

/// 时间线所有卡片的缩略图目标边长（与既有 Apple 缩略图缓存键一致）。
pub(crate) const APPLE_CARD_THUMB_PX: u32 = 512;
pub(crate) const APPLE_TOP_PAD: f32 = 4.0;
pub(crate) const APPLE_DAY_HEADER_H: f32 = 32.0;
pub(crate) const APPLE_COVER_GAP: f32 = 14.0;
pub(crate) const APPLE_PREFETCH_MAX_CARDS: usize = 48;
pub(crate) const APPLE_PREFETCH_MAX_H: f32 = 900.0;
const BAND_EPS: f32 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppleCardRect {
    pub(crate) flat_ix: usize,
    pub(crate) x: f32,
    /// 普通行相对行顶；瀑布流分带为组内局部 y（跨带卡片可为上一带起点）。
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppleCoverRect {
    pub(crate) group_ix: usize,
    pub(crate) flat_ix: usize,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AppleRowKind {
    Spacer,
    DayHeader {
        group_ix: usize,
    },
    Covers {
        cards: Vec<AppleCoverRect>,
    },
    Cards {
        cards: Vec<AppleCardRect>,
    },
    MasonryBand {
        cards: Vec<AppleCardRect>,
        local_band: usize,
        band_row_start: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppleVirtualRow {
    pub(crate) h: f32,
    pub(crate) top: f32,
    pub(crate) kind: AppleRowKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppleCardSlot {
    pub(crate) row_ix: usize,
    pub(crate) y: f32,
    pub(crate) h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppleVisibleHit {
    pub(crate) flat_ix: usize,
    pub(crate) px: u32,
    pub(crate) y: f32,
    pub(crate) h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppleScrollAnchor {
    pub(crate) flat_ix: usize,
    /// 卡片顶边相对视口顶部的偏移（长图被截断时为负）。
    pub(crate) offset_in_viewport: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppleLayoutParams {
    pub(crate) mode: AppleDateMode,
    pub(crate) layout_mode: AppleLayoutMode,
    pub(crate) content_w: f32,
    pub(crate) avail_w: f32,
    pub(crate) target_h: f32,
    pub(crate) tile_scale: f32,
    pub(crate) gap: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleTimelineLayoutKey {
    pub(crate) groups_revision: u64,
    pub(crate) mode: u8,
    pub(crate) layout_mode: u8,
    pub(crate) content_w_bits: u32,
    pub(crate) avail_w_bits: u32,
    pub(crate) target_h_bits: u32,
    pub(crate) tile_scale_bits: u32,
    pub(crate) gap_bits: u32,
}

impl AppleLayoutParams {
    pub(crate) fn key(&self, groups_revision: u64) -> AppleTimelineLayoutKey {
        AppleTimelineLayoutKey {
            groups_revision,
            mode: self.mode.index(),
            layout_mode: match self.layout_mode {
                AppleLayoutMode::Justified => 0,
                AppleLayoutMode::Masonry => 1,
                AppleLayoutMode::Square => 2,
            },
            content_w_bits: self.content_w.to_bits(),
            avail_w_bits: self.avail_w.to_bits(),
            target_h_bits: self.target_h.to_bits(),
            tile_scale_bits: self.tile_scale.to_bits(),
            gap_bits: self.gap.to_bits(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AppleTimelineLayout {
    pub(crate) rows: Vec<AppleVirtualRow>,
    pub(crate) sizes: Rc<Vec<Size<Pixels>>>,
    pub(crate) total_h: f32,
    pub(crate) content_w: f32,
    pub(crate) card_slots: Vec<Option<AppleCardSlot>>,
    pub(crate) card_count: usize,
    pub(crate) mode: AppleDateMode,
    pub(crate) layout_mode: AppleLayoutMode,
    pub(crate) avail_w: f32,
}

fn apple_grid_cols(avail_w: f32, tile_scale: f32, gap: f32) -> usize {
    ((avail_w + gap) / (tile_scale.clamp(120.0, 280.0) + gap))
        .round()
        .clamp(2.0, 8.0) as usize
}

fn band_of(y: f32) -> usize {
    if !y.is_finite() || y <= 0.0 {
        0
    } else {
        (y / MASONRY_BAND).floor() as usize
    }
}

struct RowBuilder {
    rows: Vec<AppleVirtualRow>,
    y: f32,
}

impl RowBuilder {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            y: 0.0,
        }
    }

    fn push(&mut self, h: f32, kind: AppleRowKind) -> usize {
        let h = if h.is_finite() && h > 0.0 { h } else { 1.0 };
        let ix = self.rows.len();
        self.rows.push(AppleVirtualRow {
            h,
            top: self.y,
            kind,
        });
        self.y += h;
        ix
    }
}

fn push_justified_section(
    b: &mut RowBuilder,
    flat: &[QuietImage],
    indices: &[usize],
    p: &AppleLayoutParams,
) {
    let aspects: Vec<f32> = indices.iter().map(|&ix| flat[ix].aspect()).collect();
    for row in build_justified_rows(&aspects, p.avail_w, p.target_h, p.gap) {
        let mut cards = Vec::with_capacity(row.len());
        let mut x = 0.0_f32;
        let mut max_h = 1.0_f32;
        for (local_ix, w, h) in row {
            cards.push(AppleCardRect {
                flat_ix: indices[local_ix],
                x,
                y: 0.0,
                w,
                h,
            });
            x += w + p.gap;
            max_h = max_h.max(h);
        }
        b.push(max_h + p.gap, AppleRowKind::Cards { cards });
    }
}

fn push_square_section(b: &mut RowBuilder, flat_indices: &[usize], p: &AppleLayoutParams) {
    let cols = apple_grid_cols(p.avail_w, p.tile_scale, p.gap);
    let side = ((p.avail_w - p.gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(64.0);
    for chunk in flat_indices.chunks(cols) {
        let cards = chunk
            .iter()
            .enumerate()
            .map(|(c, &flat_ix)| AppleCardRect {
                flat_ix,
                x: c as f32 * (side + p.gap),
                y: 0.0,
                w: side,
                h: side,
            })
            .collect();
        b.push(side + p.gap, AppleRowKind::Cards { cards });
    }
}

fn push_masonry_section(
    b: &mut RowBuilder,
    flat: &[QuietImage],
    indices: &[usize],
    p: &AppleLayoutParams,
) {
    if indices.is_empty() {
        return;
    }
    let cols = apple_grid_cols(p.avail_w, p.tile_scale, p.gap);
    let col_w = ((p.avail_w - p.gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(64.0);
    let aspects: Vec<f32> = indices.iter().map(|&ix| flat[ix].aspect()).collect();
    let columns = build_masonry_columns(&aspects, cols, col_w, p.gap);
    let mut positions: Vec<AppleCardRect> = Vec::with_capacity(indices.len());
    let mut max_bottom = 0.0_f32;
    for (c, col) in columns.into_iter().enumerate() {
        let x = c as f32 * (col_w + p.gap);
        let mut y = 0.0_f32;
        for (local_ix, h) in col {
            positions.push(AppleCardRect {
                flat_ix: indices[local_ix],
                x,
                y,
                w: col_w,
                h,
            });
            y += h + p.gap;
            max_bottom = max_bottom.max(y - p.gap);
        }
    }
    if positions.is_empty() {
        return;
    }
    let content_h = max_bottom.max(1.0);
    let band_count = ((content_h / MASONRY_BAND).ceil() as usize).max(1);
    let mut buckets: Vec<Vec<AppleCardRect>> = vec![Vec::new(); band_count];
    for card in &positions {
        let first = band_of(card.y).min(band_count - 1);
        let bottom = card.y + card.h.max(BAND_EPS) - BAND_EPS;
        let last = band_of(bottom.max(card.y)).min(band_count - 1).max(first);
        for bucket in &mut buckets[first..=last] {
            bucket.push(*card);
        }
    }
    let band_row_start = b.rows.len();
    for (local_band, mut cards) in buckets.into_iter().enumerate() {
        // 绘制/加载按视觉顺序：上到下、左到右；同高按平铺序兜底。
        cards.sort_by(|a, c| {
            a.y.total_cmp(&c.y)
                .then(a.x.total_cmp(&c.x))
                .then(a.flat_ix.cmp(&c.flat_ix))
        });
        let band_h = (content_h - local_band as f32 * MASONRY_BAND)
            .min(MASONRY_BAND)
            .max(1.0);
        let is_last = local_band + 1 == band_count;
        let row_h = if is_last { band_h + p.gap } else { band_h };
        b.push(
            row_h,
            AppleRowKind::MasonryBand {
                cards,
                local_band,
                band_row_start,
            },
        );
    }
}

fn push_cards_section(
    b: &mut RowBuilder,
    flat: &[QuietImage],
    indices: &[usize],
    layout_mode: AppleLayoutMode,
    p: &AppleLayoutParams,
) {
    match layout_mode {
        AppleLayoutMode::Justified => push_justified_section(b, flat, indices, p),
        AppleLayoutMode::Masonry => push_masonry_section(b, flat, indices, p),
        AppleLayoutMode::Square => push_square_section(b, indices, p),
    }
}

/// 构建完整虚拟行模型（一次 O(N)，按布局键缓存）。
pub(crate) fn build_apple_timeline_layout(
    groups: &[AppleDateGroup],
    flat: &[QuietImage],
    p: &AppleLayoutParams,
) -> AppleTimelineLayout {
    let mut b = RowBuilder::new();
    b.push(APPLE_TOP_PAD, AppleRowKind::Spacer);
    match p.mode {
        AppleDateMode::Year | AppleDateMode::Month => {
            let cols = if p.avail_w < 540.0 { 2 } else { 3 };
            let gap = APPLE_COVER_GAP;
            let card_w = ((p.avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(120.0);
            let card_h = (card_w / 1.42).round();
            let items: Vec<(usize, usize)> = groups
                .iter()
                .enumerate()
                .filter_map(|(g_ix, g)| g.indices.first().map(|&first| (g_ix, first)))
                .collect();
            for chunk in items.chunks(cols) {
                let mut cards = Vec::with_capacity(chunk.len());
                for (col, &(group_ix, flat_ix)) in chunk.iter().enumerate() {
                    cards.push(AppleCoverRect {
                        group_ix,
                        flat_ix,
                        x: col as f32 * (card_w + gap),
                        y: 0.0,
                        w: card_w,
                        h: card_h,
                    });
                }
                b.push(card_h + gap, AppleRowKind::Covers { cards });
            }
        }
        AppleDateMode::Continuous => {
            let all: Vec<usize> = groups
                .iter()
                .flat_map(|g| g.indices.iter().copied())
                .collect();
            if !all.is_empty() {
                push_cards_section(&mut b, flat, &all, p.layout_mode, p);
            }
        }
        AppleDateMode::Day => {
            for (group_ix, group) in groups.iter().enumerate() {
                if group.indices.is_empty() {
                    continue;
                }
                b.push(APPLE_DAY_HEADER_H, AppleRowKind::DayHeader { group_ix });
                push_cards_section(&mut b, flat, &group.indices, p.layout_mode, p);
            }
        }
    }
    b.push(crate::BOTTOM_SAFE_H + 24.0, AppleRowKind::Spacer);
    let total_h = b.y;
    let content_w = if p.content_w.is_finite() && p.content_w > 0.0 {
        p.content_w
    } else {
        1.0
    };
    let mut card_slots: Vec<Option<AppleCardSlot>> = vec![None; flat.len()];
    let mut card_count = 0usize;
    for (row_ix, row) in b.rows.iter().enumerate() {
        match &row.kind {
            AppleRowKind::Cards { cards } => {
                for c in cards {
                    if c.flat_ix < card_slots.len() {
                        if card_slots[c.flat_ix].is_none() {
                            card_count += 1;
                        }
                        card_slots[c.flat_ix] = Some(AppleCardSlot {
                            row_ix,
                            y: row.top + c.y,
                            h: c.h,
                        });
                    }
                }
            }
            AppleRowKind::Covers { cards } => {
                for c in cards {
                    if c.flat_ix < card_slots.len() && card_slots[c.flat_ix].is_none() {
                        card_count += 1;
                        card_slots[c.flat_ix] = Some(AppleCardSlot {
                            row_ix,
                            y: row.top + c.y,
                            h: c.h,
                        });
                    }
                }
            }
            AppleRowKind::MasonryBand {
                cards, local_band, ..
            } => {
                for c in cards {
                    if c.flat_ix < card_slots.len() {
                        if card_slots[c.flat_ix].is_none() {
                            card_count += 1;
                        }
                        card_slots[c.flat_ix] = Some(AppleCardSlot {
                            row_ix,
                            y: row.top + c.y - *local_band as f32 * MASONRY_BAND,
                            h: c.h,
                        });
                    }
                }
            }
            AppleRowKind::Spacer | AppleRowKind::DayHeader { .. } => {}
        }
    }
    let sizes: Vec<Size<Pixels>> = b
        .rows
        .iter()
        .map(|r| size(px(content_w), px(r.h)))
        .collect();
    AppleTimelineLayout {
        rows: b.rows,
        sizes: Rc::new(sizes),
        total_h,
        content_w,
        card_slots,
        card_count,
        mode: p.mode,
        layout_mode: p.layout_mode,
        avail_w: p.avail_w,
    }
}

impl AppleTimelineLayout {
    fn first_row_ending_after(&self, y: f32) -> usize {
        let mut lo = 0usize;
        let mut hi = self.rows.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let row = &self.rows[mid];
            if row.top + row.h <= y {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn first_row_starting_at_or_after(&self, y: f32) -> usize {
        let mut lo = 0usize;
        let mut hi = self.rows.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.rows[mid].top < y {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn push_row_hits(
        &self,
        row: &AppleVirtualRow,
        owner_first_row: usize,
        top: f32,
        bottom: f32,
        out: &mut Vec<AppleVisibleHit>,
        cap: usize,
    ) {
        if out.len() >= cap {
            return;
        }
        match &row.kind {
            AppleRowKind::Spacer | AppleRowKind::DayHeader { .. } => {}
            AppleRowKind::Covers { cards } => {
                for c in cards {
                    if out.len() >= cap {
                        break;
                    }
                    let gy = row.top + c.y;
                    if gy < bottom && gy + c.h > top {
                        out.push(AppleVisibleHit {
                            flat_ix: c.flat_ix,
                            px: APPLE_CARD_THUMB_PX,
                            y: gy,
                            h: c.h,
                        });
                    }
                }
            }
            AppleRowKind::Cards { cards } => {
                for c in cards {
                    if out.len() >= cap {
                        break;
                    }
                    let gy = row.top + c.y;
                    if gy < bottom && gy + c.h > top {
                        out.push(AppleVisibleHit {
                            flat_ix: c.flat_ix,
                            px: APPLE_CARD_THUMB_PX,
                            y: gy,
                            h: c.h,
                        });
                    }
                }
            }
            AppleRowKind::MasonryBand {
                cards,
                local_band,
                band_row_start,
            } => {
                let first_band = if owner_first_row > *band_row_start {
                    owner_first_row - band_row_start
                } else {
                    0
                };
                for c in cards {
                    if out.len() >= cap {
                        break;
                    }
                    if owner_band(c.y, c.h, first_band) != Some(*local_band) {
                        continue;
                    }
                    let gy = row.top + c.y - *local_band as f32 * MASONRY_BAND;
                    if gy < bottom && gy + c.h > top {
                        out.push(AppleVisibleHit {
                            flat_ix: c.flat_ix,
                            px: APPLE_CARD_THUMB_PX,
                            y: gy,
                            h: c.h,
                        });
                    }
                }
            }
        }
    }

    /// 与视口矩形严格相交的卡片（按行 / 视觉顺序排列，不含预取与离屏项）。
    pub(crate) fn visible_hits(&self, scroll_top: f32, viewport_h: f32) -> Vec<AppleVisibleHit> {
        let mut out = Vec::new();
        if self.rows.is_empty()
            || viewport_h <= 0.0
            || !scroll_top.is_finite()
            || !viewport_h.is_finite()
        {
            return out;
        }
        let top = if scroll_top <= 0.0 { 0.0 } else { scroll_top };
        let bottom = top + viewport_h;
        let first_row = self.first_row_ending_after(top);
        for (row_ix, row) in self.rows.iter().enumerate().skip(first_row) {
            if row.top >= bottom {
                break;
            }
            self.push_row_hits(row, first_row, top, bottom, &mut out, usize::MAX);
            let _ = row_ix;
        }
        out
    }

    /// 视口外有限预取：仅向滚动方向多看一屏（封顶 900px / 48 张），不把整库入队。
    pub(crate) fn prefetch_hits(
        &self,
        scroll_top: f32,
        viewport_h: f32,
        dir: i8,
        max_cards: usize,
    ) -> Vec<AppleVisibleHit> {
        let cap = max_cards.min(APPLE_PREFETCH_MAX_CARDS);
        let mut out = Vec::new();
        if self.rows.is_empty()
            || cap == 0
            || viewport_h <= 0.0
            || !scroll_top.is_finite()
            || !viewport_h.is_finite()
        {
            return out;
        }
        let top = if scroll_top <= 0.0 { 0.0 } else { scroll_top };
        let bottom = top + viewport_h;
        let reach = viewport_h.clamp(120.0, APPLE_PREFETCH_MAX_H);
        let vis_first = self.first_row_ending_after(top);
        let vis_end = self.first_row_starting_at_or_after(bottom);
        if dir >= 0 {
            let window_bottom = bottom + reach;
            for row in self.rows.iter().skip(vis_end) {
                if row.top >= window_bottom || out.len() >= cap {
                    break;
                }
                self.push_row_hits(row, vis_first, bottom, window_bottom, &mut out, cap);
            }
        } else {
            let window_top = (top - reach).max(0.0);
            let prefetch_start = self.first_row_ending_after(window_top);
            for row_ix in (prefetch_start..vis_first).rev() {
                let row = &self.rows[row_ix];
                let owner_first = match row.kind {
                    AppleRowKind::MasonryBand { band_row_start, .. } => band_row_start,
                    _ => row_ix,
                };
                self.push_row_hits(row, owner_first, window_top, top, &mut out, cap);
                if out.len() >= cap {
                    break;
                }
            }
        }
        out
    }

    pub(crate) fn anchor(&self, scroll_top: f32, viewport_h: f32) -> Option<AppleScrollAnchor> {
        let hit = self
            .visible_hits(scroll_top, viewport_h)
            .into_iter()
            .next()?;
        Some(AppleScrollAnchor {
            flat_ix: hit.flat_ix,
            offset_in_viewport: hit.y - scroll_top.max(0.0),
        })
    }

    /// 布局重建后按原锚点卡片算回目标滚动距离（找不到该卡片返回 None）。
    pub(crate) fn scroll_top_for_anchor(&self, anchor: &AppleScrollAnchor) -> Option<f32> {
        let slot = (*self.card_slots.get(anchor.flat_ix)?)?;
        let y = slot.y - anchor.offset_in_viewport;
        Some(if y.is_finite() { y.max(0.0) } else { 0.0 })
    }

    pub(crate) fn slot_for(&self, flat_ix: usize) -> Option<AppleCardSlot> {
        (*self.card_slots.get(flat_ix)?).into()
    }

    /// 首个可见卡片的 flat 下标（用于顶部日期导航的当前年月日）。
    pub(crate) fn top_visible_flat_ix(&self, scroll_top: f32, viewport_h: f32) -> Option<usize> {
        self.anchor(scroll_top, viewport_h).map(|a| a.flat_ix)
    }
}
