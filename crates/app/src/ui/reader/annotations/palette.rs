//! 8 色标注在浅/深两套画布上的实际绘制色。
//!
//! 所有键、透明度与色值都来自 `fullfold_core::highlight::HIGHLIGHT_COLORS`，
//! 界面层只做 hex -> `Hsla` 转换，绝不另维护第二份色表。

use fullfold_core::highlight::{self, HighlightColor};

use super::*;
use crate::palette::with_alpha;

/// 完整 8 色定义（工具栏顺序）。
pub(crate) fn colors() -> &'static [HighlightColor] {
    &highlight::HIGHLIGHT_COLORS
}

/// 柔色背景（普通态）。
pub(crate) fn background(color: &str, is_dark: bool) -> Hsla {
    let spec = highlight::color_spec(color);
    if is_dark {
        with_alpha(spec.dark_bg, spec.dark_bg_alpha)
    } else {
        with_alpha(spec.light_bg, spec.light_bg_alpha)
    }
}

/// 选中 / 悬停轻晕。
pub(crate) fn halo(color: &str, is_dark: bool) -> Hsla {
    let spec = highlight::color_spec(color);
    if is_dark {
        with_alpha(spec.dark_bg, spec.dark_halo_alpha)
    } else {
        with_alpha(spec.light_bg, spec.light_halo_alpha)
    }
}

/// 线型的强调只交给绘制层加粗，不向 TextView 提交任何背景。
pub(crate) fn mark_background(
    style: HighlightStyle, color: &str, dark: bool, emphasized: bool,
) -> Option<Hsla> {
    (style == HighlightStyle::Highlight).then(|| {
        if emphasized { halo(color, dark) } else { background(color, dark) }
    })
}

/// 实底横线 / 波浪线颜色。
pub(crate) fn line(color: &str, is_dark: bool) -> Hsla {
    let spec = highlight::color_spec(color);
    let hex = if is_dark { spec.dark_line } else { spec.light_line };
    rgb(hex).into()
}

/// 色板圆点色（主题无关）。
pub(crate) fn dot(color: &str) -> Hsla {
    rgb(highlight::color_spec(color).dot).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn eight_colors_have_distinct_light_and_dark_rendering() {
        let mut seen = std::collections::HashSet::new();
        for spec in colors() {
            let dot = dot(spec.key);
            assert!(seen.insert(format!("{:?}", dot)), "圆点重复：{}", spec.key);
            let light = background(spec.key, false);
            let dark = background(spec.key, true);
            assert!(light.a > 0.2 && dark.a > 0.2);
            assert_eq!(light.a, spec.light_bg_alpha);
            assert_eq!(dark.a, spec.dark_bg_alpha);
            assert!(halo(spec.key, false).a > 0.1);
            assert!(halo(spec.key, true).a > 0.1);
            assert_ne!(line(spec.key, false), line(spec.key, true));
        }
    }

    #[::core::prelude::v1::test]
    fn unknown_color_falls_back_to_warm_yellow_without_panicking() {
        assert_eq!(background("nope", false), background("yellow", false));
        assert_eq!(halo("coral", true), halo("red", true));
        assert_eq!(line("grey", false), line("gray", false));
    }
}
