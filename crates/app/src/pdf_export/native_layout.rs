//! 原生 A4 PDF 排版共享常量与纯逻辑：尺寸/颜色/字体选择/分页拆分/页脚/图片适配。
//! 不依赖 CoreGraphics/CoreText，Windows 单测可直接覆盖。

use super::source_domain;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub(crate) fn f64_components(self) -> (f64, f64, f64) {
        (
            self.0 as f64 / 255.0,
            self.1 as f64 / 255.0,
            self.2 as f64 / 255.0,
        )
    }
}

pub(crate) const PAGE_W: f64 = 595.28;
pub(crate) const PAGE_H: f64 = 841.89;
pub(crate) const MARGIN_TOP: f64 = 22.0 / 25.4 * 72.0;
pub(crate) const MARGIN_SIDE: f64 = 28.0 / 25.4 * 72.0;
pub(crate) const MARGIN_BOTTOM: f64 = 20.0 / 25.4 * 72.0;
pub(crate) const CONTENT_W: f64 = PAGE_W - MARGIN_SIDE * 2.0;
pub(crate) const CONTENT_H: f64 = PAGE_H - MARGIN_TOP - MARGIN_BOTTOM;
pub(crate) const FOOTER_SIZE: f64 = 9.0;
/// 页脚基线距 PDF 页底（下边距 20mm≈56.69pt 内，约 30pt）。
pub(crate) const FOOTER_BASELINE_Y: f64 = 30.0;
pub(crate) const MAX_PAGES: usize = 200;
pub(crate) const EXPORT_TIMEOUT_SECS: u64 = 25;

pub(crate) const BODY_SIZE: f64 = 12.0;
pub(crate) const BODY_LINE_H: f64 = 22.0;
pub(crate) const TITLE_SIZE: f64 = 26.0;
pub(crate) const TITLE_LINE_H: f64 = 35.1;
pub(crate) const META_SIZE: f64 = 9.0;
pub(crate) const META_LINE_H: f64 = 14.0;
pub(crate) const CAPTION_SIZE: f64 = 9.0;
pub(crate) const CAPTION_LINE_H: f64 = 13.0;
pub(crate) const CODE_SIZE: f64 = 10.0;
pub(crate) const CODE_LINE_H: f64 = 16.0;
pub(crate) const TABLE_SIZE: f64 = 10.5;
pub(crate) const TABLE_LINE_H: f64 = 16.8;
pub(crate) const QUOTE_SIZE: f64 = 14.0;
pub(crate) const QUOTE_LINE_H: f64 = 24.0;
pub(crate) const SUMMARY_NOTE_SIZE: f64 = 12.0;
pub(crate) const SUMMARY_NOTE_LINE_H: f64 = 22.0;

pub(crate) const TEXT: Rgb = Rgb(0x30, 0x39, 0x38);
pub(crate) const TITLE_COLOR: Rgb = Rgb(0x22, 0x2b, 0x29);
pub(crate) const MUTED: Rgb = Rgb(0x58, 0x68, 0x62);
pub(crate) const WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
pub(crate) const NOTE_TEXT: Rgb = Rgb(0x45, 0x52, 0x4d);
pub(crate) const NOTE_BG: Rgb = Rgb(0xf6, 0xf8, 0xf7);
pub(crate) const NOTE_BORDER: Rgb = Rgb(0xb8, 0xc7, 0xc1);
pub(crate) const CODE_BG: Rgb = Rgb(0xf1, 0xf4, 0xf2);
pub(crate) const CODE_TEXT: Rgb = Rgb(0x28, 0x47, 0x41);
pub(crate) const INLINE_CODE_BG: Rgb = Rgb(0xee, 0xf1, 0xf0);
pub(crate) const QUOTE_TEXT: Rgb = Rgb(0x4a, 0x5a, 0x55);
pub(crate) const LINK: Rgb = Rgb(0x2b, 0x6f, 0x63);
pub(crate) const TABLE_BORDER: Rgb = Rgb(0xd5, 0xdd, 0xd9);
pub(crate) const TABLE_HEAD_BG: Rgb = Rgb(0xf1, 0xf4, 0xf2);
pub(crate) const VIDEO_BG: Rgb = Rgb(0xf6, 0xf8, 0xf7);
pub(crate) const MISSING: Rgb = Rgb(0x7a, 0x85, 0x80);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyFontChoice {
    Sans,
    Serif,
    Kai,
    Round,
}

/// 继承阅读器命中字族，未知/跨平台字体按预设回退；Mac 渲染映射为明确 PostScript 名称。
pub(crate) fn body_font_choice(preset: &str, resolved: Option<&str>) -> BodyFontChoice {
    if let Some(family) = resolved {
        let lower = family.to_ascii_lowercase();
        if lower.contains("pingfang") || lower.contains("yahei") || lower.contains("helvetica") {
            return BodyFontChoice::Sans;
        }
        if lower.contains("song") || lower.contains("simsun") || family.contains('宋') {
            return BodyFontChoice::Serif;
        }
        if lower.contains("kai") || family.contains('楷') {
            return BodyFontChoice::Kai;
        }
        if lower.contains("yuanti") || lower.contains("youyuan") || family.contains('圆') {
            return BodyFontChoice::Round;
        }
    }
    match preset {
        "serif" => BodyFontChoice::Serif,
        "kai" => BodyFontChoice::Kai,
        "round" => BodyFontChoice::Round,
        _ => BodyFontChoice::Sans,
    }
}

pub(crate) fn body_postscript(choice: BodyFontChoice, bold: bool, italic: bool) -> &'static str {
    match (choice, bold, italic) {
        (BodyFontChoice::Serif, true, _) => "SongtiSC-Bold",
        (BodyFontChoice::Serif, false, _) => "SongtiSC-Regular",
        (BodyFontChoice::Kai, true, _) => "KaitiSC-Bold",
        (BodyFontChoice::Kai, false, _) => "KaitiSC-Regular",
        (BodyFontChoice::Round, true, _) => "YuantiSC-Bold",
        (BodyFontChoice::Round, false, _) => "YuantiSC-Regular",
        (BodyFontChoice::Sans, true, _) => "PingFangSC-Semibold",
        (BodyFontChoice::Sans, false, true) => "PingFangSC-Regular",
        (BodyFontChoice::Sans, false, false) => "PingFangSC-Regular",
    }
}

pub(crate) fn ui_postscript(weight: u16) -> &'static str {
    match weight {
        600 => "PingFangSC-Semibold",
        500 => "PingFangSC-Medium",
        _ => "PingFangSC-Regular",
    }
}

pub(crate) fn mono_postscript(bold: bool) -> &'static str {
    if bold { "Menlo-Bold" } else { "Menlo-Regular" }
}

pub(crate) fn footer_page_label(page: usize, total: usize) -> String {
    format!("{page} / {total}")
}

pub(crate) fn footer_domain(source_url: Option<&str>) -> String {
    source_url
        .and_then(source_domain)
        .unwrap_or_else(|| crate::i18n::t("本地剪藏").to_string())
}

pub(crate) fn choose_video_link(candidates: &[&str]) -> String {
    candidates
        .iter()
        .map(|s| s.trim())
        .find(|s| {
            (s.starts_with("http://") || s.starts_with("https://"))
                && !s.chars().any(|c| {
                    c.is_control()
                        || c.is_whitespace()
                        || matches!(c, '"' | '<' | '>' | '`' | '|' | '^' | '\\')
                })
        })
        .unwrap_or("")
        .to_string()
}

/// 段落跨页拆分：返回当前页可放行数；控制首尾至少 `min_first`/`min_last` 行，
/// 避免孤行/寡行与仅 1~2 行的稀疏尾页；返回 0 表示整段移到下一页。
pub(crate) fn split_line_count(
    total: usize,
    max_fit: usize,
    min_first: usize,
    min_last: usize,
) -> usize {
    if total == 0 {
        return 0;
    }
    if total <= max_fit {
        return total;
    }
    if max_fit == 0 {
        return 0;
    }
    let fit = max_fit.min(total);
    if fit < min_first {
        return 0;
    }
    let remaining = total - fit;
    if remaining < min_last {
        let adjusted = total.saturating_sub(min_last);
        if adjusted >= min_first && adjusted <= fit {
            return adjusted;
        }
        return 0;
    }
    fit
}

/// 尾页内容过少（默认 <18% 内容高）时建议用略紧的段间距/行距重排；只允许重排不截断。
pub(crate) fn should_compact_sparse_tail(last_page_used: f64, content_height: f64) -> bool {
    content_height > 0.0 && last_page_used > 0.0 && last_page_used < content_height * 0.18
}

/// 图片按比例适配：landscape 最大宽 436.5pt/高 430pt；portrait/视频封面最大高 265pt。
pub(crate) fn fit_image_within(width: u32, height: u32, max_w: f64, max_h: f64) -> (f64, f64) {
    if width == 0 || height == 0 || max_w <= 0.0 || max_h <= 0.0 {
        return (0.0, 0.0);
    }
    let w = width as f64;
    let h = height as f64;
    let scale = (max_w / w).min(max_h / h);
    (w * scale, h * scale)
}

pub(crate) fn heading_metrics(level: u8) -> (f64, f64, f64, f64) {
    // (font_size, line_height, margin_top, margin_bottom)
    match level {
        2 => (15.0, 22.5, 18.0, 9.0),
        3 => (13.5, 20.25, 15.0, 7.0),
        _ => (12.5, 18.75, 12.0, 6.0),
    }
}

/// 高亮浅色下划线：与 CSS `underline_hex` 相同的 55% 浅色 + 45% 白提亮。
pub(crate) fn underline_rgb(color_key: &str) -> Rgb {
    let light_line = fullfold_core::highlight::HIGHLIGHT_COLORS
        .iter()
        .find(|c| c.key == color_key)
        .map(|c| c.light_line)
        .unwrap_or(0x8a9a94);
    let mix = |channel: u32| -> u8 {
        ((channel as f32 * 0.55 + 255.0 * 0.45).round() as u32).min(255) as u8
    };
    Rgb(
        mix((light_line >> 16) & 0xff),
        mix((light_line >> 8) & 0xff),
        mix(light_line & 0xff),
    )
}

fn b64_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// 解码 `data:<mime>;base64,<payload>`，供 macOS ImageIO/CGImage 读取本地图片。
pub(crate) fn decode_data_url(data_url: &str) -> Option<(String, Vec<u8>)> {
    let rest = data_url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().ends_with(";base64") {
        return None;
    }
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    for b in payload.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            break;
        }
        let v = b64_val(b)?;
        buf[n] = v;
        n += 1;
        if n == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
            out.push((buf[2] << 6) | buf[3]);
            n = 0;
        }
    }
    match n {
        2 => out.push((buf[0] << 2) | (buf[1] >> 4)),
        3 => {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
        }
        1 => return None,
        _ => {}
    }
    Some((mime, out))
}

pub(crate) fn check_page_limit(pages: usize) -> Result<(), String> {
    if pages == 0 {
        return Err(crate::i18n::t("生成的 PDF 没有有效页面").to_string());
    }
    if pages > MAX_PAGES {
        return Err(format!(
            "文档页数 {pages} 超过 A4 PDF 导出上限 {MAX_PAGES} 页"
        ));
    }
    Ok(())
}
