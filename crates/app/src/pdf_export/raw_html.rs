use super::*;
use super::css::esc;
use super::markdown::{render_image_tag, resolve_asset};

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
            | "pre"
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

pub(super) fn html_attr(tag: &str, name: &str) -> Option<String> {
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

pub(super) fn decode_basic_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn valid_http_link(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '"' | '<' | '>' | '`' | '|' | '^' | '\\')
    }) {
        return None;
    }
    Some(trimmed.to_string())
}

fn first_source_src(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<source") {
        let at = from + rel + "<source".len();
        from = at;
        let Some(end_rel) = lower[at..].find('>') else {
            break;
        };
        let tag = &raw[at..at + end_rel];
        if let Some(src) = html_attr(tag.trim(), "src")
            && valid_http_link(&src).is_some()
        {
            return Some(src);
        }
    }
    None
}

fn render_video_card(
    images: &HashMap<String, PdfImageAsset>,
    poster: Option<&str>,
    link: Option<&str>,
) -> String {
    let mut out = String::from("<figure class=\"video-card\">");
    if let Some(key) = poster
        && let Some(asset) = resolve_asset(key, images)
    {
        out.push_str(&format!(
            "<img class=\"video-poster\" src=\"{}\" alt=\"{}\">",
            esc(&asset.data_url),
            esc(&crate::i18n::t("视频封面"))
        ));
    }
    out.push_str("<figcaption class=\"video-caption\">");
    match link {
        Some(url) => {
            out.push_str(&esc(&crate::i18n::t("视频未嵌入 PDF · 原文视频链接：")));
            out.push_str(&format!("<a href=\"{}\">{}</a>", esc(url), esc(url)));
        }
        None => out.push_str(&esc(&crate::i18n::t("视频未嵌入 PDF"))),
    }
    out.push_str("</figcaption></figure>\n");
    out
}

fn safe_class_tokens(raw: &str) -> Option<String> {
    let tokens: Vec<&str> = raw
        .split_whitespace()
        .filter(|token| {
            !token.is_empty()
                && token
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" "))
    }
}

/// 跨事件收集未闭合的视频容器：pulldown-cmark 会把内联 `<video>…</video>` 拆成多个 HTML 事件。
#[derive(Default)]
pub(super) struct RawHtmlState {
    pending: Option<String>,
    skip_until: Option<String>,
}

impl RawHtmlState {
    pub(super) fn is_collecting(&self) -> bool {
        self.pending.is_some() || self.skip_until.is_some()
    }
}

/// 轻量 HTML 片段清洗：只保留安全排版标签，图片一律重写为本地内嵌数据；
/// 视频 / iframe 不嵌入播放器，降级为可取得的封面图 + 原文视频链接标注。
pub(super) fn render_raw_html(
    raw: &str,
    images: &HashMap<String, PdfImageAsset>,
    video_assets: &HashMap<String, PdfVideoAsset>,
    source_url: &str,
    state: &mut RawHtmlState,
) -> String {
    let combined = state
        .pending
        .take()
        .map(|pending| format!("{pending}{raw}"));
    let raw = combined.as_deref().unwrap_or(raw);
    let mut out = String::new();
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(close) = state.skip_until.clone() {
            let lower = rest.to_ascii_lowercase();
            if let Some(pos) = lower.find(&close) {
                rest = &rest[pos + close.len()..];
                state.skip_until = None;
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
                state.skip_until = Some(format!("</{name}>"));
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
        if matches!(name.as_str(), "video" | "iframe") {
            if closing {
                continue;
            }
            let id = html_attr(trimmed, "data-ff-id");
            let asset = id.as_deref().and_then(|id| video_assets.get(id));
            let poster = html_attr(trimmed, "poster")
                .or_else(|| html_attr(trimmed, "data-poster"))
                .and_then(|p| {
                    let normalized = normalize_image_dest(&p)?;
                    images.contains_key(&normalized).then_some(normalized)
                })
                .or_else(|| asset.and_then(|a| a.poster_key.clone()));
            let self_closing = trimmed.ends_with('/');
            let mut source_src = None;
            if !self_closing {
                // 同一个 HTML 片段里跳过播放器内部回退文案，并从 <source> 提取直链。
                let lower = rest.to_ascii_lowercase();
                let close = format!("</{name}>");
                if let Some(pos) = lower.find(&close) {
                    let inner = &rest[..pos];
                    if name == "video" {
                        source_src = first_source_src(inner);
                    }
                    rest = &rest[pos + close.len()..];
                } else {
                    // 容器跨 HTML 事件：保留从当前开标签起的片段，等待后续事件补齐。
                    state.pending = Some(format!("<{tag}>{rest}"));
                    return out;
                }
            }
            let link = asset
                .and_then(|a| valid_http_link(&a.link))
                .or_else(|| html_attr(trimmed, "src").and_then(|src| valid_http_link(&src)))
                .or_else(|| source_src.and_then(|src| valid_http_link(&src)))
                .or_else(|| valid_http_link(source_url));
            out.push_str(&render_video_card(images, poster.as_deref(), link.as_deref()));
            continue;
        }
        if name == "audio" {
            if closing {
                continue;
            }
            out.push_str(&format!(
                "<span class=\"embed-placeholder\">{}</span>",
                esc(crate::i18n::t("嵌入内容未包含在 PDF 中"))
            ));
            if !trimmed.ends_with('/') {
                state.skip_until = Some(format!("</{name}>"));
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
            "figure" | "span" => {
                let class = html_attr(trimmed, "class").and_then(|raw| safe_class_tokens(&raw));
                match class {
                    Some(class) => {
                        out.push_str(&format!("<{name} class=\"{}\">", esc(&class)));
                    }
                    None => out.push_str(&format!("<{name}>")),
                }
            }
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
