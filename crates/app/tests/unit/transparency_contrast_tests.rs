//! 透明图方案 A 锁定配色、可读性与「切反色底」状态机回归。
//!
//! 方案 A 明确放弃「同一中灰底色同时对纯黑/纯白 ≥ 3:1」的旧思路：
//! 网格卡片用浅/深锁定的干净卡片底 + 极淡 1px 边框；查看器棋盘格浅色清透、深色低对比，
//! 透明图可在当前查看会话内一键切反色底，分别承托黑色与白色线稿。

use crate::palette::{
    CheckerboardScheme, checkerboard_scheme, checkerboard_toggle_ring, thumb_grid_border,
    thumb_grid_surface, with_alpha,
};
use crate::ui::checkerboard::{CheckerboardToggle, checkerboard_toggle_visible};
use crate::ui::image_viewer::{ImageViewerState, ViewerRect, ViewerViewport, ViewerZoomMode};
use gpui_kit::Hsla;

fn solid(hex: u32) -> Hsla {
    gpui_kit::rgb(hex).into()
}

fn assert_same(actual: Hsla, expected: Hsla, label: &str) {
    assert_eq!(
        (actual.h, actual.s, actual.l, actual.a),
        (expected.h, expected.s, expected.l, expected.a),
        "{label}"
    );
}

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

fn expected_scheme(is_dark: bool) -> CheckerboardScheme {
    if is_dark {
        CheckerboardScheme {
            base: solid(0x1E1F22),
            alt: solid(0x292B30),
            border: with_alpha(0xFFFFFF, 0.08),
        }
    } else {
        CheckerboardScheme {
            base: solid(0xFFFFFF),
            alt: solid(0xECEEF1),
            border: with_alpha(0x18181C, 0.08),
        }
    }
}

#[test]
fn scheme_a_locked_colors_match_exact_values() {
    // 图库网格 & Quiet 外部图库透明图卡片底色 + 1px 极淡边框。
    assert_same(
        thumb_grid_surface(false),
        solid(0xF4F5F7),
        "浅色透明卡片底色必须是 #F4F5F7",
    );
    assert_same(
        thumb_grid_border(false),
        with_alpha(0x18181C, 0.06),
        "浅色透明卡片边框必须是 rgba(24,24,28,0.06)",
    );
    assert_same(
        thumb_grid_surface(true),
        solid(0x232428),
        "深色透明卡片底色必须是 #232428",
    );
    assert_same(
        thumb_grid_border(true),
        with_alpha(0xFFFFFF, 0.06),
        "深色透明卡片边框必须是 rgba(255,255,255,0.06)",
    );

    // 查看器浅/深两套棋盘格与外沿边框。
    for (is_dark, theme) in [(false, "浅色"), (true, "深色")] {
        let actual = checkerboard_scheme(is_dark);
        let expected = expected_scheme(is_dark);
        assert_same(actual.base, expected.base, &format!("{theme}棋盘格 base"));
        assert_same(actual.alt, expected.alt, &format!("{theme}棋盘格 alt"));
        assert_same(actual.border, expected.border, &format!("{theme}棋盘格外沿边框"));
    }

    // 反色底小图标外环：深底亮环、浅底深环。
    assert_same(
        checkerboard_toggle_ring(true),
        with_alpha(0xFFFFFF, 0.72),
        "深色表面反色底图标外环",
    );
    assert_same(
        checkerboard_toggle_ring(false),
        with_alpha(0x18181C, 0.72),
        "浅色表面反色底图标外环",
    );
}

#[test]
fn scheme_a_light_checkerboard_supports_black_line_art_and_dark_supports_white() {
    // 约定阈值：WCAG AAA 7:1（实际约 14–21:1），且相邻棋盘格保持低对比柔和。
    const LINE_ART_MIN: f32 = 7.0;
    const NEIGHBOR_MAX: f32 = 1.25;

    let light = checkerboard_scheme(false);
    for (label, color) in [("浅色棋盘格 base", light.base), ("浅色棋盘格 alt", light.alt)] {
        let ratio = contrast_ratio(relative_luminance(color), 0.0);
        assert!(
            ratio >= LINE_ART_MIN,
            "{label} 对黑色线稿对比度 {ratio:.2}:1 低于 {LINE_ART_MIN}:1"
        );
    }
    let light_neighbor = contrast_ratio(
        relative_luminance(light.base),
        relative_luminance(light.alt),
    );
    assert!(
        light_neighbor <= NEIGHBOR_MAX,
        "浅色棋盘格相邻两格对比度 {light_neighbor:.2}:1 超过柔和上限 {NEIGHBOR_MAX}:1"
    );

    let dark = checkerboard_scheme(true);
    for (label, color) in [("深色棋盘格 base", dark.base), ("深色棋盘格 alt", dark.alt)] {
        let ratio = contrast_ratio(relative_luminance(color), 1.0);
        assert!(
            ratio >= LINE_ART_MIN,
            "{label} 对白色线稿对比度 {ratio:.2}:1 低于 {LINE_ART_MIN}:1"
        );
    }
    let dark_neighbor = contrast_ratio(
        relative_luminance(dark.base),
        relative_luminance(dark.alt),
    );
    assert!(
        dark_neighbor <= NEIGHBOR_MAX,
        "深色棋盘格相邻两格对比度 {dark_neighbor:.2}:1 超过柔和上限 {NEIGHBOR_MAX}:1"
    );

    // 网格卡片底：浅底托黑线稿、深底托白线稿。
    let grid_light = contrast_ratio(relative_luminance(thumb_grid_surface(false)), 0.0);
    assert!(grid_light >= LINE_ART_MIN, "浅色卡片底对黑色线稿 {grid_light:.2}:1 偏低");
    let grid_dark = contrast_ratio(relative_luminance(thumb_grid_surface(true)), 1.0);
    assert!(grid_dark >= LINE_ART_MIN, "深色卡片底对白色线稿 {grid_dark:.2}:1 偏低");
}

#[test]
fn checkerboard_toggle_state_machine_defaults_inverts_and_resets() {
    // 默认：浅色主题用浅色棋盘格，深色主题用深色棋盘格。
    let mut toggle = CheckerboardToggle::default();
    assert!(!toggle.is_inverted());
    assert!(!toggle.scheme_is_dark(false));
    assert!(toggle.scheme_is_dark(true));

    // 点击反色：浅色主题切到深色棋盘格，深色主题切到浅色清透棋盘格。
    toggle.toggle();
    assert!(toggle.is_inverted());
    assert!(toggle.scheme_is_dark(false));
    assert!(!toggle.scheme_is_dark(true));

    // 再点切回默认。
    toggle.toggle();
    assert!(!toggle.is_inverted());
    assert!(!toggle.scheme_is_dark(false));
    assert!(toggle.scheme_is_dark(true));

    // 显式复位回到默认。
    toggle.toggle();
    toggle.reset();
    assert!(!toggle.is_inverted());
    assert!(!toggle.scheme_is_dark(false));
    assert!(toggle.scheme_is_dark(true));
}

#[test]
fn viewer_state_resets_checkerboard_when_switching_images_or_reopening() {
    let mut viewer = ImageViewerState::new();
    assert!(!viewer.checkerboard.is_inverted());
    assert!(!viewer.checkerboard_is_dark(false));
    assert!(viewer.checkerboard_is_dark(true));

    viewer.toggle_checkerboard();
    assert!(viewer.checkerboard.is_inverted());
    assert!(viewer.checkerboard_is_dark(false));
    assert!(!viewer.checkerboard_is_dark(true));

    // 切图（preview_step -> reset_for_step）回到默认主题棋盘格。
    viewer.reset_for_step();
    assert!(!viewer.checkerboard.is_inverted());
    assert!(!viewer.checkerboard_is_dark(false));

    viewer.toggle_checkerboard();
    // 关闭/重开或进入详情（reset_all）同样复位。
    viewer.reset_all();
    assert!(!viewer.checkerboard.is_inverted());
    assert!(!viewer.checkerboard_is_dark(false));
    // 重开查看器（新建状态）默认回到主题棋盘格。
    viewer.toggle_checkerboard();
    let reopened = ImageViewerState::new();
    assert!(!reopened.checkerboard.is_inverted());
    assert!(!reopened.checkerboard_is_dark(false));
    assert!(reopened.checkerboard_is_dark(true));
}

#[test]
fn invert_button_only_visible_for_transparent_images() {
    assert!(checkerboard_toggle_visible(true), "透明图必须显示「切反色底」按钮");
    assert!(!checkerboard_toggle_visible(false), "非透明图必须隐藏「切反色底」按钮");
}

#[test]
fn toggling_checkerboard_preserves_zoom_mode_scale_pan_and_center() {
    let vp = ViewerViewport::new(
        ViewerRect::new(0.0, 0.0, 800.0, 600.0),
        Some((1600.0, 1200.0)),
    );
    let mut viewer = ImageViewerState::new();
    viewer.sync_viewport(&vp);
    let center = vp.center();
    viewer.zoom_to_about(&vp, 1.25, (center.0 + 80.0, center.1 - 40.0));
    let zoomed = (viewer.scale, viewer.pan, viewer.mode);
    assert_eq!(viewer.mode, ViewerZoomMode::Manual);

    // 切换底色只反转棋盘格方案：缩放比例、中心位置与缩放模式全部保持。
    viewer.toggle_checkerboard();
    assert!(viewer.checkerboard.is_inverted());
    assert_eq!(
        (viewer.scale, viewer.pan, viewer.mode),
        zoomed,
        "切底色不得重置缩放中心、位置与模式"
    );
    viewer.toggle_checkerboard();
    assert!(!viewer.checkerboard.is_inverted());
    assert_eq!((viewer.scale, viewer.pan, viewer.mode), zoomed);

    // 1:1 选择下切底色同样保持居中与 1:1 选中态。
    viewer.set_actual(&vp);
    let actual = (viewer.scale, viewer.pan, viewer.mode);
    assert_eq!(viewer.mode, ViewerZoomMode::Actual);
    viewer.toggle_checkerboard();
    assert_eq!((viewer.scale, viewer.pan, viewer.mode), actual);
}

#[test]
fn checkerboard_toggle_icon_paints_full_circle_without_square_clipping() {
    let checkerboard = include_str!("../../src/ui/checkerboard.rs");
    let icon = checkerboard
        .split_once("pub(crate) fn checkerboard_toggle_icon")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    assert!(
        !icon.contains("overflow_hidden"),
        "半圆底色图标不得依赖不裁圆角的 overflow_hidden 裁两半矩形"
    );
    assert!(
        icon.contains("canvas(") && icon.contains("paint_checkerboard_toggle_icon("),
        "半圆底色图标必须走圆路径绘制"
    );
    assert!(checkerboard.contains("fn paint_checkerboard_toggle_icon("));
    assert!(
        checkerboard.contains("window.paint_path(path, dark)")
            && checkerboard.contains("window.paint_path(path, color)"),
        "半圆底色图标需绘制完整外环、左浅底与右深半圆"
    );
}

#[test]
fn legacy_cement_gray_values_and_tokens_are_gone() {
    let palette_src = include_str!("../../src/palette.rs");
    let checkerboard_src = include_str!("../../src/ui/checkerboard.rs");
    let design_src = include_str!("../../../../docs/design/DESIGN_SYSTEM.md");
    let combined = format!("{palette_src}\n{checkerboard_src}\n{design_src}").to_ascii_uppercase();
    // 旧色值以分段拼接构造，避免仓库源码本身再次出现这些旧十六进制字面量。
    let legacy_values = [
        ("70", "73", "7C"),
        ("7A", "7D", "86"),
        ("85", "88", "92"),
        ("74", "77", "80"),
        ("82", "85", "8E"),
        ("CF", "D1", "D9"),
        ("DD", "DF", "E6"),
        ("48", "49", "53"),
        ("55", "56", "61"),
        ("45", "46", "4F"),
        ("D9", "DA", "E1"),
    ];
    for (a, b, c) in legacy_values {
        let legacy = format!("{a}{b}{c}");
        assert!(
            !combined.contains(&legacy),
            "旧中灰/脏灰值 {legacy} 不得残留"
        );
    }
    let legacy_token = format!("checkerboard_{}", "colors");
    assert!(
        !palette_src.contains(&legacy_token),
        "旧棋盘格 token 不得残留"
    );
    let legacy_note = format!("中灰{}", "带");
    assert!(
        !palette_src.contains(&legacy_note),
        "旧中灰带说明不得残留"
    );
}
