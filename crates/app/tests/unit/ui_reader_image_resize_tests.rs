//! 正文图片默认居中调宽：比例夹紧、对称拖动、尺寸换算与旧文章缺省。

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
    // 右侧向右拖 100px：围绕中心线两边各扩 100px → 宽度 +200px。
    assert_eq!(drag_width_pct(50, ImageHandleSide::Right, 100.0, base), 79);
    // 左侧向左拖 100px 得到完全对称的结果。
    assert_eq!(drag_width_pct(50, ImageHandleSide::Left, -100.0, base), 79);
    // 左侧向右拖 / 右侧向左拖对称收窄。
    assert_eq!(drag_width_pct(80, ImageHandleSide::Left, 70.0, base), 60);
    assert_eq!(drag_width_pct(80, ImageHandleSide::Right, -70.0, base), 60);
    // 边界夹紧：不超过 100%，不低于 25%。
    assert_eq!(drag_width_pct(95, ImageHandleSide::Right, 300.0, base), 100);
    assert_eq!(drag_width_pct(30, ImageHandleSide::Left, 300.0, base), 25);
    // 非法列宽/位移保持起始值。
    assert_eq!(drag_width_pct(64, ImageHandleSide::Right, 50.0, 0.0), 64);
    assert_eq!(drag_width_pct(64, ImageHandleSide::Right, f32::NAN, base), 64);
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
