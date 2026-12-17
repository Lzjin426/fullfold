//! Quiet 图库排版：与主图库同源的列宽公式、真瀑布流、等高行与列表。

use fullfold_core::quiet_gallery::QuietImage;

use crate::masonry::{band_buckets, band_count};
use crate::{CardPos, BOTTOM_SAFE_H, GRID_GAP, GRID_PAD_X, MASONRY_BAND};

/// 卡片列间距（与图库网格一致）。
pub(crate) const QUIET_CARD_GAP: f32 = GRID_GAP;
/// 列表模式行高（与图库列表一致）。
pub(crate) const QUIET_LIST_ROW_H: f32 = 48.0;

/// Quiet 视图布局映射：与图库同一套计算（列数按可用宽度与密度目标宽求整，夹在 2..=9；
/// 列表模式单列全宽）。返回（模式, 列数, 瓦片宽）；模式 0=瀑布流 1=行 2=列表。
pub(crate) fn quiet_layout_metrics(content_w: f32, mode: u8, tile_scale: f32) -> (u8, usize, f32) {
    let avail = (content_w - GRID_PAD_X * 2.0).max(160.0);
    let gap = QUIET_CARD_GAP;
    let target = tile_scale.clamp(140.0, 360.0);
    let cols = if mode >= 2 {
        1
    } else {
        let ideal = ((avail + gap) / (target + gap)).round() as usize;
        let max_by_min_w = ((avail + gap) / (135.0 + gap)).floor().max(1.0) as usize;
        ideal.min(max_by_min_w).clamp(2, 9)
    };
    let tile_w = if mode >= 2 {
        avail
    } else {
        ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(110.0)
    };
    (mode, cols, tile_w)
}

/// 行模式瓦片高度（与图库行模式一致）。
pub(crate) fn quiet_row_tile_h(tile_scale: f32) -> f32 {
    (tile_scale * 0.84).clamp(130.0, 260.0).round()
}

/// 单张图片的瀑布流卡片高度：按真实宽高比，夹在 84..=1200（与主图库 `tile_h` 同口径）。
pub(crate) fn quiet_card_h(image: &QuietImage, tile_w: f32) -> f32 {
    (tile_w / image.aspect()).round().clamp(84.0, 1200.0)
}

/// 瀑布流卡片矩形：`ix` 为平铺下标。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct QuietCardPos {
    pub ix: usize,
    pub x: f32,
    pub y: f32,
    pub h: f32,
}

/// 一次瀑布流排版结果：物理行分带（供虚拟列表）、总高度。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct QuietMasonry {
    pub cards: Vec<QuietCardPos>,
    pub bands: Vec<Vec<QuietCardPos>>,
    pub total_h: f32,
}

/// 真瀑布流：逐张放进当前最短列（与图库 `rebuild_rows` 同一算法），
/// 顶部留出悬浮工具栏安全区，底部留出浮岛安全区，最后一行不被遮挡。
pub(crate) fn build_quiet_masonry(
    images: &[QuietImage],
    cols: usize,
    tile_w: f32,
    top_h: f32,
) -> QuietMasonry {
    let cols = cols.max(1);
    let mut heights = vec![top_h; cols];
    let mut cards: Vec<QuietCardPos> = Vec::with_capacity(images.len());
    for (ix, image) in images.iter().enumerate() {
        let mut c = 0usize;
        for k in 1..cols {
            if heights[k] < heights[c] {
                c = k;
            }
        }
        let h = quiet_card_h(image, tile_w);
        cards.push(QuietCardPos {
            ix,
            x: c as f32 * (tile_w + QUIET_CARD_GAP),
            y: heights[c],
            h,
        });
        heights[c] += h + QUIET_CARD_GAP;
    }
    let total = heights.iter().cloned().fold(top_h, f32::max) + BOTTOM_SAFE_H;
    // 与主图库同一套分带：卡片按纵向覆盖登记到所有相交带；渲染时由
    // `owner_band` 只保留首个可见带里的那一份，避免跨 800px 边界的卡片被提前卸载。
    let count = band_count(total);
    let card_pos: Vec<CardPos> = cards
        .iter()
        .map(|c| CardPos {
            ix: c.ix,
            x: c.x,
            y: c.y,
            h: c.h,
        })
        .collect();
    let bands = band_buckets(&card_pos, count)
        .into_iter()
        .map(|bucket| {
            bucket
                .into_iter()
                .map(|c| QuietCardPos {
                    ix: c.ix,
                    x: c.x,
                    y: c.y,
                    h: c.h,
                })
                .collect()
        })
        .collect();
    QuietMasonry {
        cards,
        bands,
        total_h: total,
    }
}

/// 行 / 列表模式的虚拟行高：首行顶部安全区 + 数据行 + 底部安全区。
pub(crate) fn build_quiet_rows(
    total: usize,
    mode: u8,
    cols: usize,
    tile_scale: f32,
    top_h: f32,
) -> Vec<(f32, usize)> {
    let mut rows: Vec<(f32, usize)> = Vec::new();
    rows.push((top_h, usize::MAX));
    if mode >= 2 {
        for _ in 0..total {
            rows.push((QUIET_LIST_ROW_H, 1));
        }
    } else {
        let cols = cols.max(1);
        let row_h = quiet_row_tile_h(tile_scale) + QUIET_CARD_GAP;
        let count = total.div_ceil(cols);
        for _ in 0..count {
            rows.push((row_h, cols));
        }
    }
    rows.push((BOTTOM_SAFE_H, usize::MAX));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::masonry::{band_count, owner_band};

    fn image(w: u32, h: u32) -> QuietImage {
        QuietImage {
            rel: format!("img_{w}x{h}.png"),
            name: format!("img_{w}x{h}.png"),
            width: w,
            height: h,
            ..QuietImage::default()
        }
    }

    /// 首个可见带下，每一带实际绘制的卡片下标（与 gallery.rs 渲染过滤同口径）。
    fn rendered_in_band(masonry: &QuietMasonry, band: usize, first_visible: usize) -> Vec<usize> {
        masonry
            .bands
            .get(band)
            .into_iter()
            .flatten()
            .filter(|c| owner_band(c.y, c.h, first_visible) == Some(band))
            .map(|c| c.ix)
            .collect()
    }

    #[test]
    fn crossing_short_card_survives_scroll_into_next_band() {
        // tile_w=200：100x600 => 1200；200x300 => 300；100x300 => 600。
        let images = [
            image(100, 600), // h=1200，y=0，跨 800 边界
            image(200, 300), // h=300，y=0（第二列）
            image(100, 300), // h=600，y=610，跨 800 边界但高度不足 800
            image(200, 300), // h=300，y=1210
        ];
        let masonry = build_quiet_masonry(&images, 2, 200.0, 0.0);
        let crossing = masonry.cards.iter().find(|c| c.ix == 2).unwrap();
        assert_eq!((crossing.y, crossing.h), (312.0, 600.0));
        assert!(crossing.y < 800.0 && crossing.y + crossing.h > 800.0);
        assert!(masonry.bands[0].iter().any(|c| c.ix == 2));
        assert!(
            masonry.bands[1].iter().any(|c| c.ix == 2),
            "高度不足 800 的跨界卡片也必须登记到下一带"
        );
        // 滚过 800 后首可见带为 1：两张跨界卡片都由带 1 接住且只画一次。
        assert_eq!(rendered_in_band(&masonry, 1, 1), vec![0, 2, 3]);
        assert_eq!(rendered_in_band(&masonry, 0, 1), Vec::<usize>::new());
        let promoted = masonry.bands[1].iter().find(|c| c.ix == 2).unwrap();
        assert!(promoted.y - MASONRY_BAND < 0.0, "提升后卡片按负 top 继续显示");
        // 总高度仍由最底列 + 底部安全区决定。
        assert_eq!(masonry.total_h, 1236.0 + BOTTOM_SAFE_H);
        assert_eq!(masonry.bands.len(), band_count(masonry.total_h));
    }

    #[test]
    fn tall_card_crossing_multiple_bands_renders_once_in_first_visible_band() {
        // tile_w=200：100x390 => 780；100x600 => 1200。第二张 y=792，覆盖 792..1992，
        // 跨 800 与 1600 两条边界，同时出现在 0/1/2 三个带。
        let images = [image(100, 390), image(100, 600)];
        let masonry = build_quiet_masonry(&images, 1, 200.0, 0.0);
        let tall = masonry.cards.iter().find(|c| c.ix == 1).unwrap();
        assert_eq!((tall.y, tall.h), (792.0, 1200.0));
        for band in 0..=2 {
            assert!(
                masonry.bands[band].iter().any(|c| c.ix == 1),
                "跨多带卡片必须进入每个相交带（band {band}）"
            );
        }
        for first_visible in [0usize, 1, 2] {
            for band in first_visible..masonry.bands.len() {
                let hits = rendered_in_band(&masonry, band, first_visible)
                    .into_iter()
                    .filter(|ix| *ix == 1)
                    .count();
                let expected = usize::from(owner_band(tall.y, tall.h, first_visible) == Some(band));
                assert_eq!(hits, expected, "first_visible={first_visible} band={band}");
            }
        }
        assert_eq!(owner_band(tall.y, tall.h, 1), Some(1));
        assert_eq!(owner_band(tall.y, tall.h, 2), Some(2));
        assert_eq!(owner_band(tall.y, tall.h, 3), None, "底边滚出后才可卸载");
        assert_eq!(rendered_in_band(&masonry, 2, 2), vec![1]);
    }

    #[test]
    fn exact_boundary_cards_stay_in_single_band() {
        // 100x400 => h=800：y=0 底边恰好 800，不进入带 1、滚过 800 后严格离屏。
        let edge = build_quiet_masonry(&[image(100, 400)], 1, 200.0, 0.0);
        assert_eq!(edge.cards[0].y + edge.cards[0].h, 800.0);
        assert!(edge.bands[0].iter().any(|c| c.ix == 0));
        assert!(!edge.bands[1].iter().any(|c| c.ix == 0));
        assert_eq!(owner_band(0.0, 800.0, 1), None);

        // 100x394 => h=788，加间距后下一张顶边恰在 800：归属带 1，不在带 0。
        let next = build_quiet_masonry(&[image(100, 394), image(100, 300)], 1, 200.0, 0.0);
        assert_eq!(next.cards[1].y, 800.0);
        assert!(!next.bands[0].iter().any(|c| c.ix == 1));
        assert!(next.bands[1].iter().any(|c| c.ix == 1));
        assert_eq!(owner_band(800.0, 300.0, 1), Some(1));
        assert_eq!(rendered_in_band(&next, 1, 1), vec![1]);
    }
}
