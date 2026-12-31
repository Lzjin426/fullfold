use super::*;
use super::palette::{
    CODE_BG, INLINE_CODE_BG, NOTE_BG, NOTE_BORDER, PAPER_WHITE, PRINT_BODY, PRINT_CAPTION,
    PRINT_CODE, PRINT_FOOTER, PRINT_LINK, PRINT_MISSING, PRINT_MUTED, PRINT_NOTE, PRINT_QUOTE,
    PRINT_TITLE, TABLE_BORDER, TABLE_HEAD_BG, VIDEO_BG,
};

pub(super) fn format_date(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let date = trimmed.split(['T', ' ']).next().unwrap_or(trimmed);
    let parts: Vec<&str> = date.split(['-', '/']).collect();
    if parts.len() >= 3
        && parts[..3].iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        let year = parts[0];
        let month = parts[1].trim_start_matches('0');
        let day = parts[2].trim_start_matches('0');
        return format!("{year} 年 {month} 月 {day} 日");
    }
    trimmed.to_string()
}

/// 归一化 Markdown 图片目标：去 `< >`、查询串与 `./`，统一 `/`。
pub(crate) fn normalize_image_dest(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    s = s
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .map(str::trim)
        .or_else(|| s.split_once(char::is_whitespace).map(|(h, _)| h.trim()))
        .unwrap_or(s);
    s = s.split('#').next().unwrap_or(s).split('?').next().unwrap_or(s);
    let normalized = percent_decode(s).replace('\\', "/");
    let rel = normalized.strip_prefix("./").unwrap_or(&normalized);
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() {
        return None;
    }
    Some(rel.to_string())
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b[2] & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(super) fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(super) fn css_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// 轻色下划线：取 8 色板浅色实底横线向白色提亮 45%，打印清晰且不压字。
pub(super) fn underline_hex(light_line: u32) -> String {
    let mix = |channel: u32| -> u32 {
        ((channel as f32 * 0.55 + 255.0 * 0.45).round() as u32).min(255)
    };
    let r = mix((light_line >> 16) & 0xFF);
    let g = mix((light_line >> 8) & 0xFF);
    let b = mix(light_line & 0xFF);
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(super) fn body_font_stack(preset: &str, resolved: Option<&str>) -> String {
    let mut families: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        let name = name.trim();
        if !name.is_empty() && !families.iter().any(|f| f == name) {
            families.push(name.to_string());
        }
    };
    if let Some(family) = resolved {
        push(family);
    }
    let candidates: &[&str] = match preset {
        "serif" => &[
            "SimSun",
            "宋体",
            "NSimSun",
            "Songti SC",
            "STSong",
            "Noto Serif CJK SC",
            "serif",
        ],
        "kai" => &["KaiTi", "楷体", "STKaiti", "Kaiti SC", "serif"],
        "round" => &["YouYuan", "幼圆", "Yuanti SC", "STYuanti", "sans-serif"],
        _ => &[
            "PingFang SC",
            "Microsoft YaHei",
            "Segoe UI",
            "Helvetica Neue",
            "sans-serif",
        ],
    };
    for name in candidates {
        push(name);
    }
    families
        .into_iter()
        .map(|name| match name.as_str() {
            "serif" | "sans-serif" | "monospace" => name,
            _ => format!("\"{}\"", css_string(&name)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// 供 HTML/CSS 导出使用的打印调色板 CSS（与 macOS 原生共用 `palette` 常量）。
pub(super) fn page_css() -> String {
    let mut css = PAGE_CSS.to_string();
    let tokens = [
        ("__PRINT_BODY__", PRINT_BODY),
        ("__PRINT_TITLE__", PRINT_TITLE),
        ("__PRINT_MUTED__", PRINT_MUTED),
        ("__PRINT_FOOTER__", PRINT_FOOTER),
        ("__PRINT_LINK__", PRINT_LINK),
        ("__PRINT_MISSING__", PRINT_MISSING),
        ("__PRINT_CAPTION__", PRINT_CAPTION),
        ("__PRINT_QUOTE__", PRINT_QUOTE),
        ("__PRINT_CODE__", PRINT_CODE),
        ("__PRINT_NOTE__", PRINT_NOTE),
        ("__PAPER_WHITE__", PAPER_WHITE),
        ("__NOTE_BG__", NOTE_BG),
        ("__NOTE_BORDER__", NOTE_BORDER),
        ("__CODE_BG__", CODE_BG),
        ("__INLINE_CODE_BG__", INLINE_CODE_BG),
        ("__TABLE_BORDER__", TABLE_BORDER),
        ("__TABLE_HEAD_BG__", TABLE_HEAD_BG),
        ("__VIDEO_BG__", VIDEO_BG),
    ];
    for (token, color) in tokens {
        css = css.replace(token, &color.css_hex());
    }
    css
}

pub(super) const PAGE_CSS: &str = r#"
@page {
  size: A4;
  margin: 22mm 28mm 20mm 28mm;
  @bottom-left {
    content: "__DOMAIN__";
    font-family: "Helvetica Neue", "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
    font-size: 9pt;
    color: __PRINT_FOOTER__;
    vertical-align: top;
  }
  @bottom-right {
    content: counter(page) " / " counter(pages);
    font-family: "Helvetica Neue", "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
    font-size: 9pt;
    color: __PRINT_FOOTER__;
    vertical-align: top;
  }
}
html, body { color-scheme: light; margin: 0; padding: 0; background: __PAPER_WHITE__; }
body {
  color: __PRINT_BODY__;
  font-family: __BODY_FONT__;
  font-size: 12pt;
  line-height: 22pt;
  -webkit-print-color-adjust: exact;
  print-color-adjust: exact;
}
.eyebrow {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 9pt;
  line-height: 14pt;
  color: __PRINT_MUTED__;
  letter-spacing: 0.04em;
  margin: 0 0 9pt;
}
h1.doc-title {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 26pt;
  line-height: 1.35;
  font-weight: 600;
  color: __PRINT_TITLE__;
  margin: 0 0 8pt;
  letter-spacing: 0.01em;
}
.meta {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 9pt;
  line-height: 14pt;
  color: __PRINT_MUTED__;
  margin: 0 0 13pt;
}
.note-block {
  border-left: 2pt solid __NOTE_BORDER__;
  background: __NOTE_BG__;
  padding: 7pt 10pt;
  margin: 0 0 13pt;
  font-size: 11pt;
  line-height: 19pt;
  color: __PRINT_NOTE__;
}
.note-label {
  font-family: "PingFang SC", "Microsoft YaHei", sans-serif;
  font-size: 8.5pt;
  color: __PRINT_MUTED__;
  margin-bottom: 3pt;
}
p { margin: 0 0 10pt; text-align: justify; text-justify: inter-ideograph; orphans: 2; widows: 2; }
h1, h2, h3, h4 {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-weight: 600;
  color: __PRINT_TITLE__;
  break-after: avoid;
  page-break-after: avoid;
}
h2 { font-size: 15pt; line-height: 1.5; margin: 18pt 0 9pt; }
h3 { font-size: 13.5pt; line-height: 1.5; margin: 15pt 0 7pt; }
h4 { font-size: 12.5pt; line-height: 1.5; margin: 12pt 0 6pt; }
figure {
  margin: 0 0 19pt;
  break-inside: avoid;
  page-break-inside: avoid;
}
figure img { display: block; border-radius: 2pt; }
figure img.landscape { width: 100%; height: auto; max-height: 430pt; object-fit: contain; }
figure img.portrait {
  width: auto;
  max-width: 100%;
  max-height: 265pt;
  height: auto;
  margin: 0 auto;
}
figcaption {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 9pt;
  line-height: 13pt;
  color: __PRINT_CAPTION__;
  margin-top: 7pt;
}
figure.portrait figcaption { text-align: center; }
.inline-img { max-width: 100%; height: auto; border-radius: 2pt; }
.img-missing {
  font-family: "PingFang SC", "Microsoft YaHei", sans-serif;
  font-size: 9pt;
  color: __PRINT_MISSING__;
  margin: 8pt 0;
}
pre {
  background: __CODE_BG__;
  border-radius: 4pt;
  padding: 10pt 11pt;
  margin: 8pt 0 15pt;
  font-family: "Menlo", "Consolas", "Cascadia Mono", "Courier New", monospace;
  font-size: 10pt;
  line-height: 16pt;
  color: __PRINT_CODE__;
  white-space: pre-wrap;
  word-break: break-word;
  overflow-wrap: anywhere;
  break-inside: avoid;
  page-break-inside: avoid;
}
pre code { font-family: inherit; font-size: inherit; background: transparent; padding: 0; color: inherit; }
code {
  font-family: "Menlo", "Consolas", "Cascadia Mono", monospace;
  font-size: 0.92em;
  background: __INLINE_CODE_BG__;
  border-radius: 2pt;
  padding: 0.5pt 2.5pt;
  color: __PRINT_CODE__;
}
blockquote {
  margin: 10pt 0 12pt;
  padding: 2pt 0 2pt 12pt;
  border-left: 2pt solid __NOTE_BORDER__;
  color: __PRINT_QUOTE__;
}
ul, ol { margin: 0 0 10pt; padding-left: 20pt; }
li { margin: 0 0 4pt; }
table {
  width: 100%;
  border-collapse: collapse;
  margin: 8pt 0 14pt;
  font-size: 10.5pt;
  line-height: 1.6;
  break-inside: avoid;
  page-break-inside: avoid;
}
th, td { border: 0.6pt solid __TABLE_BORDER__; padding: 5pt 7pt; text-align: left; vertical-align: top; }
th { background: __TABLE_HEAD_BG__; font-weight: 600; }
a { color: __PRINT_LINK__; text-decoration: none; }
hr { border: 0; border-top: 0.6pt solid __TABLE_BORDER__; margin: 14pt 0; }
.hl {
  text-decoration-line: underline;
  text-decoration-thickness: 0.6pt;
  text-underline-offset: 3pt;
  text-decoration-skip-ink: none;
}
__HL_CLASSES__
.math { font-family: "Cambria Math", "STIX Two Math", "Times New Roman", serif; }
.video-card {
  margin: 0 0 16pt;
  padding: 10pt 11pt 9pt;
  border: 0.6pt solid __TABLE_BORDER__;
  border-radius: 4pt;
  background: __VIDEO_BG__;
  break-inside: avoid;
  page-break-inside: avoid;
  text-align: center;
}
.video-card img {
  display: block;
  max-width: 100%;
  max-height: 265pt;
  width: auto;
  height: auto;
  margin: 0 auto 8pt;
  border-radius: 2pt;
}
.video-card .video-caption {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 9pt;
  line-height: 14pt;
  color: __PRINT_CAPTION__;
  word-break: break-all;
  overflow-wrap: anywhere;
}
.video-card .video-caption a { color: __PRINT_LINK__; text-decoration: underline; }
.embed-placeholder { color: __PRINT_MISSING__; font-size: 10pt; }
.summary { break-before: page; page-break-before: always; }
.summary h1 {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 26pt;
  line-height: 1.35;
  font-weight: 600;
  color: __PRINT_TITLE__;
  margin: 0 0 8pt;
}
.summary .meta { margin-bottom: 30pt; }
.hl-item { margin: 0 0 28pt; break-inside: avoid; page-break-inside: avoid; }
.hl-head {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 12pt;
  line-height: 20pt;
  color: __PRINT_BODY__;
  margin-bottom: 13pt;
}
.hl-num { display: inline-block; width: 24pt; color: __PRINT_MUTED__; }
.hl-label { font-weight: 500; }
.hl-quote {
  font-size: 14pt;
  line-height: 24pt;
  color: __PRINT_BODY__;
  text-decoration-line: underline;
  text-decoration-thickness: 0.6pt;
  text-underline-offset: 3.5pt;
  text-decoration-skip-ink: none;
  margin: 0 0 9pt;
}
.hl-note { font-size: 12pt; line-height: 22pt; color: __PRINT_BODY__; margin: 0 0 16pt; }
.hl-meta {
  font-family: "PingFang SC", "Microsoft YaHei", "Helvetica Neue", sans-serif;
  font-size: 9pt;
  line-height: 14pt;
  color: __PRINT_MUTED__;
}
"#;
