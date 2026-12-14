//! 瀑布流分带与回顶的纯函数。
//!
//! 分带只负责给虚拟列表提供 800px 的行高与候选卡片，真正的唯一归属由
//! [`owner_band`] 在渲染期按「首个可见带」裁决。这样跨桶卡片不会被裁掉，
//! 也不会在两个相邻带里重复绘制，点击/悬停仍命中同一个元素。

use gpui_kit::{Point, Pixels, point, px};

use crate::{CardPos, MASONRY_BAND};

/// 卡片底边与带边界的浮点余量。
const BAND_EPS: f32 = 0.01;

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
