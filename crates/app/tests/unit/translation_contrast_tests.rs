//! 译文文字色对比度回归：浅/深主题均使用各自 `text_secondary`，WCAG ≥ 4.5:1。

use crate::palette::{Palette, hex_to_hsla};
use crate::ui::reader_pane::translation_blocks::{
    TranslationTextStyle, translation_text_color,
};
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

fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn same_color(a: Hsla, b: Hsla) -> bool {
    (a.h - b.h).abs() < 1e-4
        && (a.s - b.s).abs() < 1e-4
        && (a.l - b.l).abs() < 1e-4
        && (a.a - b.a).abs() < 1e-4
}

#[::core::prelude::v1::test]
fn translation_secondary_color_meets_wcag_on_light_and_dark_canvas() {
    let light = Palette::light();
    let dark = Palette::dark();
    let light_color = translation_text_color(&light, TranslationTextStyle::Secondary);
    let dark_color = translation_text_color(&dark, TranslationTextStyle::Secondary);

    // 锁定来源：直接取对应主题 palette.text_secondary，绝不裸写色值或跨主题复用。
    assert!(same_color(light_color, light.text_secondary));
    assert!(same_color(dark_color, dark.text_secondary));
    assert!(same_color(light_color, hex_to_hsla("#4E4E55")));
    assert!(same_color(dark_color, hex_to_hsla("#A6A6AD")));

    // 画布色同样是锁定值：#FFFFFF / #141416。
    assert!(same_color(light.canvas, hex_to_hsla("#FFFFFF")));
    assert!(same_color(dark.canvas, hex_to_hsla("#141416")));

    let light_ratio = contrast_ratio(light_color, light.canvas);
    let dark_ratio = contrast_ratio(dark_color, dark.canvas);
    assert!(
        light_ratio >= 4.5,
        "浅色画布上的译文对比度 {light_ratio:.2}:1 低于 4.5:1"
    );
    assert!(
        dark_ratio >= 4.5,
        "深色画布上的译文对比度 {dark_ratio:.2}:1 低于 4.5:1"
    );

    // 旧缺陷对照：把浅色副色误用到深色画布仅 ~2.2:1（必红原因）。
    let stale = contrast_ratio(light.text_secondary, dark.canvas);
    assert!(
        stale < 4.5,
        "旧浅色副色在深色画布上的对比度应低于 4.5:1（实测 {stale:.2}:1）"
    );
}

#[::core::prelude::v1::test]
fn translation_same_style_tracks_theme_body_text() {
    for palette in [Palette::light(), Palette::dark()] {
        let color = translation_text_color(&palette, TranslationTextStyle::Same);
        assert!(same_color(color, palette.text));
        let ratio = contrast_ratio(color, palette.canvas);
        assert!(
            ratio >= 4.5,
            "同色译文对比度 {ratio:.2}:1 低于 4.5:1（is_dark={}）",
            palette.is_dark
        );
    }
    assert_eq!(
        TranslationTextStyle::from_setting("same"),
        TranslationTextStyle::Same
    );
    assert_eq!(
        TranslationTextStyle::from_setting("secondary"),
        TranslationTextStyle::Secondary
    );
}

#[::core::prelude::v1::test]
fn translation_plugin_resolves_color_from_live_palette_not_captured_light_gray() {
    let src = include_str!("../../src/ui/reader/translation_blocks.rs");
    assert!(
        src.contains("translation_text_color(&palette, self.text_style)"),
        "译文颜色必须在渲染时按当前 AppView.palette 解析，主题切换后立即跟随"
    );
    let plugin = src
        .split_once("pub(crate) struct ReaderTranslationPlugin")
        .map(|(_, tail)| tail)
        .and_then(|tail| tail.split_once("impl ReaderTranslationPlugin"))
        .map(|(body, _)| body)
        .expect("定位 ReaderTranslationPlugin");
    assert!(
        !plugin.contains("text_color"),
        "插件不得缓存某一主题的 Hsla 颜色（旧缺陷：深色画布沿用浅色 #4E4E55）"
    );
    assert!(plugin.contains("text_style: TranslationTextStyle"));
    let layout = include_str!("../../src/ui/reader/layout.rs");
    assert!(layout.contains("TranslationTextStyle::from_setting"));
    assert!(!layout.contains("text_secondary"));
}
