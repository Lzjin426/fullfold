use super::*;
use super::css::esc;
use super::raw_html::{RawHtmlState, render_raw_html};

/// 去掉与文章标题重复的首个一级标题，并保持字节长度（高亮源码偏移不漂移）。
pub(super) fn mask_duplicate_title(markdown: &str, title: &str) -> String {
    let want = title.trim().replace(['\r', '\n'], " ");
    if want.is_empty() {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<(char, usize)> = None;
    let mut masked = false;
    for line in markdown.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let trimmed = body.trim_start();
        if let Some((ch, len)) = fence {
            out.push_str(line);
            let close_trim = trimmed.trim_end();
            if close_trim.starts_with(&ch.to_string().repeat(len))
                && close_trim.chars().all(|c| c == ch)
            {
                fence = None;
            }
            continue;
        }
        let fence_trim = trimmed.trim_end();
        if let Some((ch, len)) = opening_fence(fence_trim) {
            fence = Some((ch, len));
            out.push_str(line);
            continue;
        }
        if !masked {
            if let Some(heading) = heading_text(body)
                && heading == want
            {
                out.push_str(&" ".repeat(body.len()));
                if line.ends_with('\n') {
                    out.push('\n');
                }
                masked = true;
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

fn opening_fence(line: &str) -> Option<(char, usize)> {
    let ch = line.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = line.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

fn heading_text(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed[hashes..].trim();
    if rest.is_empty() {
        return None;
    }
    let text = rest.trim_end_matches('#').trim();
    (!text.is_empty()).then(|| text.replace(['\r', '\n'], " "))
}

/// 单条高亮：源码字节区间 + 归一化颜色键。
#[derive(Clone, Copy)]
pub(super) struct HlSpan {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) color: &'static str,
}

pub(super) fn highlight_spans(highlights: &[Highlight], len: usize, include: bool) -> Vec<HlSpan> {
    if !include {
        return Vec::new();
    }
    let mut out = Vec::new();
    for hl in highlights {
        let start = hl.start.min(len);
        let end = hl.end.min(len);
        if start >= end {
            continue;
        }
        out.push(HlSpan {
            start,
            end,
            color: normalize_color_key(&hl.color),
        });
    }
    out.sort_by_key(|s| (s.start, s.end));
    out
}

pub(super) fn hl_color_at(spans: &[HlSpan], pos: usize) -> Option<&'static str> {
    spans
        .iter()
        .find(|s| s.start <= pos && pos < s.end)
        .map(|s| s.color)
}

/// 源码切片到渲染文本下标的映射（处理反斜杠转义与常见实体）。
pub(super) struct SourceTextMap<'a> {
    raw_len: usize,
    text: &'a str,
    boundaries: Vec<(usize, usize)>,
}

impl<'a> SourceTextMap<'a> {
    pub(super) fn new(raw: &str, text: &'a str) -> Self {
        if raw == text {
            return Self {
                raw_len: raw.len(),
                text,
                boundaries: (0..=raw.len()).map(|i| (i, i)).collect(),
            };
        }
        let mut boundaries = vec![(0usize, 0usize)];
        let mut ri = 0usize;
        let mut ti = 0usize;
        while ri < raw.len() {
            let ch = raw[ri..].chars().next().unwrap_or(' ');
            if ch == '\\' {
                let escaped = raw[ri + 1..]
                    .chars()
                    .next()
                    .filter(|c| c.is_ascii_punctuation());
                if let Some(next) = escaped {
                    ri += 1 + next.len_utf8();
                    ti = (ti + next.len_utf8()).min(text.len());
                } else {
                    ri += ch.len_utf8();
                    ti = (ti + ch.len_utf8()).min(text.len());
                }
            } else if ch == '&' {
                if let Some((decoded, used)) = decode_entity_at(&raw[ri..]) {
                    ri += used;
                    ti = (ti + decoded.len()).min(text.len());
                } else {
                    ri += ch.len_utf8();
                    ti = (ti + ch.len_utf8()).min(text.len());
                }
            } else {
                ri += ch.len_utf8();
                ti = (ti + ch.len_utf8()).min(text.len());
            }
            boundaries.push((ri, ti));
        }
        Self {
            raw_len: raw.len(),
            text,
            boundaries,
        }
    }

    pub(super) fn index(&self, off: usize) -> usize {
        if off >= self.raw_len {
            return self.text.len();
        }
        let mut out = self
            .boundaries
            .iter()
            .rev()
            .find(|(raw, _)| *raw <= off)
            .map(|(_, text)| *text)
            .unwrap_or(0)
            .min(self.text.len());
        while out > 0 && !self.text.is_char_boundary(out) {
            out -= 1;
        }
        out
    }
}

fn decode_entity_at(raw: &str) -> Option<(String, usize)> {
    let end = raw.find(';')?;
    if end == 0 || end > 12 {
        return None;
    }
    let name = &raw[1..end];
    let decoded = match name {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" | "#39" => "'".to_string(),
        "nbsp" => "\u{00A0}".to_string(),
        _ if name.starts_with("#x") || name.starts_with("#X") => {
            let v = u32::from_str_radix(&name[2..], 16).ok()?;
            char::from_u32(v)?.to_string()
        }
        _ if name.starts_with('#') => {
            let v = name[1..].parse::<u32>().ok()?;
            char::from_u32(v)?.to_string()
        }
        _ => return None,
    };
    Some((decoded, end + 1))
}

pub(super) struct Outline {
    pub(super) headings: Vec<(usize, String)>,
    pub(super) paragraphs: Vec<(Range<usize>, usize)>,
}

pub(super) fn collect_outline(source: &str) -> Outline {
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    let events: Vec<(Event<'_>, Range<usize>)> =
        Parser::new_ext(source, options).into_offset_iter().collect();
    let mut headings = Vec::new();
    let mut paragraphs = Vec::new();
    let mut heading_text = String::new();
    let mut in_heading = false;
    let mut para_no = 0usize;
    for (index, (event, range)) in events.iter().enumerate() {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                in_heading = true;
                heading_text.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                if in_heading {
                    let text = heading_text.trim().to_string();
                    if !text.is_empty() {
                        headings.push((range.end, text));
                    }
                }
                in_heading = false;
                // 汇总页段号按小节内正文段落计，进入新小节重新从 1 开始。
                para_no = 0;
            }
            Event::Text(text) if in_heading => heading_text.push_str(text),
            Event::Code(text) if in_heading => heading_text.push_str(text),
            Event::Start(Tag::Paragraph) => {
                // 图片独占段（含图注在 alt 中）不占正文段号，与样张「第 3 段」口径一致。
                if paragraph_single_image(&events, index).is_some() {
                    continue;
                }
                para_no += 1;
                paragraphs.push((range.clone(), para_no));
            }
            _ => {}
        }
    }
    Outline {
        headings,
        paragraphs,
    }
}

pub(super) fn resolve_asset<'a>(
    dest: &str,
    images: &'a HashMap<String, PdfImageAsset>,
) -> Option<&'a PdfImageAsset> {
    let key = normalize_image_dest(dest)?;
    if key.starts_with("http://") || key.starts_with("https://") || key.starts_with("data:") {
        return None;
    }
    if let Some(found) = images.get(&key) {
        return Some(found);
    }
    let base = key.rsplit('/').next().unwrap_or(&key);
    images.get(base)
}

pub(super) fn render_image_tag(
    dest: &str,
    alt: &str,
    images: &HashMap<String, PdfImageAsset>,
    inline: bool,
) -> String {
    let Some(asset) = resolve_asset(dest, images) else {
        let label = if alt.trim().is_empty() {
            crate::i18n::t("图片未保存到本地")
        } else {
            alt.trim()
        };
        return if inline {
            format!("<span class=\"img-missing\">{}</span>", esc(label))
        } else {
            format!("<div class=\"img-missing\">{}</div>", esc(label))
        };
    };
    if inline {
        return format!(
            "<img class=\"inline-img\" src=\"{}\" alt=\"{}\">",
            esc(&asset.data_url),
            esc(alt)
        );
    }
    let portrait = asset.height > asset.width;
    let cls = if portrait { "portrait" } else { "landscape" };
    let mut html = format!(
        "<figure class=\"figure {cls}\"><img class=\"{cls}\" src=\"{}\" alt=\"{}\">",
        esc(&asset.data_url),
        esc(alt)
    );
    if !alt.trim().is_empty() {
        html.push_str(&format!("<figcaption>{}</figcaption>", esc(alt.trim())));
    }
    html.push_str("</figure>\n");
    html
}

pub(super) struct SingleImage {
    pub(super) dest: String,
    pub(super) alt: String,
}

pub(super) fn paragraph_single_image(events: &[(Event<'_>, Range<usize>)], start: usize) -> Option<(usize, SingleImage)> {
    let mut i = start + 1;
    let mut image: Option<(String, String)> = None;
    while i < events.len() {
        match &events[i].0 {
            Event::Start(Tag::Image { dest_url, .. }) => {
                if image.is_some() {
                    return None;
                }
                let mut alt = String::new();
                let dest = dest_url.to_string();
                i += 1;
                while i < events.len() {
                    match &events[i].0 {
                        Event::End(TagEnd::Image) => {
                            i += 1;
                            break;
                        }
                        Event::Text(t) | Event::Code(t) => alt.push_str(t),
                        Event::SoftBreak | Event::HardBreak => alt.push(' '),
                        _ => {}
                    }
                    i += 1;
                }
                image = Some((dest, alt));
                continue;
            }
            Event::End(TagEnd::Paragraph) => {
                return image.map(|(dest, alt)| (i, SingleImage { dest, alt }));
            }
            Event::Text(t) if image.is_none() && t.trim().is_empty() => {}
            Event::SoftBreak | Event::HardBreak if image.is_none() => {}
            _ => return None,
        }
        i += 1;
    }
    None
}


fn write_text_with_highlights(
    out: &mut String,
    raw_range: &Range<usize>,
    text: &str,
    source: &str,
    spans: &[HlSpan],
    apply: bool,
) {
    if !apply || spans.is_empty() {
        out.push_str(&esc(text));
        return;
    }
    let raw = source.get(raw_range.clone()).unwrap_or("");
    let map = SourceTextMap::new(raw, text);
    let mut cur = raw_range.start;
    while cur < raw_range.end {
        let hit = hl_color_at(spans, cur);
        let color = hit.map(|(color)| color);
        let mut next = raw_range.end;
        if let Some(span) = spans.iter().find(|s| s.start <= cur && cur < s.end) {
            next = next.min(span.end);
        }
        if let Some(span) = spans.iter().find(|s| s.start > cur) {
            next = next.min(span.start);
        }
        if next <= cur {
            break;
        }
        let a = map.index(cur.saturating_sub(raw_range.start));
        let b = map.index(next.saturating_sub(raw_range.start));
        if b > a {
            if let Some(color) = color {
                out.push_str(&format!("<span class=\"hl hl-{color}\">"));
                out.push_str(&esc(&text[a..b]));
                out.push_str("</span>");
            } else {
                out.push_str(&esc(&text[a..b]));
            }
        }
        cur = next;
    }
}

pub(super) fn render_body(
    source: &str,
    title: &str,
    images: &HashMap<String, PdfImageAsset>,
    highlights: &[Highlight],
    include_highlights: bool,
    cover_key: Option<&str>,
    video_assets: &HashMap<String, PdfVideoAsset>,
    source_url: &str,
) -> String {
    let source = mask_duplicate_title(source, title);
    let spans = highlight_spans(highlights, source.len(), include_highlights);
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    let events: Vec<(Event<'_>, Range<usize>)> =
        Parser::new_ext(&source, options).into_offset_iter().collect();
    let referenced: HashSet<String> = events
        .iter()
        .filter_map(|(ev, _)| match ev {
            Event::Start(Tag::Image { dest_url, .. }) => normalize_image_dest(dest_url),
            _ => None,
        })
        .collect();
    let mut out = String::with_capacity(source.len() * 2);
    if let Some(cover) = cover_key
        && !referenced.contains(&cover.replace('\\', "/"))
        && resolve_asset(cover, images).is_some()
    {
        out.push_str(&render_image_tag(cover, "", images, false));
    }
    let mut i = 0usize;
    let mut raw_state = RawHtmlState::default();
    let mut in_code_block = false;
    let mut in_table_head = false;
    let mut table_body_open = false;
    while i < events.len() {
        let (event, range) = &events[i];
        if raw_state.is_collecting()
            && !matches!(event, Event::Html(_) | Event::InlineHtml(_))
        {
            i += 1;
            continue;
        }
        match event {
            Event::Start(Tag::Paragraph) => {
                if let Some((end, img)) = paragraph_single_image(&events, i) {
                    out.push_str(&render_image_tag(&img.dest, &img.alt, images, false));
                    i = end + 1;
                    continue;
                }
                out.push_str("<p>");
            }
            Event::End(TagEnd::Paragraph) => out.push_str("</p>\n"),
            Event::Start(Tag::Heading { level, .. }) => {
                let tag = match level {
                    HeadingLevel::H1 | HeadingLevel::H2 => "h2",
                    HeadingLevel::H3 => "h3",
                    _ => "h4",
                };
                out.push_str(&format!("<{tag}>"));
            }
            Event::End(TagEnd::Heading(level)) => {
                let tag = match level {
                    HeadingLevel::H1 | HeadingLevel::H2 => "h2",
                    HeadingLevel::H3 => "h3",
                    _ => "h4",
                };
                out.push_str(&format!("</{tag}>\n"));
            }
            Event::Start(Tag::BlockQuote(_)) => out.push_str("<blockquote>"),
            Event::End(TagEnd::BlockQuote(_)) => out.push_str("</blockquote>\n"),
            Event::Start(Tag::List(ordered)) => {
                out.push_str(if ordered.is_some() { "<ol>" } else { "<ul>" });
            }
            Event::End(TagEnd::List(ordered)) => {
                out.push_str(if *ordered { "</ol>\n" } else { "</ul>\n" });
            }
            Event::Start(Tag::Item) => out.push_str("<li>"),
            Event::End(TagEnd::Item) => out.push_str("</li>\n"),
            Event::TaskListMarker(done) => {
                out.push_str(if *done { "☑ " } else { "☐ " });
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+' && c != '#'),
                    CodeBlockKind::Indented => "",
                };
                if lang.is_empty() {
                    out.push_str("<pre><code>");
                } else {
                    out.push_str(&format!("<pre data-lang=\"{}\"><code>", esc(lang)));
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                out.push_str("</code></pre>\n");
            }
            Event::Start(Tag::Table(_)) => {
                out.push_str("<table>");
                table_body_open = false;
            }
            Event::End(TagEnd::Table) => {
                if table_body_open {
                    out.push_str("</tbody>");
                    table_body_open = false;
                }
                out.push_str("</table>\n");
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                out.push_str("<thead><tr>");
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                table_body_open = true;
                out.push_str("</tr></thead><tbody>");
            }
            Event::Start(Tag::TableRow) => out.push_str("<tr>"),
            Event::End(TagEnd::TableRow) => out.push_str("</tr>"),
            Event::Start(Tag::TableCell) => {
                out.push_str(if in_table_head { "<th>" } else { "<td>" });
            }
            Event::End(TagEnd::TableCell) => {
                out.push_str(if in_table_head { "</th>" } else { "</td>" });
            }
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::Start(Tag::Strikethrough) => out.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => out.push_str("</s>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let href = dest_url.trim();
                if href.starts_with("http://")
                    || href.starts_with("https://")
                    || href.starts_with("mailto:")
                {
                    out.push_str(&format!("<a href=\"{}\">", esc(href)));
                } else {
                    out.push_str("<a>");
                }
            }
            Event::End(TagEnd::Link) => out.push_str("</a>"),
            Event::Start(Tag::Image { dest_url, .. }) => {
                let dest = dest_url.to_string();
                let mut alt = String::new();
                i += 1;
                while i < events.len() {
                    match &events[i].0 {
                        Event::End(TagEnd::Image) => break,
                        Event::Text(t) | Event::Code(t) => alt.push_str(t),
                        Event::SoftBreak | Event::HardBreak => alt.push(' '),
                        _ => {}
                    }
                    i += 1;
                }
                out.push_str(&render_image_tag(&dest, &alt, images, true));
            }
            Event::End(TagEnd::Image) => {}
            Event::Text(text) => {
                if in_code_block {
                    out.push_str(&esc(text));
                } else {
                    write_text_with_highlights(
                        &mut out,
                        range,
                        text,
                        &source,
                        &spans,
                        include_highlights,
                    );
                }
            }
            Event::Code(code) => {
                out.push_str("<code>");
                out.push_str(&esc(code));
                out.push_str("</code>");
            }
            Event::InlineMath(math) => {
                out.push_str("<span class=\"math\">");
                out.push_str(&esc(math));
                out.push_str("</span>");
            }
            Event::DisplayMath(math) => {
                out.push_str("<div class=\"math\">");
                out.push_str(&esc(math));
                out.push_str("</div>\n");
            }
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push_str("<br>"),
            Event::Rule => out.push_str("<hr>\n"),
            Event::Html(html) | Event::InlineHtml(html) => {
                out.push_str(&render_raw_html(
                    html,
                    images,
                    video_assets,
                    source_url,
                    &mut raw_state,
                ));
            }
            Event::FootnoteReference(_) => {}
            _ => {}
        }
        i += 1;
    }
    out
}
