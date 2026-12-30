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

/// 找到标签结束的 `>`，跳过引号属性值内的 `>`。
pub(super) fn find_tag_end(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// 未闭合恶意视频/音频容器（完整块边界）最多跳到空行，避免把紧随正文吞掉。
fn skip_unclosed_to_blank(rest: &str) -> &str {
    let mut lines = rest.split_inclusive('\n');
    let first = lines.next().unwrap_or("");
    let mut consumed = first.len();
    for line in lines {
        consumed += line.len();
        if line.trim().is_empty() {
            return &rest[consumed..];
        }
    }
    ""
}

/// 查找指定标签首个结束标签（大小写不敏感，允许 `</tag >` 空白），返回 (start, end)。
pub(super) fn find_closing_tag(html: &str, name: &str) -> Option<(usize, usize)> {
    let lower = html.to_ascii_lowercase();
    let needle = format!("</{name}");
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(&needle) {
        let start = from + rel;
        let after = start + needle.len();
        let rest = &lower[after..];
        if let Some(gt) = rest.find('>') {
            if rest[..gt].chars().all(char::is_whitespace) {
                return Some((start, after + gt + 1));
            }
        }
        from = after;
    }
    None
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn html_contains_closing_tag(html: &str, name: &str) -> bool {
    find_closing_tag(html, name).is_some()
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn html_starts_with_closing_tag(html: &str, name: &str) -> bool {
    let trimmed = html.trim_start();
    trimmed.starts_with("</") && html_contains_closing_tag(trimmed, name)
}

#[cfg(any(target_os = "macos", test))]
fn is_blank_quote_line(line: &str) -> bool {
    let mut rest = line
        .trim_end_matches(['\r', '\n'])
        .trim_start_matches([' ', '\t']);
    if !rest.starts_with('>') {
        return false;
    }
    while let Some(after) = rest.strip_prefix('>') {
        rest = after.trim_start_matches([' ', '\t']);
    }
    rest.is_empty()
}

/// 引用内的未闭合 raw block：`>` 空引用行视为该引用块边界，遮罩只覆盖到该空引用行之前，
/// 之后的 `> quote after` 继续按 Markdown 引用解析。
#[cfg(any(target_os = "macos", test))]
fn quote_recovery_prefix_len(block: &str) -> usize {
    let mut consumed = 0usize;
    let mut lines = block.split_inclusive('\n');
    if let Some(first) = lines.next() {
        consumed += first.len();
    }
    for line in lines {
        if is_blank_quote_line(line) {
            return consumed;
        }
        consumed += line.len();
    }
    block.len()
}

#[cfg(any(target_os = "macos", test))]
fn unclosed_malicious_prefix_len(block: &str, quote_context: bool) -> Option<usize> {
    let leading = block.len() - block.trim_start_matches([' ', '\t']).len();
    let head = &block[leading..];
    let lower = head.to_ascii_lowercase();
    if lower.starts_with("<!--") {
        if head.contains("-->") {
            return None;
        }
        return Some(if quote_context {
            quote_recovery_prefix_len(block)
        } else {
            block.len()
        });
    }
    for name in ["script", "style"] {
        let prefix = format!("<{name}");
        if lower.starts_with(&prefix) {
            let boundary = lower.as_bytes().get(prefix.len()).copied();
            if !boundary.is_none_or(|b| b == b'>' || b == b'/' || b.is_ascii_whitespace()) {
                continue;
            }
            let Some(open_end) = find_tag_end(head) else {
                return Some(block.len());
            };
            let after = &head[open_end + 1..];
            if html_contains_closing_tag(after, name) {
                return None;
            }
            return Some(if quote_context {
                quote_recovery_prefix_len(block)
            } else {
                block.len()
            });
        }
    }
    None
}

/// 预处理源码：CommonMark 会把未闭合 `<script>/<style>/<!--` HTML 块吞到文档末尾；
/// 在不改变字节长度与换行（高亮/偏移保持）的前提下，把未闭合块替换为空白。
/// 顶层块按未闭合 HTML 语义遮罩到文档/块尾（不泄漏脚本/样式/注释体）；引用内遇到空引用行
/// 只遮罩此前原始行，保留 `> quote after` 及引用外正文。
#[cfg(any(target_os = "macos", test))]
pub(super) fn mask_unclosed_raw_blocks(
    source: &str,
    started: std::time::Instant,
) -> Result<Option<String>, String> {
    crate::platform::pdf::check_pdf_elapsed(started)?;
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut quote_depth = 0usize;
    for (idx, (event, range)) in Parser::new_ext(source, options)
        .into_offset_iter()
        .enumerate()
    {
        if idx % 64 == 0 {
            crate::platform::pdf::check_pdf_elapsed(started)?;
        }
        match &event {
            Event::Start(Tag::BlockQuote(_)) => quote_depth += 1,
            Event::End(TagEnd::BlockQuote(_)) => {
                quote_depth = quote_depth.saturating_sub(1);
            }
            Event::Start(Tag::HtmlBlock) => {
                let block = &source[range.clone()];
                if let Some(prefix_len) =
                    unclosed_malicious_prefix_len(block, quote_depth > 0)
                {
                    let end = (range.start + prefix_len).min(range.end).min(source.len());
                    if end > range.start {
                        ranges.push((range.start, end));
                    }
                }
            }
            _ => {}
        }
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    if ranges.is_empty() {
        return Ok(None);
    }
    let mut bytes = source.as_bytes().to_vec();
    for (start, end) in ranges {
        for b in &mut bytes[start..end] {
            if *b != 10 && *b != 13 {
                *b = b' ';
            }
        }
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    Ok(String::from_utf8(bytes).ok())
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
        let Some(end_rel) = find_tag_end(&raw[at..]) else {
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
    render_raw_html_inner(raw, images, video_assets, source_url, state, false)
}

/// 完整 HTML 块/片段渲染：块边界处丢弃未闭合的 script/style/video/audio/iframe 标签，
/// 只跳过该标签内容到空行并继续恢复后续正文，不留跨块收集状态。
#[cfg(any(target_os = "macos", test))]
pub(super) fn render_raw_html_complete(
    raw: &str,
    images: &HashMap<String, PdfImageAsset>,
    video_assets: &HashMap<String, PdfVideoAsset>,
    source_url: &str,
) -> String {
    let mut state = RawHtmlState::default();
    render_raw_html_inner(raw, images, video_assets, source_url, &mut state, true)
}

fn render_raw_html_inner(
    raw: &str,
    images: &HashMap<String, PdfImageAsset>,
    video_assets: &HashMap<String, PdfVideoAsset>,
    source_url: &str,
    state: &mut RawHtmlState,
    complete: bool,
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
            } else if complete {
                rest = "";
            } else {
                break;
            }
            continue;
        }
        let Some(gt) = find_tag_end(rest) else {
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
                if let Some((_, end)) = find_closing_tag(rest, &name) {
                    rest = &rest[end..];
                } else if complete {
                    rest = "";
                } else {
                    state.skip_until = Some(format!("</{name}>"));
                    break;
                }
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
                if let Some((start, end)) = find_closing_tag(rest, &name) {
                    let inner = &rest[..start];
                    if name == "video" {
                        source_src = first_source_src(inner);
                    }
                    rest = &rest[end..];
                } else if complete {
                    // 未闭合容器在完整块边界丢弃开标签与内容，只跳至空行并恢复正文。
                    rest = skip_unclosed_to_blank(rest);
                    continue;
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
            if trimmed.ends_with('/') {
                out.push_str(&format!(
                    "<span class=\"embed-placeholder\">{}</span>",
                    esc(crate::i18n::t("嵌入内容未包含在 PDF 中"))
                ));
                continue;
            }
            if let Some((_, end)) = find_closing_tag(rest, &name) {
                rest = &rest[end..];
                out.push_str(&format!(
                    "<span class=\"embed-placeholder\">{}</span>",
                    esc(crate::i18n::t("嵌入内容未包含在 PDF 中"))
                ));
            } else if complete {
                rest = skip_unclosed_to_blank(rest);
            } else {
                out.push_str(&format!(
                    "<span class=\"embed-placeholder\">{}</span>",
                    esc(crate::i18n::t("嵌入内容未包含在 PDF 中"))
                ));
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
