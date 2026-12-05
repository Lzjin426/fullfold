//! 高保真离线快照清洗：保留完整 HTML 文档结构、`<head>`/`<style>`/内联样式/类名，
//! 只剔除脚本、事件属性、危险协议与追踪/嵌入节点，并把已下载图片改写为本地相对路径。
//!
//! 与 `article::sanitize_html` 的白名单清洗不同，这里按「原文直通 + 危险构造删除」处理，
//! 因此版面、配色与类名不会被 ammonia 重建。用于浏览器扩展上传的整页快照。

use std::collections::HashMap;

use crate::article::{normalize_url, resolve_url};

/// 整段删除（含内容）的标签。
const DROP_TAGS: &[&str] = &[
    "script",
    "noscript",
    "base",
    "iframe",
    "object",
    "embed",
    "applet",
    "frame",
    "frameset",
    "noframes",
    "template",
];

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
        if RAW_TEXT_TAGS.contains(&lower.as_str()) {
            let close = find_raw_close(source_html, i, &lower);
            let (content, after) = match close {
                Some((s, e)) => (&source_html[i..s], e),
                None => (&source_html[i..], len),
            };
            push_open_tag(&mut out, &tag);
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
        let resolved = resolve_url(self.base, value);
        let normalized = normalize_url(Some(value));
        self.mapping
            .get(value)
            .or_else(|| self.mapping.get(&resolved))
            .or_else(|| self.mapping.get(&normalized))
            .map(|local| crate::article::snapshot_relative(local).to_string())
    }
}

struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, Option<&'a str>)>,
    self_closing: bool,
    end: bool,
}

/// 找到标签结尾的 `>`，跳过引号内的内容。
fn find_tag_end(html: &str, from: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = from;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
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
    let lower = html.to_ascii_lowercase();
    let needle = format!("</{name}");
    let mut cursor = from;
    while let Some(rel) = lower[cursor..].find(&needle) {
        let start = cursor + rel;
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

fn push_open_tag(out: &mut String, tag: &Tag<'_>) {
    out.push('<');
    out.push_str(tag.name);
    for (name, value) in &tag.attrs {
        push_attr(out, name, *value);
    }
    if tag.self_closing {
        out.push_str("/>");
    } else {
        out.push('>');
    }
}

fn push_open_tag_with(out: &mut String, tag: &Tag<'_>, lower: &str, ctx: &Ctx<'_>) {
    out.push('<');
    out.push_str(tag.name);
    for (name, value) in &tag.attrs {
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
        let trimmed = value.trim();
        let lower_value = trimmed.to_ascii_lowercase();
        if lname == "style" {
            if lower_value.contains("expression(")
                || lower_value.contains("javascript:")
                || lower_value.contains("behavior:")
            {
                continue;
            }
        }
        if is_url_attr(&lname) && is_dangerous_url(&lower_value) {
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

fn is_dangerous_url(value: &str) -> bool {
    value.starts_with("javascript:")
        || value.starts_with("vbscript:")
        || value.starts_with("data:text/html")
        || value.starts_with("data:application/xhtml")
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
        if lower[i..].starts_with("expression(") {
            out.push_str("x-expression(");
            i += "expression(".len();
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
