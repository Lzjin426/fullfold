//! 透明图衬底 WCAG 对比度回归：浅/深色下黑、白线稿都要 ≥ 3:1，相邻棋盘格保持低对比柔和。

use crate::palette::{checkerboard_colors, thumb_grid_surface};
use gpui_kit::Hsla;

fn channel_luminance(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    0.2126 * channel_luminance(rgb.r)
        + 0.7152 * channel_luminance(rgb.g)
        + 0.0722 * channel_luminance(rgb.b)
}

fn contrast_ratio(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

fn assert_line_art_readable(label: &str, color: Hsla) {
    let lum = relative_luminance(color);
    let against_white = contrast_ratio(lum, 1.0);
    let against_black = contrast_ratio(lum, 0.0);
    assert!(
        against_white >= 3.0,
        "{label} 对纯白线稿对比度 {against_white:.2}:1 低于 3:1（相对亮度 {lum:.4}）"
    );
    assert!(
        against_black >= 3.0,
        "{label} 对纯黑线稿对比度 {against_black:.2}:1 低于 3:1（相对亮度 {lum:.4}）"
    );
}

#[test]
fn checkerboard_supports_black_and_white_line_art_in_both_themes() {
    for (theme, is_dark) in [("浅色", false), ("深色", true)] {
        let (base, alt) = checkerboard_colors(is_dark);
        assert_line_art_readable(&format!("{theme}棋盘格 base"), base);
        assert_line_art_readable(&format!("{theme}棋盘格 alt"), alt);
        let neighbor = contrast_ratio(relative_luminance(base), relative_luminance(alt));
        assert!(
            neighbor <= 1.25,
            "{theme}棋盘格相邻两格对比度 {neighbor:.2}:1 超过柔和上限 1.25:1"
        );
    }
}

#[test]
fn grid_surface_supports_black_and_white_line_art_in_both_themes() {
    for (theme, is_dark) in [("浅色", false), ("深色", true)] {
        assert_line_art_readable(&format!("{theme}网格透明衬底"), thumb_grid_surface(is_dark));
    }
}
