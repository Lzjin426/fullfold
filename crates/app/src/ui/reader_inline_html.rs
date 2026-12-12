//! 行内 HTML 语义标签（sup/sub/kbd/small）的渲染层支持。
//!
//! TextView 的 Markdown 行内 HTML 只认 strong/em/u/s/del/strike/mark，其余标签
//! 连同回声一律丢弃。这里在展示串上把成对的这四个标签改写成「载体图片」
//! （`![⟨mark⟩kind:hex](#)`），再由 [`InlineHtmlPlugin`] 认领渲染成真正的
//! 上标 / 下标 / 键帽芯片 / 小字，字号与基线偏移按正文上下文计算。
//!
//! 载体 alt 用十六进制保存内容，避开 Markdown alt 的转义规则；真实正文里
//! 出现 U+E000 私有区字符的概率可以忽略。改写只发生在行内文本上：围栏代码块、
//! 行内代码与 HTML 块（details/summary 等整块原样交给块级渲染）都不触碰。

use std::ops::Range;

use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast,
};
use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

use crate::palette::RADIUS_CHIP;

/// 行内标签载体的扩展名。
pub(crate) const INLINE_HTML_NAME: &str = "fullfold-inline-html";

/// 载体 alt 前缀：U+E000 私有区字符 + 标签名 + ASCII 冒号。
const CARRIER_MARK: char = '\u{E000}';

/// 一段行内 HTML 改写：原文区间与替换文本。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineHtmlRewrite {
    pub src: Range<usize>,
    pub replacement: String,
}

/// sup/sub/kbd/small 之一，决定渲染样式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineTagKind {
    Sup,
    Sub,
    Kbd,
    Small,
}

impl InlineTagKind {
    fn name(self) -> &'static str {
        match self {
            Self::Sup => "sup",
            Self::Sub => "sub",
            Self::Kbd => "kbd",
            Self::Small => "small",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "sup" => Some(Self::Sup),
            "sub" => Some(Self::Sub),
            "kbd" => Some(Self::Kbd),
            "small" => Some(Self::Small),
            _ => None,
        }
    }
}

/// 载体 alt 的解码结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Carrier {
    pub kind: InlineTagKind,
    pub text: String,
}

/// 该 alt 是否是行内标签载体（图片段落的居中/版位插件据此让出认领权）。
pub(crate) fn is_carrier_alt(alt: &str) -> bool {
    alt.starts_with(CARRIER_MARK)
}

/// 编码载体 alt：`⟨mark⟩kind:hex`。
fn encode_carrier_alt(kind: InlineTagKind, text: &str) -> String {
    let mut alt = String::with_capacity(8 + text.len() * 2);
    alt.push(CARRIER_MARK);
    alt.push_str(kind.name());
    alt.push(':');
    for byte in text.as_bytes() {
        alt.push_str(&format!("{byte:02x}"));
    }
    alt
}

/// 解码载体 alt；不是载体或格式损坏返回 `None`。
pub(crate) fn decode_carrier_alt(alt: &str) -> Option<Carrier> {
    let rest = alt.strip_prefix(CARRIER_MARK)?;
    let (kind, hex) = rest.split_once(':')?;
    let kind = InlineTagKind::from_name(kind)?;
    if hex.is_empty() || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    let raw = hex.as_bytes();
    for pair in raw.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        bytes.push((hi * 16 + lo) as u8);
    }
    Some(Carrier {
        kind,
        text: String::from_utf8(bytes).ok()?,
    })
}

/// `<sup>x</sup>` 这类内容极短，超过这个字节数就不接管（保持原样文本），
/// 避免把异常的长片段变成不可断行的原子元素。
const MAX_INLINE_TAG_CONTENT: usize = 96;

/// 扫描 Markdown 原文，收集 sup/sub/kbd/small 成对标签的改写。
///
/// 跳过围栏代码块（含引用块内的围栏）、行内代码、缩进代码与 HTML 块：
/// 那些位置的标签是字面内容。pre/script/style/textarea 块忽略空行，
/// 一直保持到闭合标签为止。
pub(crate) fn inline_html_rewrites(source: &str) -> Vec<InlineHtmlRewrite> {
    let mut out = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut raw_html = false;
    let mut raw_until: Option<&'static str> = None;
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let body = body.strip_suffix('\r').unwrap_or(body);
        let trimmed = body.trim_start_matches([' ', '\t']);
        // 引用前缀剥离后的视图：围栏/HTML 块判定要穿透 `> `，改写仍按原文偏移。
        let qtrim = strip_quote_prefix(trimmed);
        if let Some((marker, len)) = fence {
            if fence_run(qtrim).is_some_and(|(m, l)| m == marker && l >= len) {
                fence = None;
            }
            offset += line.len();
            continue;
        }
        if let Some(run) = fence_run(qtrim) {
            fence = Some(run);
            offset += line.len();
            continue;
        }
        if let Some(close_tag) = raw_until {
            if qtrim.to_ascii_lowercase().contains(close_tag) {
                raw_until = None;
            }
            offset += line.len();
            continue;
        }
        if raw_html {
            if qtrim.is_empty() {
                raw_html = false;
            }
            offset += line.len();
            continue;
        }
        if let Some(close_tag) = raw_text_block_start(qtrim) {
            raw_until = Some(close_tag);
            offset += line.len();
            continue;
        }
        if starts_raw_html_block(qtrim) {
            raw_html = true;
            offset += line.len();
            continue;
        }
        // 4 空格缩进代码块：字面标签，不改写（嵌套列表里的深缩进行会一并跳过，
        // 属保守近似——宁可少渲染，绝不把载体写进代码内容）。
        if body.starts_with("    ")
            || body.starts_with('\t')
            || qtrim.starts_with("    ")
            || qtrim.starts_with('\t')
        {
            offset += line.len();
            continue;
        }
        scan_line(body, offset, &mut out);
        offset += line.len();
    }
    out
}

/// 围栏代码块起始/结束标记：三个以上同种反引号或波浪号。
fn fence_run(trimmed: &str) -> Option<(u8, usize)> {
    let bytes = trimmed.as_bytes();
    let marker = *bytes.first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = bytes.iter().take_while(|b| **b == marker).count();
    (len >= 3).then_some((marker, len))
}

/// 剥掉行首引用标记（`>` 及其后至多一个空格，可嵌套），围栏与 HTML 块判定
/// 需要穿透引用前缀；每个 `>` 后只吃一个空格，保住引用内的缩进代码语义。
fn strip_quote_prefix(mut s: &str) -> &str {
    loop {
        let Some(rest) = s.strip_prefix('>') else {
            return s;
        };
        s = rest.strip_prefix(' ').unwrap_or(rest);
    }
}

/// pre/script/style/textarea 属于忽略空行的原始文本块，返回其闭合标签。
fn raw_text_block_start(qtrim: &str) -> Option<&'static str> {
    const RAW_TEXT: [(&str, &str); 4] = [
        ("pre", "</pre>"),
        ("script", "</script>"),
        ("style", "</style>"),
        ("textarea", "</textarea>"),
    ];
    let lower = qtrim.to_ascii_lowercase();
    let rest = lower.strip_prefix('<')?;
    for (name, close) in RAW_TEXT {
        let Some(after) = rest.strip_prefix(name) else {
            continue;
        };
        // 标签名后必须是空白、`>`、`/` 或行尾，避免把 <prefix> 误判成 pre。
        if after
            .chars()
            .next()
            .is_none_or(|c| matches!(c, ' ' | '\t' | '>' | '/'))
        {
            return Some(close);
        }
    }
    None
}

/// CommonMark 6/7 类 HTML 块的常见开头：整块原样保留，不参与行内改写。
fn starts_raw_html_block(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<!--") || lower.starts_with("<?") || lower.starts_with("<!") {
        return true;
    }
    let Some(rest) = lower.strip_prefix('<') else {
        return false;
    };
    // 单独成行的完整开/闭标签（7 类块）：`<video src=…>`、`</video>` 等。
    if rest.starts_with('/') {
        let name: String = rest[1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let after = &rest[1 + name.len()..];
        return !name.is_empty() && after.trim().eq(">");
    }
    let name_len = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).count();
    let name = &rest[..name_len];
    if name.is_empty() {
        return false;
    }
    // 6 类块标签：起始行按下不表，直到空行；其中 details/summary 最常出现。
    const BLOCK_TAGS: &[&str] = &[
        "address", "article", "aside", "base", "basefont", "blockquote", "body", "caption",
        "center", "col", "colgroup", "dd", "details", "dialog", "dir", "div", "dl", "dt",
        "fieldset", "figcaption", "figure", "footer", "form", "frame", "frameset", "h1", "h2",
        "h3", "h4", "h5", "h6", "head", "header", "hr", "html", "iframe", "legend", "li", "link",
        "main", "menu", "menuitem", "nav", "noframes", "ol", "optgroup", "option", "p", "param",
        "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "title", "tr",
        "track", "ul", "video",
    ];
    BLOCK_TAGS.contains(&name)
}

/// 扫描一行里成对的 sup/sub/kbd/small 标签；`base` 是该行在全文中的字节偏移。
fn scan_line(line: &str, base: usize, out: &mut Vec<InlineHtmlRewrite>) {
    let code = inline_code_ranges(line);
    let lower = line.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(ix) = lower[cursor..].find('<') {
        let at = cursor + ix;
        cursor = at + 1;
        if in_ranges(&code, at) {
            continue;
        }
        let Some((kind, open_end)) = match_open_tag(&lower, at) else {
            continue;
        };
        let close_marker = format!("</{}>", kind.name());
        let Some(close_rel) = lower[open_end..].find(&close_marker) else {
            continue;
        };
        let close_at = open_end + close_rel;
        if in_ranges(&code, close_at) {
            continue;
        }
        let content = &line[open_end..close_at];
        if content.contains('\n') {
            continue;
        }
        let text = plain_text(content);
        if text.is_empty() || text.len() > MAX_INLINE_TAG_CONTENT {
            continue;
        }
        let src_end = close_at + close_marker.len();
        out.push(InlineHtmlRewrite {
            src: (base + at)..(base + src_end),
            replacement: format!("![{}](#)", encode_carrier_alt(kind, &text)),
        });
        cursor = src_end;
    }
}

/// 匹配 `<sup ...>` 这类开标签，返回标签种类与 `>` 之后的字节下标。
fn match_open_tag(lower: &str, at: usize) -> Option<(InlineTagKind, usize)> {
    let rest = &lower[at + 1..];
    for kind in [
        InlineTagKind::Sup,
        InlineTagKind::Sub,
        InlineTagKind::Kbd,
        InlineTagKind::Small,
    ] {
        let name = kind.name();
        let Some(after) = rest.strip_prefix(name) else {
            continue;
        };
        let next = after.as_bytes().first().copied();
        if next.is_some_and(|b| b != b'>' && b != b'/' && !b.is_ascii_whitespace()) {
            continue;
        }
        // 开标签一直到 `>`；属性里带引号字符串时按引号跳过，避免截断。
        let mut quote: Option<u8> = None;
        for (ix, byte) in after.bytes().enumerate() {
            match (quote, byte) {
                (None, b'"') | (None, b'\'') => quote = Some(byte),
                (Some(q), b) if b == q => quote = None,
                (None, b'>') => return Some((kind, at + 1 + name.len() + ix + 1)),
                _ => {}
            }
        }
        return None;
    }
    None
}

/// 行内代码区间：反引号串按「同长度串配对」处理，与 CommonMark 一致。
fn inline_code_ranges(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut ranges = Vec::new();
    let mut ix = 0usize;
    while ix < bytes.len() {
        if bytes[ix] != b'`' {
            ix += 1;
            continue;
        }
        let run = bytes[ix..].iter().take_while(|b| **b == b'`').count();
        let mut probe = ix + run;
        let mut closed = None;
        while probe < bytes.len() {
            if bytes[probe] == b'`' {
                let closing = bytes[probe..].iter().take_while(|b| **b == b'`').count();
                if closing == run {
                    closed = Some(probe + closing);
                    break;
                }
                probe += closing;
                continue;
            }
            probe += 1;
        }
        match closed {
            Some(end) => {
                ranges.push(ix..end);
                ix = end;
            }
            None => break,
        }
    }
    ranges
}

fn in_ranges(ranges: &[Range<usize>], at: usize) -> bool {
    ranges.iter().any(|r| r.start <= at && at < r.end)
}

/// 标签内容归一：去掉嵌套标签、解常见实体、折叠空白。
pub(crate) fn plain_text(content: &str) -> String {
    let stripped = strip_tags(content);
    let decoded = decode_entities(&stripped);
    let mut out = String::with_capacity(decoded.len());
    let mut space = false;
    for ch in decoded.chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(ch);
    }
    out
}

fn strip_tags(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        match after.find('>') {
            Some(close) => rest = &after[close + 1..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// 常见命名实体 + 十进制/十六进制数字实体。
fn decode_entities(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(end) = after.find(';').filter(|end| *end <= 12) else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let name = &after[1..end];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{00A0}'),
            _ => {
                let code = name.strip_prefix('#').and_then(|digits| {
                    if let Some(hex) = digits.strip_prefix(['x', 'X']) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        digits.parse::<u32>().ok()
                    }
                });
                code.and_then(char::from_u32)
            }
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 认领载体图片并渲染成行内元素的插件。
pub(crate) struct InlineHtmlPlugin;

impl MarkdownPlugin for InlineHtmlPlugin {
    fn name(&self) -> &str {
        INLINE_HTML_NAME
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        _cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Image(image) = node else {
            return None;
        };
        if image.url != "#" {
            return None;
        }
        let carrier = decode_carrier_alt(&image.alt)?;
        Some(
            MarkdownNode::new(INLINE_HTML_NAME, carrier.clone())
                .text(carrier.text.clone())
                .markdown(carrier.text.clone()),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let carrier = node.data::<Carrier>()?;
        let font_px = f32::from(context.font_size()).max(6.);
        let color = context.text_style().color;
        let theme = cx.theme();
        let (family, size, text_color, baseline) = match carrier.kind {
            InlineTagKind::Sup => (
                None,
                font_px * 0.72,
                color,
                // 抬到正文基线之上约 1/3 字号。
                Some(px(font_px * 0.92)),
            ),
            InlineTagKind::Sub => (
                None,
                font_px * 0.72,
                color,
                // 压到正文基线之下。
                Some(px(font_px * 0.42)),
            ),
            InlineTagKind::Small => (None, font_px * 0.82, color.opacity(0.78), None),
            InlineTagKind::Kbd => (
                Some(theme.mono_font_family.clone()),
                font_px * 0.85,
                color,
                None,
            ),
        };
        let mut element = div()
            .flex_shrink_0()
            .text_size(px(size))
            .line_height(relative(1.25))
            .text_color(text_color)
            .child(carrier.text.clone());
        if let Some(family) = family {
            element = element.font_family(family);
        }
        if carrier.kind == InlineTagKind::Kbd {
            // 键帽芯片与行内代码同款：主题 accent 底 + 1px 边框 + 小圆角 + 内边距。
            element = element
                .px(px(4.))
                .py(px(0.5))
                .rounded(px((RADIUS_CHIP - 2.0).max(3.0)))
                .bg(theme.accent)
                .border_1()
                .border_color(theme.border);
        }
        let mut el = InlineElement::new(element);
        if let Some(baseline) = baseline {
            el = el.with_baseline(baseline);
        }
        Some(el)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace(source: &str) -> String {
        let mut out = String::with_capacity(source.len());
        let mut last = 0usize;
        for edit in inline_html_rewrites(source) {
            out.push_str(&source[last..edit.src.start]);
            out.push_str(&edit.replacement);
            last = edit.src.end;
        }
        out.push_str(&source[last..]);
        out
    }

    #[::core::prelude::v1::test]
    fn pairs_are_rewritten_into_carriers() {
        let got = replace("水 H<sub>2</sub>O 与 m<sup>2</sup>，按 <kbd>Ctrl+V</kbd> 粘贴。");
        assert_eq!(got.matches("](#)").count(), 3, "{got}");
        assert!(!got.contains("<sup>") && !got.contains("<kbd>"), "{got}");
        let carrier = decode_carrier_alt(&format!("{}sub:32", CARRIER_MARK)).unwrap();
        assert_eq!(carrier.kind, InlineTagKind::Sub);
        assert_eq!(carrier.text, "2");
    }

    #[::core::prelude::v1::test]
    fn attributes_and_entities_are_handled() {
        let got = replace("x<sup class=\"a\">a&amp;b</sup>y");
        let start = got.find("![").unwrap();
        let alt = &got[start + 2..got.find("](#)").unwrap()];
        let carrier = decode_carrier_alt(alt).unwrap();
        assert_eq!(carrier.text, "a&b");
    }

    #[::core::prelude::v1::test]
    fn code_fences_inline_code_and_html_blocks_are_untouched() {
        let source = concat!(
            "```html\n<p>m<sup>2</sup></p>\n```\n\n",
            "行内示例 `<sup>x</sup>` 不动。\n\n",
            "<details>\n<summary>t</summary>\nm<sup>2</sup>\n</details>\n\n",
            "    缩进代码 <sup>x</sup> 不动\n\t制表代码 <kbd>y</kbd> 不动\n",
        );
        assert!(inline_html_rewrites(source).is_empty(), "{source}");
    }

    #[::core::prelude::v1::test]
    fn raw_text_blocks_span_blank_lines_until_close_tag() {
        // pre/script/style/textarea 忽略空行：块内（含空行之后）的标签都是字面内容。
        let source = concat!(
            "<pre>\nm<sup>2</sup>\n\n<kbd>Ctrl</kbd>\n</pre>\n\n",
            "<script>\nif (a < b) <sup>x</sup>\n</script>\n",
        );
        assert!(inline_html_rewrites(source).is_empty(), "{source}");
    }

    #[::core::prelude::v1::test]
    fn quoted_fences_skip_but_quoted_inline_tags_still_rewrite() {
        let fenced = "> ```html\n> <p>m<sup>2</sup></p>\n> ```\n";
        assert!(inline_html_rewrites(fenced).is_empty(), "{fenced}");
        let got = replace("> 按 <kbd>Ctrl</kbd> 打开\n");
        assert_eq!(got.matches("](#)").count(), 1, "{got}");
        assert!(got.contains("> 按 "), "引用前缀保留: {got}");
    }

    #[::core::prelude::v1::test]
    fn unbalanced_or_oversized_tags_stay_literal() {
        assert!(inline_html_rewrites("残缺 <sup>2 无闭合").is_empty());
        let long = "x".repeat(MAX_INLINE_TAG_CONTENT + 1);
        assert!(inline_html_rewrites(&format!("<sup>{long}</sup>")).is_empty());
        assert!(inline_html_rewrites("<super>2</super>").is_empty());
    }

    #[::core::prelude::v1::test]
    fn nested_markup_is_stripped_to_text() {
        let got = replace("<sup><b>2</b></sup>");
        let start = got.find("![").unwrap();
        let alt = &got[start + 2..got.find("](#)").unwrap()];
        assert_eq!(decode_carrier_alt(alt).unwrap().text, "2");
    }

    #[::core::prelude::v1::test]
    fn carrier_round_trips_unicode() {
        let alt = encode_carrier_alt(InlineTagKind::Sup, "中文²");
        let carrier = decode_carrier_alt(&alt).unwrap();
        assert_eq!(carrier.kind, InlineTagKind::Sup);
        assert_eq!(carrier.text, "中文²");
        assert!(is_carrier_alt(&alt));
        assert!(decode_carrier_alt("普通图片").is_none());
        assert!(decode_carrier_alt(&format!("{}unknown:00", CARRIER_MARK)).is_none());
    }
}
