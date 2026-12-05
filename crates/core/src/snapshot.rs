//! 高保真离线快照清洗：保留完整 HTML 文档结构、`<head>`/`<style>`/内联样式/类名，
//! 只剔除脚本、事件属性、危险协议与追踪/嵌入节点，并把已下载图片改写为本地相对路径。
//!
//! 与 `article::sanitize_html` 的白名单清洗不同，这里按「原文直通 + 危险构造删除」处理，
//! 因此版面、配色与类名不会被 ammonia 重建。用于浏览器扩展上传的整页快照。

use std::collections::HashMap;

use crate::article::{normalize_url, resolve_url};

/// 整段删除（含内容）的普通标签。
const DROP_TAGS: &[&str] = &[
    "noscript",
    "base",
    "object",
    "embed",
    "applet",
    "frame",
    "frameset",
    "template",
    "foreignobject",
    "animate",
    "set",
    "handler",
    "listener",
];

/// 内容按原始文本处理、整段丢弃的标签：必须用 `find_raw_close` 定位结束标签，
/// 不能按嵌套深度扫描（脚本字符串里的 `<script>` 会让深度永不归零，吞掉正文）。
const RAW_DROP_TAGS: &[&str] = &["script", "iframe", "noframes", "xmp", "plaintext"];

/// 去掉标签但保留内容的元素：离线快照里表单无法提交，留着只会误导。
const UNWRAP_TAGS: &[&str] = &["form"];

/// HTML void 元素：没有结束标签，也不能进入「删除子树」状态。
const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// 原始文本元素：内容按纯文本扫描到对应结束标签。
const RAW_TEXT_TAGS: &[&str] = &["style", "textarea", "title"];

/// 判断传入 HTML 是否是完整文档（而不是正文片段）。
pub(crate) fn is_full_document(html: &str) -> bool {
    let head: String = html.chars().take(2048).collect::<String>().to_ascii_lowercase();
    let head = head.trim_start();
    head.starts_with("<!doctype") || head.starts_with("<html") || head.contains("<head")
}

/// 清洗整页快照。
pub(crate) fn sanitize(
    source_html: &str,
    source_url: &str,
    mapping: &HashMap<String, String>,
) -> String {
    let ctx = Ctx {
        base: source_url,
        mapping,
    };
    let mut out = String::with_capacity(source_html.len());
    let bytes = source_html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    // 正在整段删除的标签与嵌套深度。
    let mut dropping: Option<(String, usize)> = None;
    // 处于 `<svg>` / `<math>` 外域命名空间内时，不能把 `<title>` 等当 HTML raw text。
    let mut foreign_depth = 0usize;

    while i < len {
        let Some(rel) = source_html[i..].find('<') else {
            if dropping.is_none() {
                out.push_str(&source_html[i..]);
            }
            break;
        };
        let lt = i + rel;
        if lt > i && dropping.is_none() {
            out.push_str(&source_html[i..lt]);
        }

        if source_html[lt..].starts_with("<!--") {
            i = match source_html[lt + 4..].find("-->") {
                Some(end) => lt + 4 + end + 3,
                None => len,
            };
            continue;
        }
        if source_html[lt..].starts_with("<![CDATA[") {
            i = match source_html[lt + 9..].find("]]>") {
                Some(end) => lt + 9 + end + 3,
                None => len,
            };
            continue;
        }
        let next = bytes.get(lt + 1).copied().unwrap_or(b' ');
        if next == b'!' || next == b'?' {
            // doctype / 处理指令：统一成 HTML5 doctype，其余丢弃。
            let end = find_tag_end(source_html, lt + 1).unwrap_or(len - 1);
            let raw = &source_html[lt..=end];
            if dropping.is_none() && raw.to_ascii_lowercase().starts_with("<!doctype") {
                out.push_str("<!doctype html>");
            }
            i = end + 1;
            continue;
        }
        // `<` 后面不是标签起始字符时按文本处理。
        if !(next.is_ascii_alphabetic() || next == b'/') {
            if dropping.is_none() {
                out.push('<');
            }
            i = lt + 1;
            continue;
        }

        let Some(end) = find_tag_end(source_html, lt + 1) else {
            if dropping.is_none() {
                out.push_str(&source_html[lt..]);
            }
            break;
        };
        let tag = parse_tag(&source_html[lt + 1..end]);
        i = end + 1;
        let Some(tag) = tag else {
            continue;
        };
        let lower = tag.name.to_ascii_lowercase();

        if let Some((target, depth)) = &mut dropping {
            if lower == *target {
                if tag.end {
                    *depth = depth.saturating_sub(1);
                    if *depth == 0 {
                        dropping = None;
                    }
                } else if !tag.self_closing && !VOID_TAGS.contains(&lower.as_str()) {
                    *depth += 1;
                }
            }
            continue;
        }

        if RAW_DROP_TAGS.contains(&lower.as_str()) {
            if tag.end || tag.self_closing || VOID_TAGS.contains(&lower.as_str()) {
                continue;
            }
            i = match find_raw_close(source_html, i, &lower) {
                Some((_, after)) => after,
                None => len,
            };
            continue;
        }

        if DROP_TAGS.contains(&lower.as_str()) {
            if tag.end || tag.self_closing || VOID_TAGS.contains(&lower.as_str()) {
                continue;
            }
            dropping = Some((lower, 1));
            continue;
        }

        if UNWRAP_TAGS.contains(&lower.as_str()) {
            continue;
        }

        if tag.end {
            if matches!(lower.as_str(), "svg" | "math") {
                foreign_depth = foreign_depth.saturating_sub(1);
            }
            out.push_str("</");
            out.push_str(&tag.name);
            out.push('>');
            continue;
        }

        if lower == "meta" {
            let has_http_equiv = tag
                .attrs
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("http-equiv"));
            if has_http_equiv {
                continue;
            }
        }

        // 原始文本元素：`<style>` 保留排版但清洗 CSS，其余原样保留内容。
        // 外域命名空间（SVG/MathML）里的 `<title>` 不能透出 `<script>`，按普通标签处理；
        // 起始标签本身也必须走属性过滤，避免 `<style onload=...>` 这类事件注入。
        let raw_text = RAW_TEXT_TAGS.contains(&lower.as_str())
            && !(foreign_depth > 0 && matches!(lower.as_str(), "title" | "textarea"));
        if raw_text {
            let close = find_raw_close(source_html, i, &lower);
            let (content, after) = match close {
                Some((s, e)) => (&source_html[i..s], e),
                None => (&source_html[i..], len),
            };
            push_open_tag_with(&mut out, &tag, &lower, &ctx);
            if lower == "style" {
                out.push_str(&sanitize_css(content));
            } else {
                out.push_str(content);
            }
            out.push_str("</");
            out.push_str(&tag.name);
            out.push('>');
            i = after;
            continue;
        }

        if matches!(lower.as_str(), "svg" | "math") && !tag.self_closing {
            foreign_depth += 1;
        }
        push_open_tag_with(&mut out, &tag, &lower, &ctx);
    }

    out
}

struct Ctx<'a> {
    base: &'a str,
    mapping: &'a HashMap<String, String>,
}

impl Ctx<'_> {
    fn local_image(&self, value: &str) -> Option<String> {
        // 序列化 HTML 里的 `&amp;` 必须按浏览器规则先解码，否则带多个查询参数的
        // 图床地址（微信/X/CDN 签名）永远匹配不上 mapping 里的原始 URL。
        let decoded = decode_entities(value);
        for candidate in [decoded.as_str(), value] {
            let resolved = resolve_url(self.base, candidate);
            let normalized = normalize_url(Some(candidate));
            let hit = self
                .mapping
                .get(candidate)
                .or_else(|| self.mapping.get(&resolved))
                .or_else(|| self.mapping.get(&normalized));
            if let Some(local) = hit {
                return Some(crate::article::snapshot_relative(local).to_string());
            }
        }
        None
    }
}

/// HTML 实体解码：命名实体、十进制与十六进制数字实体。
/// 浏览器对属性值只解码一层，这里保持一致。
fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let Some(pos) = rest.find('&') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 1..];
        let Some(semi) = tail.find(';').filter(|index| *index <= 32) else {
            out.push('&');
            rest = tail;
            continue;
        };
        let name = &tail[..semi];
        if let Some(ch) = entity_char(name) {
            out.push(ch);
            rest = &tail[semi + 1..];
        } else {
            out.push('&');
            rest = tail;
        }
    }
    out
}

fn entity_char(name: &str) -> Option<char> {
    let named = match name.to_ascii_lowercase().as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00a0}'),
        "colon" => Some(':'),
        "tab" => Some('\t'),
        "newline" => Some('\n'),
        "sol" => Some('/'),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let digits = name.strip_prefix('#')?;
    let code = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        digits.parse::<u32>().ok()?
    };
    if code == 0 {
        return None;
    }
    char::from_u32(code)
}

/// URL/样式归一化：先解码实体，再去掉 ASCII 空白与 C0 控制符，最后转小写。
/// `java\nscript:`、`&#106;avascript:`、`javascript&colon;` 都会归一成 `javascript:`。
fn normalize_scheme(value: &str) -> String {
    decode_entities(value)
        .chars()
        .filter(|c| {
            let code = *c as u32;
            !c.is_ascii_whitespace() && code > 0x1f && code != 0x7f
        })
        .flat_map(|c| c.to_lowercase())
        .collect()
}

struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, Option<&'a str>)>,
    self_closing: bool,
    end: bool,
}

/// 找到标签结尾的 `>`；只有 `=` 之后的引号才进入属性值引号态。
///
/// 旧实现见到任意引号都进入引号态，`<p "><script>alert(1);"` 这类畸形属性名
/// 会让扫描越过 `>` 吞掉后续标签，造成清洗器与浏览器解析不一致。
fn find_tag_end(html: &str, from: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote: Option<u8> = None;
    let mut prev_non_space: Option<u8> = None;
    for (offset, byte) in bytes.iter().enumerate().skip(from) {
        let b = *byte;
        match quote {
            Some(q) if b == q => {
                quote = None;
                continue;
            }
            Some(_) => continue,
            None if b == b'>' => return Some(offset),
            None if (b == b'"' || b == b'\'') && prev_non_space == Some(b'=') => {
                quote = Some(b);
                continue;
            }
            None => {}
        }
        if !b.is_ascii_whitespace() {
            prev_non_space = Some(b);
        }
    }
    None
}

fn parse_tag(body: &str) -> Option<Tag<'_>> {
    let body = body.trim();
    let (end, body) = match body.strip_prefix('/') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, body),
    };
    let name_end = body
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(body.len());
    if name_end == 0 {
        return None;
    }
    let name = &body[..name_end];
    let mut rest = &body[name_end..];
    let mut self_closing = false;
    let mut attrs = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(stripped) = rest.strip_prefix('/') {
            rest = stripped;
            self_closing = true;
            continue;
        }
        let key_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if key_end == 0 {
            // 跳过无法识别的字符，避免死循环。
            rest = &rest[1..];
            continue;
        }
        let key = &rest[..key_end];
        rest = rest[key_end..].trim_start();
        let Some(after_eq) = rest.strip_prefix('=') else {
            attrs.push((key, None));
            continue;
        };
        rest = after_eq.trim_start();
        let value;
        if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let q_len = q.len_utf8();
            let tail = &rest[q_len..];
            if let Some(close) = tail.find(q) {
                value = &tail[..close];
                rest = &tail[close + q_len..];
            } else {
                value = tail;
                rest = "";
            }
        } else {
            let value_end = rest
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(rest.len());
            value = &rest[..value_end];
            rest = &rest[value_end..];
        }
        attrs.push((key, Some(value)));
    }
    Some(Tag {
        name,
        attrs,
        self_closing,
        end,
    })
}

fn find_raw_close(html: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let needle = format!("</{name}");
    let mut cursor = from;
    while let Some(rel) = find_ascii_case_insensitive(html.as_bytes(), needle.as_bytes(), cursor) {
        let start = rel;
        let after = start + needle.len();
        // 必须紧跟空白或 `>`，避免匹配到 `</stylefoo`。
        match html.as_bytes().get(after) {
            Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') | Some(b'>') | Some(b'/') => {
                let end = find_tag_end(html, after).unwrap_or(html.len().saturating_sub(1));
                return Some((start, end + 1));
            }
            None => return None,
            _ => cursor = after,
        }
    }
    None
}

/// 大小写不敏感的子串查找，避免为大文档反复 `to_ascii_lowercase()`。
fn find_ascii_case_insensitive(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|offset| from + offset)
}

fn push_open_tag_with(out: &mut String, tag: &Tag<'_>, lower: &str, ctx: &Ctx<'_>) {
    out.push('<');
    out.push_str(tag.name);
    for (name, value) in &tag.attrs {
        // 属性名里出现 HTML 元字符说明标签本身畸形，直接丢弃该属性，
        // 避免重建出与浏览器不同的解析树。
        if name.is_empty()
            || name
                .chars()
                .any(|c| matches!(c, '<' | '>' | '"' | '\'' | '=' | '\0'))
        {
            continue;
        }
        let lname = name.to_ascii_lowercase();
        if lname.starts_with("on") || lname == "srcdoc" || lname == "nonce" {
            continue;
        }
        if lower == "img" && matches!(lname.as_str(), "srcset" | "sizes" | "loading") {
            continue;
        }
        let Some(value) = *value else {
            push_attr(out, name, None);
            continue;
        };
        let normalized = normalize_scheme(value);
        if lname == "style" {
            if normalized.contains("expression(")
                || normalized.contains("javascript:")
                || normalized.contains("vbscript:")
                || normalized.contains("behavior:")
                || normalized.contains("-moz-binding")
            {
                continue;
            }
        }
        if is_url_attr(&lname) && is_dangerous_url(&normalized) {
            continue;
        }
        if lower == "img" && lname == "src" {
            if let Some(local) = ctx.local_image(value) {
                push_attr(out, name, Some(&local));
                continue;
            }
        }
        push_attr(out, name, Some(value));
    }
    if tag.self_closing {
        out.push_str("/>");
    } else {
        out.push('>');
    }
}

fn is_url_attr(name: &str) -> bool {
    matches!(
        name,
        "href"
            | "src"
            | "xlink:href"
            | "action"
            | "formaction"
            | "poster"
            | "data"
            | "background"
            | "cite"
            | "longdesc"
    )
}

/// 入参必须已通过 `normalize_scheme` 归一化（解码实体、去掉空白/控制符、小写）。
fn is_dangerous_url(normalized: &str) -> bool {
    normalized.starts_with("javascript:")
        || normalized.starts_with("vbscript:")
        || normalized.starts_with("data:text/html")
        || normalized.starts_with("data:application/xhtml")
        || normalized.starts_with("data:image/svg+xml")
}

fn push_attr(out: &mut String, name: &str, value: Option<&str>) {
    out.push(' ');
    out.push_str(name);
    let Some(value) = value else {
        return;
    };
    out.push('=');
    // 尽量不转义已有实体：只在值里同时存在双引号时改用单引号。
    let quote = if value.contains('"') && !value.contains('\'') {
        '\''
    } else {
        '"'
    };
    out.push(quote);
    if quote == '"' {
        out.push_str(&value.replace('"', "&quot;"));
    } else {
        out.push_str(value);
    }
    out.push(quote);
}

/// 清洗 `<style>` 内容：去掉 @import、`expression()`、`javascript:` 等主动/远程构造。
fn sanitize_css(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let lower = css.to_ascii_lowercase();
    let bytes = css.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if lower[i..].starts_with("@import") {
            // 跳到分号（或 @import 块结束的大括号）。
            match css[i..].find([';', '}']) {
                Some(rel) => {
                    i += rel + 1;
                    continue;
                }
                None => break,
            }
        }
        if lower[i..].starts_with("</") {
            out.push_str("<\\/");
            i += 2;
            continue;
        }
        let blocked = ["expression(", "javascript:", "vbscript:", "-moz-binding", "behavior:"]
            .iter()
            .find(|token| lower[i..].starts_with(*token));
        if let Some(token) = blocked {
            out.push_str("blocked");
            i += token.len();
            continue;
        }
        let ch = css[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    const DOC: &str = r#"<!doctype html>
<html lang="zh"><head><meta charset="utf-8">
<title>示例</title>
<meta http-equiv="refresh" content="0;url=https://evil">
<link rel="stylesheet" href="/a.css">
<style>
body { margin: 0; font-family: "Noto Serif SC", serif; }
.hero > p { color: #F25C3B; }
@import url("https://tracker.example/x.css");
</style>
<script>window.evil = 1</script>
</head>
<body class="post"><div class="hero" style="background:#fff">
<p onclick="steal()">正文 <a href="javascript:alert(1)">点我</a></p>
<img src="https://cdn.example/a.jpg" srcset="https://cdn.example/a@2x.jpg 2x" width="800" height="600">
<iframe src="https://ads.example/slot"></iframe>
<script src="https://cdn.example/app.js"></script>
</div></body></html>"#;

    #[test]
    fn detects_full_documents() {
        assert!(is_full_document(DOC));
        assert!(is_full_document("  <html><body>x"));
        assert!(!is_full_document("<div><p>正文</p></div>"));
    }

    #[test]
    fn keeps_document_head_styles_and_classes() {
        let out = sanitize(
            DOC,
            "https://example.com/post",
            &map(&[("https://cdn.example/a.jpg", "files/inline/a.jpg")]),
        );
        assert!(out.starts_with("<!doctype html>"));
        assert!(out.contains("<head>"));
        assert!(out.contains(r#"<html lang="zh">"#));
        assert!(out.contains("<title>示例</title>"), "{out}");
        assert!(out.contains(".hero > p"), "样式选择器必须原样保留");
        assert!(out.contains("font-family"), "{out}");
        assert!(out.contains(r#"class="post""#));
        assert!(out.contains(r#"class="hero" style="background:#fff""#));
        assert!(out.contains("body { margin: 0"));
    }

    #[test]
    fn removes_scripts_handlers_and_dangerous_urls() {
        let out = sanitize(DOC, "https://example.com/post", &HashMap::new());
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("window.evil"));
        assert!(!out.contains("onclick"));
        assert!(!out.contains("javascript:"));
        assert!(!out.contains("<iframe"), "{out}");
        assert!(!out.contains("http-equiv"));
        assert!(!out.contains("@import"), "CSS 里的远程 @import 也要清掉");
    }

    #[test]
    fn rewrites_downloaded_images_to_local_paths() {
        let out = sanitize(
            DOC,
            "https://example.com/post",
            &map(&[("https://cdn.example/a.jpg", "files/inline/a.jpg")]),
        );
        assert!(out.contains(r#"src="inline/a.jpg""#), "{out}");
        assert!(!out.contains("srcset"), "{out}");
        // 未下载的图片保持绝对地址，方便离线失败时至少可回溯来源。
        assert!(out.contains(r#"width="800""#));
    }

    #[test]
    fn keeps_fragment_layout_attributes_and_escapes_quotes() {
        let html = r#"<div class="a" data-x="1" title='say "hi"'><p>保留 &amp; 实体</p></div>"#;
        assert!(!is_full_document(html));
        let out = sanitize(html, "https://e.test/x", &HashMap::new());
        assert!(out.contains(r#"class="a""#));
        assert!(out.contains("say \"hi\"") || out.contains("say &quot;hi&quot;"));
        assert!(out.contains("保留 &amp; 实体"));
        assert!(out.ends_with("</div>"));
    }

    #[test]
    fn raw_text_start_tags_are_attribute_sanitized() {
        let html = r#"<html><body><style onload="alert(1)">body{color:red}</style><textarea autofocus onfocus="alert(2)">x</textarea><title onmouseover="x()">t</title></body></html>"#;
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        assert!(out.contains("body{color:red}"), "{out}");
        assert!(!out.contains("onload"), "{out}");
        assert!(!out.contains("onfocus"), "{out}");
        assert!(!out.contains("onmouseover"), "{out}");
    }

    #[test]
    fn svg_titles_cannot_smuggle_scripts() {
        let html = r#"<html><body><svg><title><script>alert(1)</script></title><foreignObject><script>alert(2)</script><img src="x" onerror="alert(3)"></foreignObject></svg><p>after</p></body></html>"#;
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("alert"), "{out}");
        assert!(!out.to_ascii_lowercase().contains("foreignobject"), "{out}");
        assert!(!out.contains("onerror"), "{out}");
        assert!(out.contains("after"), "{out}");
    }

    #[test]
    fn obfuscated_dangerous_urls_are_blocked() {
        let cases = [
            r#"<a href="&#106;avascript:alert(1)">a</a>"#,
            r#"<a href="javascript&colon;alert(1)">a</a>"#,
            r#"<a href="java&#10;script:alert(1)">a</a>"#,
            r#"<a href="&#x6a;avascript:alert(1)">a</a>"#,
            r#"<img src="data:image/svg+xml;base64,AAAA">"#,
            r#"<img src="data:text/html;base64,AAAA">"#,
        ];
        for html in cases {
            let out = sanitize(html, "https://e.test/", &HashMap::new());
            let lower = out.to_ascii_lowercase();
            assert!(!lower.contains("javascript"), "{html} -> {out}");
            assert!(!lower.contains("vbscript"), "{html} -> {out}");
            assert!(!lower.contains("data:text/html"), "{html} -> {out}");
            assert!(!lower.contains("data:image/svg+xml"), "{html} -> {out}");
        }
        // 真实换行形式（浏览器会忽略 URL 里的 ASCII 空白）。
        let out = sanitize("<a href=\"java\nscript:alert(1)\">a</a>", "https://e.test/", &HashMap::new());
        assert!(!out.contains("script:"), "{out}");
    }

    #[test]
    fn inline_style_javascript_is_blocked() {
        let html = r#"<style>a{background:url(JaVaScRiPt:alert(1));behavior:url(x.htc)}</style><div style="width:expression(alert(1))">x</div>"#;
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        let lower = out.to_ascii_lowercase();
        assert!(!lower.contains("javascript:"), "{out}");
        assert!(!lower.contains("behavior:"), "{out}");
        assert!(!lower.contains("expression("), "{out}");
    }

    #[test]
    fn malformed_attribute_name_does_not_swallow_tags() {
        let html = r#"<html><body><p "><script>alert(1);</script><p>保留段落</p></body></html>"#;
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("alert"), "{out}");
        assert!(out.contains("保留段落"), "后续正文不能被吞掉：{out}");
    }

    #[test]
    fn amp_entity_in_image_query_is_mapped() {
        let html = r#"<html><body><img src="https://cdn.example/a?w=800&amp;fmt=jpg"></body></html>"#;
        let out = sanitize(
            html,
            "https://e.test/",
            &map(&[("https://cdn.example/a?w=800&fmt=jpg", "files/inline/a.jpg")]),
        );
        assert!(out.contains(r#"src="inline/a.jpg""#), "{out}");
        assert!(!out.contains("&amp;fmt"), "{out}");
    }

    #[test]
    fn script_text_with_fake_tags_does_not_eat_body() {
        let html = r#"<html><body><script>var s = "<script>"; var t = '<script>';</script><p>正文保留</p><iframe><iframe></iframe></iframe><p>尾部保留</p></body></html>"#;
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("<iframe"), "{out}");
        assert!(out.contains("正文保留"), "{out}");
        assert!(out.contains("尾部保留"), "{out}");
    }

    #[test]
    fn handles_unclosed_script_and_style() {
        let html = "<html><head><style>a{color:red}";
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        assert!(out.contains("a{color:red}"));
        let html = "<html><body>ok<script>alert('</p>')";
        let out = sanitize(html, "https://e.test/", &HashMap::new());
        assert!(!out.contains("alert"));
        assert!(out.contains("ok"));
    }
}
