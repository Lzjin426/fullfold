//! 感知均匀色空间（OKLab / OKLCH）色彩基准：主色分类与筛选查询的唯一真相源。
//!
//! 本模块不依赖图片解码库，桌面端、网页演示与内存假后端共用同一套判定：
//! - 色相 / 彩度 / 明度在 OKLCH 中计算，避免 RGB 欧氏距离把白底截图里的轻微偏色
//!   误判成有彩色；
//! - 纯白 / 近白、纯黑 / 近黑与低饱和灰底归入无彩色，只参与白 / 灰 / 黑中性筛选，
//!   永不命中任何有彩色查询；
//! - 有彩色按 OKLCH 色相带（棕色叠加低明度门槛）归入九个预设色系，查询与条目都走
//!   同一条判定路径。

/// 有彩色色系编号；0 保留给无彩色。
pub(crate) enum ColorFamily {
    Red = 1,
    Orange = 2,
    Yellow = 3,
    Green = 4,
    Cyan = 5,
    Blue = 6,
    Purple = 7,
    Pink = 8,
    Brown = 9,
}

/// 像素级彩度门槛：低于该值视为低饱和灰底（无彩色）。
pub(crate) const PIXEL_CHROMA_MIN: f64 = 0.045;
/// 聚类主色彩度门槛：留出滞回，避免边界色在舍入后分类漂移。
pub(crate) const CLUSTER_CHROMA_MIN: f64 = 0.07;
/// 近白亮度门槛（OKLab L）。
pub(crate) const NEAR_WHITE_L: f64 = 0.95;
/// 近黑亮度门槛（OKLab L）。
pub(crate) const NEAR_BLACK_L: f64 = 0.12;
/// 近白 / 近黑像素允许的轻微色偏上限；超过该彩度仍按有彩色处理（如纯黄 L 很高但饱和）。
pub(crate) const TINTED_NEAR_MAX_CHROMA: f64 = 0.08;
/// 中性色筛选的 OKLab 明度容差（按 1000 缩放后的整数距离）。
pub(crate) const NEUTRAL_L_TOLERANCE_MILLI: i32 = 200;

/// 单个颜色的分类结果；同时用于提取后的色板条目与筛选查询色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColorEntry {
    pub rgb: [u8; 3],
    pub chromatic: bool,
    /// 有彩色为 [`ColorFamily`] 编号（1..=9），无彩色为 0。
    pub family: u8,
    /// OKLab L × 1000（四舍五入）；无彩色查询据此按明度容差匹配。
    pub l_milli: i32,
}

/// 解析 `#RRGGBB` / `RRGGBB`，大小写不敏感；非法输入返回 `None`。
pub(crate) fn parse_hex(hex: &str) -> Option<[u8; 3]> {
    let value = hex.trim().trim_start_matches('#');
    if value.len() != 6 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(value, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// RGB 分量 -> 大写 `#RRGGBB`。
pub(crate) fn rgb_to_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// sRGB（0–255）→ OKLab `[L, a, b]`。
pub(crate) fn rgb_to_oklab([r, g, b]: [u8; 3]) -> [f64; 3] {
    let r = srgb_to_linear(r as f64 / 255.0);
    let g = srgb_to_linear(g as f64 / 255.0);
    let b = srgb_to_linear(b as f64 / 255.0);
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();
    [
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    ]
}

/// OKLab `[L, a, b]` → sRGB（0–255，越界分量钳制到色域内）。
pub(crate) fn oklab_to_rgb([l, a, b]: [f64; 3]) -> [u8; 3] {
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    let r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let b = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    [
        linear_to_srgb_byte(r),
        linear_to_srgb_byte(g),
        linear_to_srgb_byte(b),
    ]
}

/// OKLab 无彩色（纯灰）→ `#RRGGBB`，用于白 / 灰 / 黑主色代表色。
pub(crate) fn oklab_achromatic_hex(l: f64) -> String {
    rgb_to_hex(oklab_to_rgb([l.clamp(0.0, 1.0), 0.0, 0.0]))
}

/// OKLab `[L, a, b]` → `(L, C, H°)`；H 为 0–360 度。
pub(crate) fn oklab_to_lch([l, a, b]: [f64; 3]) -> (f64, f64, f64) {
    let chroma = (a * a + b * b).sqrt();
    let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
    (l, chroma, hue)
}

/// 两个 OKLab 点的距离平方。
pub(crate) fn oklab_distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    dl * dl + da * da + db * db
}

/// 像素 / 颜色是否属于无彩色（纯白近白、纯黑近黑、低饱和灰底）。
pub(crate) fn is_neutral_oklab(l: f64, chroma: f64) -> bool {
    if chroma < PIXEL_CHROMA_MIN {
        return true;
    }
    (l >= NEAR_WHITE_L || l <= NEAR_BLACK_L) && chroma < TINTED_NEAR_MAX_CHROMA
}

/// 内部色系编号（对应 [`ColorFamily`] 变体值）。
pub(crate) fn family_for_oklch(l: f64, hue: f64) -> u8 {
    let hue = hue.rem_euclid(360.0);
    use ColorFamily::*;
    let family = if hue < 10.0 || hue >= 332.0 {
        Pink
    } else if hue < 36.0 {
        Red
    } else if hue < 70.0 {
        // 棕与橙同属暖橙紫区，用明度区分：深暗暖色归棕，中亮暖色归橙。
        if l <= 0.65 {
            Brown
        } else {
            Orange
        }
    } else if hue < 120.0 {
        Yellow
    } else if hue < 180.0 {
        Green
    } else if hue < 240.0 {
        Cyan
    } else if hue < 280.0 {
        Blue
    } else {
        Purple
    };
    family as u8
}

/// 把已解码的 sRGB 颜色按 OKLCH 规则归类为有彩色色系或无彩色。
pub(crate) fn classify_rgb(rgb: [u8; 3]) -> ColorEntry {
    let lab = rgb_to_oklab(rgb);
    let (l, chroma, hue) = oklab_to_lch(lab);
    let l_milli = (l * 1000.0).round() as i32;
    if is_neutral_oklab(l, chroma) {
        ColorEntry {
            rgb,
            chromatic: false,
            family: 0,
            l_milli,
        }
    } else {
        ColorEntry {
            rgb,
            chromatic: true,
            family: family_for_oklch(l, hue),
            l_milli,
        }
    }
}

/// 解析 `#RRGGBB` 并归类；非法输入返回 `None`。
pub(crate) fn classify_hex(hex: &str) -> Option<ColorEntry> {
    parse_hex(hex).map(classify_rgb)
}

/// 条目色板颜色是否命中筛选查询色。
///
/// - 有彩色查询：只按同色系匹配，绝不命中无彩色条目；
/// - 无彩色查询（白 / 灰 / 黑或用户手选的近灰）：只命中无彩色条目，且 OKLab 明度差距
///   在容差内，不会把有彩色图误算成灰色。
pub(crate) fn entry_matches_query(entry: &ColorEntry, query: &ColorEntry) -> bool {
    if query.chromatic {
        entry.chromatic && entry.family == query.family
    } else {
        !entry.chromatic && (entry.l_milli - query.l_milli).abs() <= NEUTRAL_L_TOLERANCE_MILLI
    }
}

/// 内存后端（网页演示 / 假后端）判断条目色板是否命中某个筛选色号。
///
/// 与核心 SQLite 查询使用同一套 OKLab / OKLCH 分类规则，保证桌面端与网页演示一致。
pub fn palette_matches_query(palette: &[String], query_hex: &str) -> bool {
    let Some(query) = classify_hex(query_hex) else {
        return false;
    };
    palette
        .iter()
        .filter_map(|hex| classify_hex(hex))
        .any(|entry| entry_matches_query(&entry, &query))
}

fn srgb_to_linear(channel: f64) -> f64 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb_byte(channel: f64) -> u8 {
    let channel = channel.clamp(0.0, 1.0);
    let srgb = if channel <= 0.0031308 {
        12.92 * channel
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_palette_maps_to_its_own_family() {
        let cases = [
            ("#E5484D", ColorFamily::Red as u8),
            ("#F76B15", ColorFamily::Orange as u8),
            ("#E5B516", ColorFamily::Yellow as u8),
            ("#26A66C", ColorFamily::Green as u8),
            ("#12A8C4", ColorFamily::Cyan as u8),
            ("#2563EB", ColorFamily::Blue as u8),
            ("#8B5CF6", ColorFamily::Purple as u8),
            ("#E94898", ColorFamily::Pink as u8),
            ("#8D491F", ColorFamily::Brown as u8),
            // 紧凑筛选的 8 色主色点（前 7 个有彩色 + 1 个中性灰）。
            ("#EFBD47", ColorFamily::Yellow as u8),
            ("#EE8555", ColorFamily::Orange as u8),
            ("#D67793", ColorFamily::Pink as u8),
            ("#9265CE", ColorFamily::Purple as u8),
            ("#4D8DE5", ColorFamily::Blue as u8),
            ("#3EB7AC", ColorFamily::Cyan as u8),
            ("#74A75E", ColorFamily::Green as u8),
        ];
        for (hex, family) in cases {
            let entry = classify_hex(hex).expect("合法色号");
            assert!(entry.chromatic, "{hex} 应判定为有彩色");
            assert_eq!(entry.family, family, "{hex} 色系不匹配");
        }
        let gray = classify_hex("#858890").expect("合法色号");
        assert!(!gray.chromatic, "紧凑色点灰应判定为无彩色");
    }

    #[test]
    fn neutral_presets_are_achromatic_and_match_by_lightness() {
        for hex in ["#F5F5F5", "#737378", "#1C1C1E", "#FFFDD0", "#808080"] {
            let entry = classify_hex(hex).unwrap();
            assert!(!entry.chromatic, "{hex} 必须是中性色");
        }
        let light = vec!["#FAFAFA".to_string()];
        assert!(palette_matches_query(&light, "#F5F5F5"));
        assert!(!palette_matches_query(&light, "#737378"));
        assert!(!palette_matches_query(&light, "#1C1C1E"));
        assert!(!palette_matches_query(&light, "#26A66C"));

        let mid_gray = vec!["#7A7A7A".to_string()];
        assert!(palette_matches_query(&mid_gray, "#737378"));
        assert!(!palette_matches_query(&mid_gray, "#F5F5F5"));
        assert!(!palette_matches_query(&mid_gray, "#26A66C"));

        let dark = vec!["#1A1A1A".to_string()];
        assert!(palette_matches_query(&dark, "#1C1C1E"));
        assert!(!palette_matches_query(&dark, "#737378"));
    }

    #[test]
    fn chromatic_query_never_matches_neutral_or_other_family() {
        let palette = vec!["#26A66C".to_string(), "#F5F5F5".to_string()];
        assert!(palette_matches_query(&palette, "#26A66C"));
        assert!(!palette_matches_query(&palette, "#2563EB"));
        assert!(palette_matches_query(&palette, "#F5F5F5"));
        assert!(!palette_matches_query(&palette, "#E5484D"));
        let neutral_only = vec!["#F5F5F5".to_string()];
        assert!(!palette_matches_query(&neutral_only, "#26A66C"));
    }

    #[test]
    fn bright_yellow_stays_chromatic_despite_high_lightness() {
        let entry = classify_hex("#FFFF00").unwrap();
        assert!(entry.chromatic, "纯黄亮度很高但不是近白");
        assert_eq!(entry.family, ColorFamily::Yellow as u8);
    }

    #[test]
    fn oklab_round_trips_within_one_channel_step() {
        for hex in ["#FF0000", "#00FF00", "#0000FF", "#4A7C9B", "#F5F5F5", "#1C1C1E"] {
            let rgb = parse_hex(hex).unwrap();
            let round = oklab_to_rgb(rgb_to_oklab(rgb));
            for (a, b) in round.iter().zip(rgb.iter()) {
                assert!(
                    (*a as i32 - *b as i32).abs() <= 1,
                    "{hex} 往返误差过大：{round:?} vs {rgb:?}"
                );
            }
        }
    }
}
