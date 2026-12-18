//! 当前屏可见卡片几何辅助（平铺瀑布流 / 行 / 列表）。

use gpui_kit::{Pixels, Size};
use fullfold_core::quiet_gallery::QuietImage;

use super::apple_auto::AppleVisibleCard;
use crate::masonry::owner_band;
use crate::ui::quiet_gallery_view::{AppleTimelineLayout, QuietCardPos, QuietFlatRow};

/// 布局层卡片高度上限（与 `ui/quiet_gallery/layout.rs` 的 1200 夹取同口径）。
/// 瀑布流长图可跨带，因此查可见卡片时必须回看足够多的前序带。
const MASONRY_CARD_MAX_H: f32 = 1200.0;

fn push_visible_image(
    out: &mut Vec<AppleVisibleCard>,
    flat: &[QuietImage],
    flat_ix: usize,
    px: u32,
) {
    let Some(image) = flat.get(flat_ix) else {
        return;
    };
    if image.is_apple_photo() && !image.is_video {
        out.push(AppleVisibleCard {
            flat_ix,
            local_id: image.source_id.clone(),
            px,
        });
    }
}

/// 时间线虚拟布局的当前屏可见卡片（与渲染同一份行模型，按视觉顺序、仅 Apple 静态照片）。
pub(crate) fn apple_visible_cards_for_timeline(
    flat: &[QuietImage],
    layout: &AppleTimelineLayout,
    scroll_top: f32,
    viewport_h: f32,
) -> Vec<AppleVisibleCard> {
    layout
        .visible_hits(scroll_top, viewport_h)
        .into_iter()
        .filter_map(|hit| {
            let image = flat.get(hit.flat_ix)?;
            (image.is_apple_photo() && !image.is_video).then(|| AppleVisibleCard {
                flat_ix: hit.flat_ix,
                local_id: image.source_id.clone(),
                px: hit.px,
            })
        })
        .collect()
}

/// 按与虚拟列表同一套实际排版几何，算出真正与窗口视口相交的 Apple 静态卡片。
///
/// - 瀑布流逐卡片检查矩形 `[card.y, card.y + card.h)` 与 `[top, bottom)` 相交，
///   并回看足够多的前序带，避免漏掉从上一带伸入屏内的长图；
/// - 行 / 列表模式按真实行高公式逐行相交，不把预取项或回调缓冲行当可见；
/// - 仅返回 Apple 静态照片；普通外部目录图片不会进入自动补图队列。
pub(crate) fn apple_visible_cards(
    flat: &[QuietImage],
    layout_key: (u8, usize, u64, u32),
    bands: &[Vec<QuietCardPos>],
    rows: &[QuietFlatRow],
    row_sizes: &[Size<Pixels>],
    row_card_h: f32,
    scroll_top: f32,
    viewport_h: f32,
) -> Vec<AppleVisibleCard> {
    if flat.is_empty()
        || viewport_h <= 0.0
        || !scroll_top.is_finite()
        || !viewport_h.is_finite()
    {
        return Vec::new();
    }
    let top = if scroll_top <= 0.0 { 0.0 } else { scroll_top };
    let bottom = top + viewport_h;
    let (mode, cols) = (layout_key.0, layout_key.1);
    let mut out = Vec::new();
    if mode == 0 {
        let band_h = crate::MASONRY_BAND.max(1.0);
        // 与渲染期同一裁决：跨带卡片只在 owner_band 归属的那个带里产出一次。
        let first_visible_band = (top / band_h).floor() as usize;
        let lookback = ((top - MASONRY_CARD_MAX_H).max(0.0) / band_h).floor() as usize;
        let start_band = lookback.saturating_sub(1);
        let end_band = ((bottom / band_h).ceil() as usize)
            .saturating_add(1)
            .min(bands.len());
        for band_ix in start_band..end_band {
            let Some(band) = bands.get(band_ix) else {
                continue;
            };
            for card in band {
                if owner_band(card.y, card.h, first_visible_band) != Some(band_ix) {
                    continue;
                }
                if card.y < bottom && card.y + card.h > top {
                    push_visible_image(&mut out, flat, card.ix, 512);
                }
            }
        }
        out.sort_by_key(|card| card.flat_ix);
        return out;
    }
    let cols = cols.max(1);
    let Some(top_safe) = row_sizes.first().map(|size| size.height.as_f32()) else {
        return Vec::new();
    };
    let Some(row_step) = row_sizes.get(1).map(|size| size.height.as_f32()) else {
        return Vec::new();
    };
    if row_step <= 0.0 || row_card_h <= 0.0 || rows.len() < 2 {
        return Vec::new();
    }
    let data_rows = rows.len().saturating_sub(2);
    if data_rows == 0 {
        return Vec::new();
    }
    let px = if mode >= 2 { 256 } else { 512 };
    let first_d = if top <= top_safe {
        0
    } else {
        ((top - top_safe) / row_step).floor() as usize
    };
    let end_d = if bottom <= top_safe {
        0
    } else {
        (((bottom - top_safe) / row_step).ceil() as usize).min(data_rows)
    };
    for data_ix in first_d..end_d {
        let Some(row) = rows.get(data_ix + 1) else {
            continue;
        };
        if row.start == usize::MAX {
            continue;
        }
        let y = top_safe + data_ix as f32 * row_step;
        if !(y < bottom && y + row_card_h > top) {
            continue;
        }
        for offset in 0..cols {
            let flat_ix = row.start.saturating_add(offset);
            if flat_ix >= flat.len() {
                break;
            }
            push_visible_image(&mut out, flat, flat_ix, px);
        }
    }
    out
}
