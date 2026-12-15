//! 正文图片默认居中调宽：比例夹紧、四角折角方向与对称拖动、尺寸换算与旧文章缺省。

use std::collections::BTreeMap;

use super::*;

#[::core::prelude::v1::test]
fn width_pct_defaults_to_100_and_clamps_legacy_values() {
    let mut widths = BTreeMap::new();
    assert_eq!(image_width_pct_for(&widths, "files/a.png"), 100);
    widths.insert("files/a.png".to_string(), 72);
    assert_eq!(image_width_pct_for(&widths, "files/a.png"), 72);
    // 异常旧值/脏数据夹紧到 25–100。
    widths.insert("files/low.png".to_string(), 3);
    widths.insert("files/high.png".to_string(), 250);
    assert_eq!(image_width_pct_for(&widths, "files/low.png"), 25);
    assert_eq!(image_width_pct_for(&widths, "files/high.png"), 100);
    // 首尾空白不影响键匹配；未知图片保持 100。
    assert_eq!(image_width_pct_for(&widths, " files/a.png "), 72);
    assert_eq!(image_width_pct_for(&widths, "files/missing.png"), 100);
}

#[::core::prelude::v1::test]
fn symmetric_drag_scales_around_center_and_clamps() {
    let base = 700.0;
    // 右侧折角向右拖 100px：围绕中心线两边各扩 100px → 宽度 +200px。
    assert_eq!(drag_width_pct(50, ImageCorner::TopRight, 100.0, base), 79);
    assert_eq!(drag_width_pct(50, ImageCorner::BottomRight, 100.0, base), 79);
    // 左侧折角向左拖 100px 得到完全对称的结果。
    assert_eq!(drag_width_pct(50, ImageCorner::TopLeft, -100.0, base), 79);
    assert_eq!(drag_width_pct(50, ImageCorner::BottomLeft, -100.0, base), 79);
    // 左侧向右拖 / 右侧向左拖对称收窄。
    assert_eq!(drag_width_pct(80, ImageCorner::TopLeft, 70.0, base), 60);
    assert_eq!(drag_width_pct(80, ImageCorner::BottomRight, -70.0, base), 60);
    // 边界夹紧：不超过 100%，不低于 25%。
    assert_eq!(drag_width_pct(95, ImageCorner::TopRight, 300.0, base), 100);
    assert_eq!(drag_width_pct(30, ImageCorner::BottomLeft, 300.0, base), 25);
    // 非法列宽/位移保持起始值。
    assert_eq!(drag_width_pct(64, ImageCorner::TopRight, 50.0, 0.0), 64);
    assert_eq!(
        drag_width_pct(64, ImageCorner::BottomLeft, f32::NAN, base),
        64
    );
}

#[::core::prelude::v1::test]
fn four_corners_share_diagonal_direction_symbols_and_cursors() {
    // 左上/右下朝 nwse 对角，右上/左下朝 nesw 对角。
    assert_eq!(
        (ImageCorner::TopLeft.direction_symbol(), ImageCorner::TopLeft.cursor_style()),
        ("↖↘", CursorStyle::ResizeUpLeftDownRight)
    );
    assert_eq!(
        (ImageCorner::BottomRight.direction_symbol(), ImageCorner::BottomRight.cursor_style()),
        ("↖↘", CursorStyle::ResizeUpLeftDownRight)
    );
    assert_eq!(
        (ImageCorner::TopRight.direction_symbol(), ImageCorner::TopRight.cursor_style()),
        ("↗↙", CursorStyle::ResizeUpRightDownLeft)
    );
    assert_eq!(
        (ImageCorner::BottomLeft.direction_symbol(), ImageCorner::BottomLeft.cursor_style()),
        ("↗↙", CursorStyle::ResizeUpRightDownLeft)
    );
    // 方位判定：四角唯一覆盖左/右 × 上/下，短名互不重复。
    for corner in ImageCorner::ALL {
        assert_eq!(corner.is_left(), matches!(corner, ImageCorner::TopLeft | ImageCorner::BottomLeft));
        assert_eq!(corner.is_top(), matches!(corner, ImageCorner::TopLeft | ImageCorner::TopRight));
    }
    let mut tags: Vec<&str> = ImageCorner::ALL.iter().map(|c| c.tag()).collect();
    tags.sort_unstable();
    tags.dedup();
    assert_eq!(tags.len(), 4);
}

#[::core::prelude::v1::test]
fn corner_bars_hug_outer_edges_without_covering_image() {
    let size = CORNER_HANDLE_SIZE;
    for corner in ImageCorner::ALL {
        let bars = corner_bars(corner);
        for (x, y, w, h) in bars {
            // 短臂完整落在命中盒内，且为圆端 2px 细线。
            assert!(x >= 0.0 && y >= 0.0 && x + w <= size && y + h <= size);
            assert_eq!(w.min(h), CORNER_STROKE);
            assert_eq!(w.max(h), CORNER_ARM);
        }
        // 命中盒相对图片外缘外扩：角点描边净空 5–7px 落在图片外圈。
        let origin_x = if corner.is_left() {
            -CORNER_HANDLE_OFFSET
        } else {
            1000.0 + CORNER_HANDLE_OFFSET - size
        };
        let origin_y = if corner.is_top() {
            -CORNER_HANDLE_OFFSET
        } else {
            600.0 + CORNER_HANDLE_OFFSET - size
        };
        let (hx, hy, hw, hh) = bars[0];
        let (vx, vy, vw, vh) = bars[1];
        let (h_left, h_top) = (origin_x + hx, origin_y + hy);
        let (v_left, v_top) = (origin_x + vx, origin_y + vy);
        // 水平臂贴着上/下外缘（整体在画面外），竖直臂贴着左/右外缘（整体在画面外）。
        if corner.is_top() {
            assert!(h_top + hh <= -CORNER_GAP);
        } else {
            assert!(h_top >= 600.0 + CORNER_GAP);
        }
        if corner.is_left() {
            assert!(v_left + vw <= -CORNER_GAP);
        } else {
            assert!(v_left >= 1000.0 + CORNER_GAP);
        }
        // 折角离图 5–7px，不压画面。
        assert!(h_left.abs() > 0.0 && hw == CORNER_ARM);
        assert!(v_top.abs() > 0.0 && vh == CORNER_ARM);
    }
}

#[::core::prelude::v1::test]
fn corner_hit_boxes_never_overlap_image_or_exceed_stage() {
    let (img_w, img_h) = (700.0f32, 400.0f32);
    for corner in ImageCorner::ALL {
        let (x0, y0, x1, y1) = corner_hit_box(corner, img_w, img_h);
        // 命中盒尺寸固定，内沿精确贴合图片外缘：0px 压住图片画面。
        assert_eq!(x1 - x0, CORNER_HANDLE_SIZE);
        assert_eq!(y1 - y0, CORNER_HANDLE_SIZE);
        if corner.is_left() {
            assert_eq!(x1, 0.0);
        } else {
            assert_eq!(x0, img_w);
        }
        if corner.is_top() {
            assert_eq!(y1, 0.0);
        } else {
            assert_eq!(y0, img_h);
        }
        // 命中盒与图片矩形交集为零，且外缘不超过舞台留白。
        assert!(x1 <= 0.0 || x0 >= img_w, "{corner:?} hit box overlaps image x");
        assert!(y1 <= 0.0 || y0 >= img_h, "{corner:?} hit box overlaps image y");
        let out_x = if corner.is_left() { -x0 } else { x1 - img_w };
        let out_y = if corner.is_top() { -y0 } else { y1 - img_h };
        assert!(out_x > 0.0 && out_x <= CORNER_STAGE_PAD, "{corner:?} outer x {out_x}");
        assert!(out_y > 0.0 && out_y <= CORNER_STAGE_PAD, "{corner:?} outer y {out_y}");
        // 可见 L 折角完整落在命中盒内，且不侵入图片内部。
        let bars = corner_bars(corner);
        for (bx, by, bw, bh) in bars {
            assert!(bx >= 0.0 && by >= 0.0 && bx + bw <= CORNER_HANDLE_SIZE);
            assert!(by + bh <= CORNER_HANDLE_SIZE);
            let ax0 = x0 + bx;
            let ay0 = y0 + by;
            let ax1 = ax0 + bw;
            let ay1 = ay0 + bh;
            let overlap_x = (ax1.min(img_w) - ax0.max(0.0)).max(0.0);
            let overlap_y = (ay1.min(img_h) - ay0.max(0.0)).max(0.0);
            assert_eq!(overlap_x * overlap_y, 0.0, "{corner:?} bar overlaps image interior");
        }
    }
}

#[::core::prelude::v1::test]
fn corner_handle_color_is_soft_and_brightens_when_active() {
    let light = corner_handle_color(false, false);
    let dark = corner_handle_color(true, false);
    let active = corner_handle_color(false, true);
    assert!((light.a - 0.34).abs() < 1e-4);
    assert!((dark.a - 0.40).abs() < 1e-4);
    assert!((active.a - 0.68).abs() < 1e-4);
    assert!(active.a > light.a && dark.a > light.a);
}

#[::core::prelude::v1::test]
fn reset_image_width_clears_custom_value_for_double_click() {
    let mut widths = BTreeMap::new();
    widths.insert("files/a.png".to_string(), 60);
    // 双击折角 / 右键恢复默认：清空自定义宽度，重复触发无副作用。
    assert!(clear_image_width_pct(&mut widths, "files/a.png"));
    assert_eq!(image_width_pct_for(&widths, "files/a.png"), 100);
    assert!(!clear_image_width_pct(&mut widths, "files/a.png"));
    assert!(widths.is_empty());
}

#[::core::prelude::v1::test]
fn display_size_keeps_aspect_ratio_for_every_pct() {
    let (w, h) = scaled_image_display_size(700.0, Some(350.0), 60);
    assert_eq!(w, 420.0);
    assert_eq!(h, Some(210.0));
    let (w, h) = scaled_image_display_size(320.0, Some(200.0), 100);
    assert_eq!((w, h), (320.0, Some(200.0)));
    let (w, h) = scaled_image_display_size(700.0, None, 50);
    assert_eq!((w, h), (350.0, None));
    // 低于下限的比例也按 25% 渲染。
    let (w, _) = scaled_image_display_size(400.0, Some(100.0), 5);
    assert_eq!(w, 100.0);
}
