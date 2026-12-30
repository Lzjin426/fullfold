//! 原生 A4 PDF 排版共享常量与纯逻辑：尺寸/颜色/字体选择/分页拆分/页脚/图片适配。
//! 不依赖 CoreGraphics/CoreText，Windows 单测可直接覆盖。

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::{source_domain, PdfImageAsset};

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
/// 内容区在 PDF 页内的绝对顶边/底边（top-down 坐标）；排版内部使用 0..CONTENT_H，
/// 绘制时统一通过 `content_page_top` 平移到 [MARGIN_TOP, MARGIN_TOP + CONTENT_H]。
pub(crate) const CONTENT_TOP: f64 = MARGIN_TOP;
pub(crate) const CONTENT_BOTTOM: f64 = MARGIN_TOP + CONTENT_H;
pub(crate) const FOOTER_SIZE: f64 = 9.0;
/// 页脚基线距 PDF 页底（下边距 20mm≈56.69pt 内，约 30pt）。
pub(crate) const FOOTER_BASELINE_Y: f64 = 30.0;
pub(crate) const MAX_PAGES: usize = crate::platform::pdf::PDF_MAX_PAGES;
pub(crate) const EXPORT_TIMEOUT_SECS: u64 = crate::platform::pdf::PDF_EXPORT_TIMEOUT_SECS;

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
/// 边界：当前只覆盖系统预设 PingFang/Songti/Kaiti/Yuanti + Menlo，尚未接入
/// 下载/导入自定义字体文件（未来需 CTFontManager 注册并按字体文件加载）；未知字族回退预设。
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

/// 内容区局部 top（0 = 内容区顶部）到 PDF 页内 top-down 坐标的唯一平移入口。
pub(crate) fn content_page_top(local_top: f64) -> f64 {
    MARGIN_TOP + local_top
}

/// 各正文预设对应的 CoreText 家族校验关键字（用于拒绝 CTFontCreateWithName 静默回退）。
pub(crate) fn body_font_family_keyword(choice: BodyFontChoice) -> &'static str {
    match choice {
        BodyFontChoice::Sans => "pingfang",
        BodyFontChoice::Serif => "songti",
        BodyFontChoice::Kai => "kaiti",
        BodyFontChoice::Round => "yuanti",
    }
}

/// 正文字体候选：首项为期望字重，其后为同家族可用字重回退（避免回退到 Helvetica/PingFang）。
pub(crate) fn body_postscript_candidates(
    choice: BodyFontChoice,
    bold: bool,
    _italic: bool,
) -> &'static [&'static str] {
    match (choice, bold) {
        (BodyFontChoice::Serif, true) => &["STSongti-SC-Bold", "STSongti-SC-Regular"],
        (BodyFontChoice::Serif, false) => &["STSongti-SC-Regular", "STSongti-SC-Bold"],
        (BodyFontChoice::Kai, true) => &["STKaitiSC-Bold", "STKaitiSC-Regular"],
        (BodyFontChoice::Kai, false) => &["STKaitiSC-Regular", "STKaitiSC-Bold"],
        (BodyFontChoice::Round, true) => &["STYuanti-SC-Bold", "STYuanti-SC-Regular"],
        (BodyFontChoice::Round, false) => &["STYuanti-SC-Regular", "STYuanti-SC-Bold"],
        (BodyFontChoice::Sans, true) => &[
            "PingFangSC-Semibold",
            "PingFangSC-Medium",
            "PingFangSC-Regular",
        ],
        (BodyFontChoice::Sans, false) => &[
            "PingFangSC-Regular",
            "PingFangSC-Medium",
            "PingFangSC-Semibold",
        ],
    }
}

pub(crate) fn body_postscript(choice: BodyFontChoice, bold: bool, italic: bool) -> &'static str {
    body_postscript_candidates(choice, bold, italic)[0]
}

pub(crate) fn ui_postscript_candidates(weight: u16) -> &'static [&'static str] {
    match weight {
        600 => &[
            "PingFangSC-Semibold",
            "PingFangSC-Medium",
            "PingFangSC-Regular",
        ],
        500 => &[
            "PingFangSC-Medium",
            "PingFangSC-Semibold",
            "PingFangSC-Regular",
        ],
        _ => &[
            "PingFangSC-Regular",
            "PingFangSC-Medium",
            "PingFangSC-Semibold",
        ],
    }
}

pub(crate) fn ui_postscript(weight: u16) -> &'static str {
    ui_postscript_candidates(weight)[0]
}

pub(crate) fn mono_postscript_candidates(bold: bool) -> &'static [&'static str] {
    if bold {
        &["Menlo-Bold", "Menlo-Regular"]
    } else {
        &["Menlo-Regular", "Menlo-Bold"]
    }
}

pub(crate) fn mono_postscript(bold: bool) -> &'static str {
    mono_postscript_candidates(bold)[0]
}

fn normalize_font_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// 校验 CTFont 实际返回的 PostScript/家族名确实属于期望字体家族。
pub(crate) fn font_name_matches_family(
    postscript: &str,
    family: &str,
    expected_family_keyword: &str,
) -> bool {
    let expected = normalize_font_name(expected_family_keyword);
    !expected.is_empty()
        && (normalize_font_name(postscript).contains(&expected)
            || normalize_font_name(family).contains(&expected))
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

pub(crate) fn should_attempt_tight(
    elapsed: Duration,
    timeout_secs: u64,
    reserve_secs: u64,
) -> bool {
    elapsed + Duration::from_secs(reserve_secs) < Duration::from_secs(timeout_secs)
}

/// 写入阶段硬上限判定：当前已写字节 + 本次回调字节不得超过 max_bytes。
pub(crate) fn bounded_write_fits(written: usize, incoming: usize, max_bytes: usize) -> bool {
    written.checked_add(incoming).is_some_and(|total| total <= max_bytes)
}

/// 表格单行按内容行拆页：返回每个分块的 (起始行, 行数)，覆盖全部行不丢内容。
pub(crate) fn split_row_lines(total_lines: usize, max_lines_per_page: usize) -> Vec<(usize, usize)> {
    if total_lines == 0 {
        return Vec::new();
    }
    let per = max_lines_per_page.max(1);
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < total_lines {
        let take = (total_lines - start).min(per);
        chunks.push((start, take));
        start += take;
    }
    chunks
}

pub(crate) fn figure_needs_split(img_h: f64, caption_h: f64, content_h: f64) -> bool {
    img_h + caption_h > content_h + 0.01
}

pub(crate) fn video_card_needs_split(poster_total_h: f64, caption_h: f64, content_h: f64) -> bool {
    poster_total_h + caption_h + 19.0 > content_h + 0.01
}

pub(crate) fn data_url_decoded_len(data_url: &str) -> Option<usize> {
    let rest = data_url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().ends_with(";base64") {
        return None;
    }
    let mut chars = 0usize;
    for b in payload.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            break;
        }
        b64_val(b)?;
        chars += 1;
    }
    match chars % 4 {
        0 => Some(chars / 4 * 3),
        2 => Some(chars / 4 * 3 + 1),
        3 => Some(chars / 4 * 3 + 2),
        _ => None,
    }
}

/// 解析前图片素材预预算：按唯一 data URL 统计解码后字节，超限在布局/绘制前拒绝。
pub(crate) fn prepare_image_budget(
    images: &HashMap<String, PdfImageAsset>,
    max_bytes: usize,
) -> Result<usize, String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut total = 0usize;
    for asset in images.values() {
        if !seen.insert(asset.data_url.as_str()) {
            continue;
        }
        let len = data_url_decoded_len(&asset.data_url)
            .ok_or_else(|| "PDF 图片数据格式无效".to_string())?;
        total = total.saturating_add(len);
        if total > max_bytes {
            return Err(format!(
                "PDF 图片素材总大小超过上限（{} MB），已取消导出",
                max_bytes / (1024 * 1024)
            ));
        }
    }
    Ok(total)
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
