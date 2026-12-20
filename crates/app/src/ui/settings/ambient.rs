//! 设置左栏局部环境色采样：仅读取与侧栏实际覆盖区间相交的可见图库卡片调色板，
//! 结合当前滚动与主侧栏偏移做面积加权柔化，不抓屏、不遍历全库、不露出底图边界。

use super::*;

/// 设置左栏不透明中性基底色（与主侧栏共享中性灰语言）。
pub(super) fn settings_rail_ambient_base(is_dark: bool) -> Hsla {
    if is_dark {
        crate::palette::with_alpha(0x232326, 1.0)
    } else {
        crate::palette::with_alpha(0xF7F7F8, 1.0)
    }
}

fn soften_rail_stop(
    base: Hsla,
    sum_r: f32,
    sum_g: f32,
    sum_b: f32,
    sum_w: f32,
    zone_area: f32,
    is_dark: bool,
) -> Hsla {
    if sum_w <= 1e-3 || zone_area <= 1e-3 {
        return base;
    }
    let avg: Hsla = Rgba {
        r: (sum_r / sum_w).clamp(0.0, 1.0),
        g: (sum_g / sum_w).clamp(0.0, 1.0),
        b: (sum_b / sum_w).clamp(0.0, 1.0),
        a: 1.0,
    }
    .into();
    let mut tint = avg;
    tint.s = (tint.s * 0.42).min(0.32);
    tint.l = if is_dark {
        tint.l.clamp(0.32, 0.58)
    } else {
        tint.l.clamp(0.48, 0.78)
    };
    let coverage = (sum_w / zone_area).clamp(0.0, 1.0);
    let t = coverage * if is_dark { 0.08 } else { 0.06 };
    // 在 RGB 空间与中性底混色，避免 HSLA 色相插值把低饱和灰→暖色绕道成青/蓝色。
    let br: Rgba = base.into();
    let tr: Rgba = tint.into();
    Rgba {
        r: br.r + (tr.r - br.r) * t,
        g: br.g + (tr.g - br.g) * t,
        b: br.b + (tr.b - br.b) * t,
        a: 1.0,
    }
    .into()
}

/// 给定可见卡片的网格坐标矩形 `(x, y, w, h, color)` 与侧栏在内容坐标系中的覆盖区间，
/// 输出 4 个纵向采样点（top / 1/3 / 2/3 / bottom）的柔和环境色。
pub(crate) fn compute_rail_ambient_stops(
    rail_x0: f32,
    rail_y0: f32,
    rail_w: f32,
    rail_h: f32,
    cards: &[(f32, f32, f32, f32, Hsla)],
    is_dark: bool,
) -> [Hsla; 4] {
    let base = settings_rail_ambient_base(is_dark);
    if rail_w <= 1.0 || rail_h <= 1.0 || cards.is_empty() {
        return [base; 4];
    }
    let rail_x1 = rail_x0 + rail_w;
    let expand_x = 32.0;
    let half_y = (rail_h * 0.28).max(48.0);
    let mut acc = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 4];
    let centers = [
        rail_y0,
        rail_y0 + rail_h / 3.0,
        rail_y0 + rail_h * (2.0 / 3.0),
        rail_y0 + rail_h,
    ];
    for &(cx0, cy0, cw, ch, color) in cards {
        if cw <= 0.0 || ch <= 0.0 {
            continue;
        }
        let cx1 = cx0 + cw;
        let cy1 = cy0 + ch;
        let core_ox = (cx1.min(rail_x1) - cx0.max(rail_x0)).max(0.0);
        let pad_ox = (cx1.min(rail_x1 + expand_x) - cx0.max(rail_x0 - expand_x)).max(0.0) - core_ox;
        let ox = core_ox + pad_ox * 0.35;
        if ox <= 0.0 {
            continue;
        }
        let rgb: Rgba = color.into();
        for (slot, &zy) in centers.iter().enumerate() {
            let oy = (cy1.min(zy + half_y) - cy0.max(zy - half_y)).max(0.0);
            if oy > 0.0 {
                let w = ox * oy;
                acc[slot].0 += rgb.r * w;
                acc[slot].1 += rgb.g * w;
                acc[slot].2 += rgb.b * w;
                acc[slot].3 += w;
            }
        }
    }
    let zone_area = rail_w * (half_y * 2.0);
    [
        soften_rail_stop(
            base, acc[0].0, acc[0].1, acc[0].2, acc[0].3, zone_area, is_dark,
        ),
        soften_rail_stop(
            base, acc[1].0, acc[1].1, acc[1].2, acc[1].3, zone_area, is_dark,
        ),
        soften_rail_stop(
            base, acc[2].0, acc[2].1, acc[2].2, acc[2].3, zone_area, is_dark,
        ),
        soften_rail_stop(
            base, acc[3].0, acc[3].1, acc[3].2, acc[3].3, zone_area, is_dark,
        ),
    ]
}

impl AppView {
    /// 仅采样与设置左栏实际垂直/水平区间相交的可见图库卡片调色板，不遍历全库。
    pub(super) fn sample_settings_rail_ambient(
        &self,
        dialog_w: f32,
        dialog_h: f32,
        rail_w: f32,
        is_dark: bool,
    ) -> [Hsla; 4] {
        let base = settings_rail_ambient_base(is_dark);
        if self.space != AppSpace::Gallery
            || self.quiet_gallery_active()
            || self.collection.items.is_empty()
        {
            return [base; 4];
        }
        let sidebar_w = if self.chrome.sidebar_collapsed {
            0.0
        } else {
            self.chrome.sidebar_spring.value.clamp(0.0, 400.0)
        };
        let grid_origin_x = sidebar_w + crate::GRID_PAD_X;
        let scroll_top = (-self.collection.list_handle.offset().y.as_f32()).max(0.0);
        let rail_x0 = (self.viewport_w - dialog_w) * 0.5 - grid_origin_x;
        let rail_y0 = (self.viewport_h - dialog_h) * 0.5 + scroll_top;
        let margin_y = (dialog_h * 0.28).max(48.0);
        let y_min = (rail_y0 - margin_y).max(0.0);
        let y_max = rail_y0 + dialog_h + margin_y;
        let top_h = crate::TOP_SAFE_H + self.top_banner_extra();
        let mut visible: Vec<(f32, f32, f32, f32, Hsla)> = Vec::new();
        let mut push_item = |ix: usize, x: f32, y: f32, w: f32, h: f32| {
            if let Some(hex) = self
                .collection
                .items
                .get(ix)
                .and_then(|item| item.palette.first())
            {
                visible.push((x, y, w, h, crate::palette::hex_to_hsla(hex)));
            }
        };
        match self.navigation.view_mode {
            crate::ViewMode::Waterfall => {
                let bands = &self.collection.mason_bands;
                if !bands.is_empty() {
                    let first =
                        ((y_min / crate::MASONRY_BAND).floor() as usize).min(bands.len() - 1);
                    let last =
                        ((y_max / crate::MASONRY_BAND).floor() as usize).min(bands.len() - 1);
                    let mut seen = std::collections::HashSet::new();
                    let tile_w = self.collection.tile_w;
                    for band in &bands[first..=last] {
                        for card in band {
                            if seen.insert(card.ix) {
                                push_item(card.ix, card.x, card.y, tile_w, card.h);
                            }
                        }
                    }
                }
            }
            crate::ViewMode::Rows => {
                let cols = self.collection.cols.max(1);
                let gap = crate::GRID_GAP;
                let row_tile_h = (self.navigation.tile_scale * 0.84)
                    .clamp(130.0, 260.0)
                    .round();
                let row_h = row_tile_h + gap;
                let first_row = (((y_min - top_h) / row_h).floor().max(0.0)) as usize;
                let last_row = (((y_max - top_h) / row_h).ceil().max(0.0)) as usize;
                for r in first_row..=last_row {
                    let ry = top_h + r as f32 * row_h;
                    for c in 0..cols {
                        let ix = r * cols + c;
                        if ix >= self.collection.items.len() {
                            break;
                        }
                        let cx0 = c as f32 * (self.collection.tile_w + gap);
                        push_item(ix, cx0, ry, self.collection.tile_w, row_tile_h);
                    }
                }
            }
            crate::ViewMode::List => {
                let first = (((y_min - top_h) / 48.0).floor().max(0.0)) as usize;
                let last = (((y_max - top_h) / 48.0).ceil().max(0.0)) as usize;
                for r in first..=last {
                    if r >= self.collection.items.len() {
                        break;
                    }
                    push_item(
                        r,
                        0.0,
                        top_h + r as f32 * 48.0,
                        self.collection.avail_w,
                        48.0,
                    );
                }
            }
        }
        compute_rail_ambient_stops(rail_x0, rail_y0, rail_w, dialog_h, &visible, is_dark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn empty_or_unreached_cards_stay_neutral_and_opaque() {
        let base = settings_rail_ambient_base(false);
        assert_eq!(
            compute_rail_ambient_stops(0.0, 0.0, 188.0, 600.0, &[], false),
            [base; 4]
        );
        let far = vec![(800.0, 0.0, 200.0, 200.0, hsla(0.0, 0.9, 0.5, 1.0))];
        assert_eq!(
            compute_rail_ambient_stops(0.0, 0.0, 188.0, 600.0, &far, false),
            [base; 4],
            "未与侧栏相交的远端卡片不得影响侧栏颜色"
        );
    }

    #[::core::prelude::v1::test]
    fn local_overlap_tracks_vertical_position_and_scroll() {
        let red: Hsla = rgb(0xE04040).into();
        let green: Hsla = rgb(0x30B050).into();
        let cards = vec![
            (0.0, 0.0, 200.0, 220.0, red),
            (0.0, 420.0, 200.0, 220.0, green),
        ];
        let stops = compute_rail_ambient_stops(0.0, 0.0, 188.0, 600.0, &cards, false);
        let top_rgb: Rgba = stops[0].into();
        let bot_rgb: Rgba = stops[3].into();
        assert!(top_rgb.r > top_rgb.g, "顶部应偏暖：{top_rgb:?}");
        assert!(bot_rgb.g > bot_rgb.r, "底部应偏绿：{bot_rgb:?}");
        for s in stops {
            assert!((s.a - 1.0).abs() < 1e-4, "必须保持不透明，防止透出底图边界");
            assert!(s.s <= 0.18, "饱和度必须收敛为柔和环境色：{s:?}");
        }
        // 向下滚动 420px 后，顶部采样区落在绿卡上。
        let scrolled = compute_rail_ambient_stops(0.0, 420.0, 188.0, 600.0, &cards, false);
        let sc_top: Rgba = scrolled[0].into();
        assert!(
            sc_top.g > sc_top.r,
            "滚动后顶部应随背景切到绿卡：{sc_top:?}"
        );
    }
}
