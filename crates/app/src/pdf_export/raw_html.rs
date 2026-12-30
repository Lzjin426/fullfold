use super::*;
use super::css::esc;
use super::markdown::render_image_tag;

fn allowed_html_tag(name: &str) -> bool {
    matches!(
        name,
        "figure"
            | "figcaption"
            | "img"
            | "br"
            | "hr"
            | "a"
            | "strong"
            | "em"
            | "b"
            | "i"
            | "u"
            | "s"
            | "del"
            | "ins"
            | "sup"
            | "sub"
            | "mark"
            | "kbd"
            | "code"
            | "span"
            | "div"
            | "p"
            | "details"
            | "summary"
            | "blockquote"
            | "ul"
            | "ol"
            | "li"
            | "table"
            | "thead"
            | "tbody"
            | "tr"
            | "th"
            | "td"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

fn html_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(name) {
        let at = from + rel;
        from = at + name.len();
        let before_ok = lower[..at]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace());
        let after = &tag[at + name.len()..];
        let after_trim = after.trim_start();
        if !before_ok || !after_trim.starts_with('=') {
            continue;
        }
        let val = after_trim[1..].trim_start();
        let mut chars = val.chars();
        match chars.next() {
            Some(q @ ('"' | '\'')) => {
                let rest = &val[q.len_utf8()..];
                return rest.find(q).map(|end| decode_basic_entities(&rest[..end]));
            }
            Some(_) => {
                let end = val
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(val.len());
                return Some(decode_basic_entities(&val[..end]));
            }
            None => return None,
        }
    }
    None
}

fn decode_basic_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

/// 轻量 HTML 片段清洗：只保留安全排版标签，图片一律重写为本地内嵌数据。
pub(super) fn render_raw_html(raw: &str, images: &HashMap<String, PdfImageAsset>) -> String {
    let mut out = String::new();
    let mut rest = raw;
    let mut skip_until: Option<String> = None;
    while !rest.is_empty() {
        if let Some(close) = skip_until.clone() {
            let lower = rest.to_ascii_lowercase();
            if let Some(pos) = lower.find(&close) {
                rest = &rest[pos + close.len()..];
                skip_until = None;
                continue;
            }
            break;
        }
        let Some(lt) = rest.find('<') else {
            out.push_str(&esc(rest));
            break;
        };
        if lt > 0 {
            out.push_str(&esc(&rest[..lt]));
            rest = &rest[lt..];
        }
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                rest = &rest[end + 3..];
            } else {
                break;
            }
            continue;
        }
        let Some(gt) = rest.find('>') else {
            out.push_str(&esc(rest));
            break;
        };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        let trimmed = tag.trim();
        let closing = trimmed.starts_with('/');
        let name = trimmed
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(name.as_str(), "script" | "style") {
            if !closing {
                skip_until = Some(format!("</{name}>"));
            }
            continue;
        }
        if name == "img" {
            if let Some(src) = html_attr(trimmed, "src") {
                let alt = html_attr(trimmed, "alt").unwrap_or_default();
                out.push_str(&render_image_tag(&src, &alt, images, true));
            }
            continue;
        }
        if matches!(name.as_str(), "iframe" | "video" | "audio") {
            if closing {
                continue;
            }
            out.push_str(&format!(
                "<span class=\"embed-placeholder\">{}</span>",
                esc(crate::i18n::t("嵌入内容未包含在 PDF 中"))
            ));
            if !trimmed.ends_with('/') {
                skip_until = Some(format!("</{name}>"));
            }
            continue;
        }
        if !allowed_html_tag(&name) {
            continue;
        }
        if closing {
            out.push_str(&format!("</{name}>"));
            continue;
        }
        match name.as_str() {
            "br" => out.push_str("<br>"),
            "hr" => out.push_str("<hr>"),
            "details" => out.push_str("<details open>"),
            "a" => {
                if let Some(href) = html_attr(trimmed, "href") {
                    let href = href.trim();
                    if href.starts_with("http://")
                        || href.starts_with("https://")
                        || href.starts_with("mailto:")
                    {
                        out.push_str(&format!("<a href=\"{}\">", esc(href)));
                        continue;
                    }
                }
                out.push_str("<a>");
            }
            _ => out.push_str(&format!("<{name}>")),
        }
    }
    out
}

