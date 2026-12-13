//! Quiet 图库排版：与主图库同源的列宽公式、真瀑布流、等高行与列表。

use fullfold_core::quiet_gallery::QuietImage;

use crate::{BOTTOM_SAFE_H, GRID_GAP, GRID_PAD_X, MASONRY_BAND, TOP_SAFE_H};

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
    let count = ((total / MASONRY_BAND).ceil() as usize).max(1);
    let mut bands: Vec<Vec<QuietCardPos>> = vec![Vec::new(); count];
    for card in &cards {
        let b = ((card.y / MASONRY_BAND).floor() as usize).min(count - 1);
        bands[b].push(*card);
    }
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
) -> Vec<(f32, usize)> {
    let mut rows: Vec<(f32, usize)> = Vec::new();
    rows.push((TOP_SAFE_H, usize::MAX));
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
