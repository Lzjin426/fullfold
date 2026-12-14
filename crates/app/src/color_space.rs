//! RGB / HSV / HEX 色彩空间转换。
//!
//! 筛选浮层的自定义调色板需要在 HSV（色相 / 饱和度 / 明度）与屏显 HEX 之间
//! 实时往返；条件芯片的「自定义色号」也复用同一套解析与格式化。
//! 这里保持纯函数，界面层与 `palette.rs` 都不重复实现色彩数学。

/// HSV 颜色：`h` 为 0–360 度，`s` / `v` 为 0–1。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    /// 调色板展开时的初始蓝灰，默认值参考设计稿的 `#4A7C9B`。
    pub const DEFAULT: Hsv = Hsv {
        h: 205.0,
        s: 0.52,
        v: 0.61,
    };

    pub fn to_hex(self) -> String {
        rgb_to_hex(hsv_to_rgb(self))
    }
}

/// 解析 `#RRGGBB` / `RRGGBB`，大小写不敏感；非法输入返回 `None`。
pub fn parse_hex(hex: &str) -> Option<[u8; 3]> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// RGB 分量 -> 大写 `#RRGGBB`。
pub fn rgb_to_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// 解析 `#RRGGBB` 并转成 HSV；非法输入返回 `None`。
pub fn hex_to_hsv(hex: &str) -> Option<Hsv> {
    parse_hex(hex).map(rgb_to_hsv)
}

/// HSV -> RGB（四舍五入到 0–255）。
pub fn hsv_to_rgb(hsv: Hsv) -> [u8; 3] {
    let h = hsv.h.rem_euclid(360.0);
    let s = hsv.s.clamp(0.0, 1.0);
    let v = hsv.v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// RGB -> HSV（色相落在 0–360，灰色色相为 0）。
pub fn rgb_to_hsv([r, g, b]: [u8; 3]) -> Hsv {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let mut h = if d <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / d) % 6.0)
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    Hsv {
        h,
        s: if max <= f32::EPSILON { 0.0 } else { d / max },
        v: max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn hsv_rgb_round_trips_primary_colors() {
        for hex in [
            "#FF0000", "#00FF00", "#0000FF", "#4A7C9B", "#FFFFFF", "#000000",
        ] {
            let hsv = hex_to_hsv(hex).expect("合法色号");
            let round = hsv_to_rgb(hsv);
            let rgb = parse_hex(hex).unwrap();
            for (a, b) in round.iter().zip(rgb.iter()) {
                assert!((*a as i32 - *b as i32).abs() <= 1, "{hex} 往返误差过大");
            }
        }
    }

    #[::core::prelude::v1::test]
    fn hue_wraps_and_gray_has_zero_saturation() {
        let red = rgb_to_hsv([255, 0, 0]);
        assert!((red.h - 0.0).abs() < 0.01);
        let wrapped = hsv_to_rgb(Hsv {
            h: 360.0,
            s: 1.0,
            v: 1.0,
        });
        assert_eq!(wrapped, [255, 0, 0]);
        let gray = rgb_to_hsv([128, 128, 128]);
        assert_eq!(gray.s, 0.0);
        assert_eq!(gray.h, 0.0);
    }

    #[::core::prelude::v1::test]
    fn hex_parser_and_formatter_are_strict_and_uppercase() {
        assert_eq!(parse_hex("#4a7c9b"), Some([0x4A, 0x7C, 0x9B]));
        assert_eq!(parse_hex("4A7C9B"), Some([0x4A, 0x7C, 0x9B]));
        assert_eq!(parse_hex(" #4A7C9B "), Some([0x4A, 0x7C, 0x9B]));
        assert_eq!(parse_hex("#FFF"), None);
        assert_eq!(parse_hex("#GGGGGG"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(rgb_to_hex([0x4A, 0x7C, 0x9B]), "#4A7C9B");
    }
}
