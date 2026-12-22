//! 瀑布流分带与回顶的纯函数。
//!
//! 分带只负责给虚拟列表提供 800px 的行高与候选卡片，真正的唯一归属由
//! [`owner_band`] 在渲染期按「首个可见带」裁决。这样跨桶卡片不会被裁掉，
//! 也不会在两个相邻带里重复绘制，点击/悬停仍命中同一个元素。

use gpui_kit::{Point, Pixels, point, px};

use crate::{BOTTOM_SAFE_H, CardPos, GRID_GAP, GRID_PAD_X, MASONRY_BAND};

/// 卡片底边与带边界的浮点余量。
const BAND_EPS: f32 = 0.01;

/// 瀑布流单卡最小/最大高度（主图库与 Quiet 共用口径）。
pub(crate) const WATERFALL_MIN_H: f32 = 84.0;
pub(crate) const WATERFALL_MAX_H: f32 = 1200.0;
/// 选列用的规范化参考列宽：列归属只随 (列数, 纵横比) 变化，与实际列宽解耦，
/// 避免同列数下像素取整抖动翻转列高排序。取默认 tile 目标宽为单一参考值。
pub(crate) const WATERFALL_REF_W: f32 =
    fullfold_core::config::typography::TILE_SCALE_DEFAULT as f32;

/// 图库/Quiet 共用的列数公式：按目标列宽四舍五入，受最小列宽限制并夹在 2..=9。
pub(crate) fn grid_columns(avail: f32, gap: f32, tile_scale: f32) -> usize {
    let target = tile_scale.clamp(140.0, 360.0);
    let ideal = ((avail + gap) / (target + gap)).round() as usize;
    let max_by_min_w = ((avail + gap) / (135.0 + gap)).floor().max(1.0) as usize;
    ideal.min(max_by_min_w).clamp(2, 9)
}

/// 给定列数下的单列宽度（与 Quiet 同道公式）。
pub(crate) fn grid_tile_w(avail: f32, cols: usize, gap: f32) -> f32 {
    ((avail - gap * (cols as f32 - 1.0)) / cols.max(1) as f32).max(110.0)
}

/// 图库网格的纯计算结果（列数、列宽与可用宽度）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridMetrics {
    pub content_w: f32,
    pub avail_w: f32,
    pub cols: usize,
    pub tile_w: f32,
}

/// 图库中心区宽度 → 网格列数、列宽：主图库与 Quiet 共用同一口径。
/// `mode`：0=瀑布流、1=行、2=列表。
pub(crate) fn gallery_grid_metrics(
    window_width: f32,
    sidebar_w: f32,
    inspector_w: f32,
    mode: u8,
    tile_scale: f32,
) -> GridMetrics {
    let content_w = (window_width - sidebar_w - inspector_w).max(240.0);
    let avail_w = (content_w - GRID_PAD_X * 2.0).max(160.0);
    let cols = if mode >= 2 {
        1
    } else {
        grid_columns(avail_w, GRID_GAP, tile_scale)
    };
    let tile_w = grid_tile_w(avail_w, cols, GRID_GAP);
    GridMetrics {
        content_w,
        avail_w,
        cols,
        tile_w,
    }
}

/// 布局使用的侧栏宽度：剪藏保持逐帧弹簧宽度跟手；图库在侧栏收起/展开动画期间
/// 直接按目标宽度排版（与切空间按目标信息栏宽度同源），禁止中间帧反复跨列数阈值重排。
pub(crate) fn layout_sidebar_width(is_clips: bool, spring_value: f32, spring_target: f32) -> f32 {
    if is_clips {
        spring_value.max(0.0)
    } else {
        spring_target.max(0.0)
    }
}

/// 单卡宽高比（宽/高），尺寸缺失时退化为 1（与主图库 `tile_h` 同口径）。
pub(crate) fn card_aspect(width: u32, height: u32) -> f32 {
    width.max(1) as f32 / height.max(1) as f32
}

/// 瀑布流卡片像素高度：按真实纵横比换算，夹在 84..=1200（主图库与 Quiet 共用）。
pub(crate) fn waterfall_card_height(aspect: f32, tile_w: f32) -> f32 {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    (tile_w / aspect.max(0.06)).round().clamp(WATERFALL_MIN_H, WATERFALL_MAX_H)
}

/// 瀑布流选列唯一真相源：按规范化参考列宽与真实纵横比逐张放最矮列（主图库、Quiet、
/// iCloud 瀑布流共用）。同一列数下，任意实际列宽得到完全相同的列归属。
pub(crate) fn assign_waterfall_columns(
    aspects: &[f32],
    cols: usize,
    reference_w: f32,
    gap: f32,
    min_h: f32,
    max_h: f32,
) -> Vec<usize> {
    let cols = cols.max(1);
    let mut heights = vec![0.0_f32; cols];
    let mut assigned = Vec::with_capacity(aspects.len());
    for &aspect in aspects {
        let mut c = 0usize;
        for k in 1..cols {
            if heights[k] < heights[c] {
                c = k;
            }
        }
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        heights[c] += (reference_w / aspect).clamp(min_h, max_h) + gap;
        assigned.push(c);
    }
    assigned
}

/// 一次瀑布流排版结果：卡片位置与含底部安全区的总高度。
pub(crate) struct WaterfallLayout {
    pub cards: Vec<CardPos>,
    pub total_h: f32,
}

/// 真瀑布流：列归属走规范化参考宽度（同列数零跳列），实际坐标与像素高度按当前列宽落盘。
pub(crate) fn waterfall_cards(
    aspects: &[f32],
    cols: usize,
    tile_w: f32,
    top_h: f32,
    gap: f32,
) -> WaterfallLayout {
    let cols = cols.max(1);
    let assigned = assign_waterfall_columns(
        aspects,
        cols,
        WATERFALL_REF_W,
        gap,
        WATERFALL_MIN_H,
        WATERFALL_MAX_H,
    );
    let mut heights = vec![top_h; cols];
    let mut cards: Vec<CardPos> = Vec::with_capacity(aspects.len());
    for (ix, (&aspect, &c)) in aspects.iter().zip(&assigned).enumerate() {
        let h = waterfall_card_height(aspect, tile_w);
        cards.push(CardPos {
            ix,
            x: c as f32 * (tile_w + gap),
            y: heights[c],
            h,
        });
        heights[c] += h + gap;
    }
    let total = heights.iter().cloned().fold(top_h, f32::max) + BOTTOM_SAFE_H;
    WaterfallLayout { cards, total_h: total }
}

/// 按内容总高度计算物理带数量。
pub(crate) fn band_count(total_h: f32) -> usize {
    if !total_h.is_finite() || total_h <= 0.0 {
        return 1;
    }
    ((total_h / MASONRY_BAND).ceil() as usize).max(1)
}

fn band_of(y: f32) -> usize {
    if !y.is_finite() || y <= 0.0 {
        0
    } else {
        (y / MASONRY_BAND).floor() as usize
    }
}

/// 每张卡片按纵向覆盖范围登记到相交的所有带。
///
/// 跨 800px 边界的卡片会同时出现在相邻两带；渲染时 [`owner_band`] 只保留
/// 一个带，因此不会重复叠加，却能在原带被裁掉后继续显示。
pub(crate) fn band_buckets(cards: &[CardPos], count: usize) -> Vec<Vec<CardPos>> {
    let count = count.max(1);
    let mut bands = vec![Vec::new(); count];
    for card in cards {
        let first = band_of(card.y).min(count - 1);
        let bottom = card.y + card.h.max(BAND_EPS) - BAND_EPS;
        let last = band_of(bottom.max(card.y)).min(count - 1).max(first);
        for bucket in &mut bands[first..=last] {
            bucket.push(*card);
        }
    }
    bands
}

/// 卡片在当前首个可见带下唯一归属的渲染带。
///
/// - 顶边所在带仍可见：留在原带；
/// - 顶边已滚出视口：提升到首个可见带，卡片以负 top 继续显示被裁剩的部分；
/// - 底边已完全滚出首可见带顶部：返回 `None`（真正离屏）。
pub(crate) fn owner_band(card_y: f32, card_h: f32, first_visible_band: usize) -> Option<usize> {
    if !card_y.is_finite() || !card_h.is_finite() || card_h <= 0.0 {
        return None;
    }
    let owner = band_of(card_y).max(first_visible_band);
    let owner_top = owner as f32 * MASONRY_BAND;
    (card_y + card_h > owner_top).then_some(owner)
}

/// 严格归零的滚动偏移。
pub(crate) fn top_offset() -> Point<Pixels> {
    point(px(0.), px(0.))
}

/// 换库/切空间/点顶栏的回顶偏移。
///
/// 无恢复目标时直接归零，绝不经过 `scroll_to_item(..., Top)` 的视口推算：
/// 网页首帧视口可能是 0×0，`Top` 会被当成 `Nearest` 算成 -800 并永久残留。
pub(crate) fn reset_offset(pending: Option<f32>) -> Point<Pixels> {
    match pending {
        Some(offset) if offset > 1.0 => point(px(0.), px(-offset)),
        _ => top_offset(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(ix: usize, y: f32, h: f32) -> CardPos {
        CardPos { ix, x: 0.0, y, h }
    }

    #[test]
    fn crossing_card_is_bucketed_in_both_bands() {
        let cards = [card(0, 750.0, 200.0)];
        let bands = band_buckets(&cards, band_count(1000.0));
        assert!(bands[0].iter().any(|c| c.ix == 0), "顶边所在带要保留候选");
        assert!(bands[1].iter().any(|c| c.ix == 0), "跨桶卡片要进入下一带");
    }

    #[test]
    fn crossing_card_survives_first_visible_band_after_800() {
        assert_eq!(owner_band(750.0, 200.0, 0), Some(0));
        assert_eq!(
            owner_band(750.0, 200.0, 1),
            Some(1),
            "滚过 800px 后跨界卡片必须提升到首个可见带，不能消失"
        );
        assert_eq!(
            owner_band(750.0, 200.0, 2),
            None,
            "底边已滚出首可见带顶部，才允许离屏"
        );
    }

    #[test]
    fn owner_is_unique_for_every_visible_band() {
        let cards = [
            card(0, 100.0, 900.0),
            card(1, 750.0, 200.0),
            card(2, 810.0, 120.0),
            card(3, 1590.0, 300.0),
        ];
        let bands = band_buckets(&cards, band_count(1900.0));
        for first in 0..4 {
            for card in &cards {
                let Some(owner) = owner_band(card.y, card.h, first) else {
                    continue;
                };
                assert!(owner >= first);
                let rendered: Vec<usize> = (first..(first + 3).min(bands.len()))
                    .filter(|row| {
                        bands[*row].iter().any(|c| c.ix == card.ix)
                            && owner_band(card.y, card.h, first) == Some(*row)
                    })
                    .collect();
                assert_eq!(
                    rendered,
                    vec![owner],
                    "同一卡片在可见带里只能被渲染一次，避免重复叠加"
                );
            }
        }
    }

    #[test]
    fn exact_boundary_card_is_not_promoted_after_it_ends_at_top() {
        assert_eq!(owner_band(0.0, 800.0, 1), None);
        assert_eq!(owner_band(0.0, 800.01, 1), Some(1));
        assert_eq!(owner_band(800.0, 100.0, 1), Some(1));
    }

    #[test]
    fn reset_to_top_is_zero_even_without_restore_target() {
        for pending in [None, Some(0.0), Some(0.5), Some(1.0)] {
            let offset = reset_offset(pending);
            assert_eq!(offset.x.as_f32(), 0.0);
            assert_eq!(
                offset.y.as_f32(),
                0.0,
                "回顶必须严格 y=0，不能落回 -800"
            );
        }
        let restored = reset_offset(Some(320.0));
        assert_eq!(restored.x.as_f32(), 0.0);
        assert_eq!(restored.y.as_f32(), -320.0);
    }
}
