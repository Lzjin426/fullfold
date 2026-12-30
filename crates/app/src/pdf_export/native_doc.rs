//! 跨平台 A4 文档模型：把 `PdfDocument` + 本地图片/视频降级/高亮批注解析为块与内联样式，
//! 供 macOS CoreGraphics/CoreText 原生渲染器使用，纯逻辑可在 Windows 单测。

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use fullfold_core::highlight::normalize_color_key;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::css::format_date;
use super::markdown::{
    collect_outline, highlight_spans, hl_color_at, mask_duplicate_title, paragraph_single_image,
    resolve_asset, HlSpan, SourceTextMap,
};
use super::native_html::parse_sanitized_html;
use super::raw_html::{render_raw_html, RawHtmlState};
use super::{normalize_image_dest, source_domain, PdfDocument, PdfImageAsset, PdfVideoAsset};

pub(crate) use super::native_types::*;

/// 正文链接只允许 http/https/mailto，与 HTML 版清洗规则一致。
pub(super) fn safe_link_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:"))
    {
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

#[derive(Clone, Default)]
struct InlineStyle {
    bold: usize,
    italic: usize,
    strike: usize,
    code: bool,
    link: Option<String>,
    math: bool,
    muted: bool,
}

impl InlineStyle {
    fn span(&self, text: &str, highlight: Option<String>) -> InlineSpan {
        InlineSpan {
            text: text.to_string(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code: self.code,
            link: self.link.clone(),
            highlight,
            math: self.math,
            muted: self.muted,
        }
    }
}

fn push_span(out: &mut Vec<InlineSpan>, text: &str, style: &InlineStyle, highlight: Option<String>) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.bold == (style.bold > 0)
            && last.italic == (style.italic > 0)
            && last.strike == (style.strike > 0)
            && last.code == style.code
            && last.link == style.link
            && last.highlight == highlight
            && last.math == style.math
            && last.muted == style.muted
        {
            last.text.push_str(text);
            return;
        }
    }
    out.push(style.span(text, highlight));
}

fn push_marked_text(
    out: &mut Vec<InlineSpan>,
    raw_range: &Range<usize>,
    text: &str,
    source: &str,
    spans: &[HlSpan],
    apply: bool,
    style: &InlineStyle,
) {
    if !apply || spans.is_empty() {
        push_span(out, text, style, None);
        return;
    }
    let raw = source.get(raw_range.clone()).unwrap_or("");
    let map = SourceTextMap::new(raw, text);
    let mut cur = raw_range.start;
    while cur < raw_range.end {
        let color = hl_color_at(spans, cur).map(str::to_string);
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
            push_span(out, &text[a..b], style, color);
        }
        cur = next;
    }
}

fn resolve_native_image(
    dest: &str,
    images: &HashMap<String, PdfImageAsset>,
) -> Option<NativeImage> {
    let asset = resolve_asset(dest, images)?;
    let norm = normalize_image_dest(dest)?;
    let key = if images.contains_key(&norm) {
        norm
    } else {
        norm.rsplit('/').next().unwrap_or(&norm).to_string()
    };
    Some(NativeImage {
        key,
        width: asset.width,
        height: asset.height,
    })
}

fn figure_from_dest(
    dest: &str,
    alt: &str,
    images: &HashMap<String, PdfImageAsset>,
    portrait_override: Option<bool>,
) -> NativeBlock {
    let alt_trim = alt.trim();
    let Some(image) = resolve_native_image(dest, images) else {
        let label = if alt_trim.is_empty() {
            crate::i18n::t("图片未保存到本地").to_string()
        } else {
            alt_trim.to_string()
        };
        return NativeBlock::MissingImage(label);
    };
    let portrait = portrait_override.unwrap_or(image.height > image.width);
    NativeBlock::Figure(FigureBlock {
        image,
        alt: alt_trim.to_string(),
        portrait,
    })
}

struct ListState {
    ordered: bool,
    items: Vec<Vec<InlineSpan>>,
    current: Option<Vec<InlineSpan>>,
}

struct TableState {
    head: Vec<Vec<Vec<InlineSpan>>>,
    rows: Vec<Vec<Vec<InlineSpan>>>,
    row: Option<Vec<Vec<InlineSpan>>>,
    cell: Option<Vec<InlineSpan>>,
}

struct MarkdownBuilder<'a> {
    blocks: Vec<NativeBlock>,
    para_spans: Vec<InlineSpan>,
    in_blockquote: bool,
    list: Option<ListState>,
    table: Option<TableState>,
    heading: Option<(u8, Vec<InlineSpan>)>,
    code_block: Option<(String, String)>,
    style: InlineStyle,
    link_stack: Vec<Option<String>>,
    images: &'a HashMap<String, PdfImageAsset>,
    videos: &'a HashMap<String, PdfVideoAsset>,
    source_url: &'a str,
    source: &'a str,
    highlights: &'a [HlSpan],
    include_hl: bool,
    raw_state: RawHtmlState,
}

impl<'a> MarkdownBuilder<'a> {
    fn target(&mut self) -> &mut Vec<InlineSpan> {
        if let Some((_, spans)) = self.heading.as_mut() {
            return spans;
        }
        if let Some(table) = self.table.as_mut() {
            if let Some(cell) = table.cell.as_mut() {
                return cell;
            }
        }
        if let Some(list) = self.list.as_mut() {
            if let Some(item) = list.current.as_mut() {
                return item;
            }
        }
        &mut self.para_spans
    }

    fn flush_para(&mut self) {
        if self.para_spans.is_empty() {
            return;
        }
        let spans = std::mem::take(&mut self.para_spans);
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return;
        }
        if self.in_blockquote {
            self.blocks.push(NativeBlock::BlockQuote(spans));
        } else {
            self.blocks.push(NativeBlock::Paragraph(spans));
        }
    }

    fn flush_idle_para(&mut self) {
        if self.heading.is_some()
            || self.table.is_some()
            || self.list.is_some()
            || self.code_block.is_some()
        {
            return;
        }
        self.flush_para();
    }

    fn start_heading(&mut self, level: HeadingLevel) {
        self.flush_idle_para();
        let lvl = match level {
            HeadingLevel::H1 | HeadingLevel::H2 => 2,
            HeadingLevel::H3 => 3,
            _ => 4,
        };
        self.heading = Some((lvl, Vec::new()));
    }

    fn end_heading(&mut self) {
        if let Some((level, spans)) = self.heading.take() {
            let text = spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>()
                .trim()
                .to_string();
            if !text.is_empty() {
                self.blocks.push(NativeBlock::Heading { level, text });
            }
        }
    }

    fn start_list(&mut self, ordered: bool) {
        if self.list.is_none() {
            self.flush_idle_para();
            self.list = Some(ListState {
                ordered,
                items: Vec::new(),
                current: None,
            });
        }
    }

    fn end_list(&mut self) {
        if let Some(list) = self.list.take() {
            if !list.items.is_empty() {
                self.blocks.push(NativeBlock::List(ListBlock {
                    ordered: list.ordered,
                    items: list.items,
                }));
            }
        }
    }

    fn start_code_block(&mut self, lang: String) {
        self.flush_idle_para();
        self.code_block = Some((lang, String::new()));
    }

    fn end_code_block(&mut self) {
        if let Some((lang, mut text)) = self.code_block.take() {
            while text.ends_with('\n') || text.ends_with('\r') {
                text.pop();
            }
            self.blocks.push(NativeBlock::CodeBlock { lang, text });
        }
    }

    fn start_table(&mut self) {
        self.flush_idle_para();
        self.table = Some(TableState {
            head: Vec::new(),
            rows: Vec::new(),
            row: None,
            cell: None,
        });
    }

    fn start_table_head(&mut self) {
        if let Some(table) = self.table.as_mut() {
            table.row = Some(Vec::new());
        }
    }

    fn end_table_head(&mut self) {
        if let Some(table) = self.table.as_mut() {
            if let Some(row) = table.row.take() {
                if !row.is_empty() {
                    table.head.push(row);
                }
            }
        }
    }

    fn start_table_row(&mut self) {
        if let Some(table) = self.table.as_mut() {
            table.row = Some(Vec::new());
        }
    }

    fn end_table_row(&mut self) {
        if let Some(table) = self.table.as_mut() {
            if let Some(row) = table.row.take() {
                if !row.is_empty() {
                    table.rows.push(row);
                }
            }
        }
    }

    fn start_table_cell(&mut self) {
        if let Some(table) = self.table.as_mut() {
            table.cell = Some(Vec::new());
        }
    }

    fn end_table_cell(&mut self) {
        if let Some(table) = self.table.as_mut() {
            if let Some(cell) = table.cell.take() {
                if let Some(row) = table.row.as_mut() {
                    row.push(cell);
                }
            }
        }
    }

    fn end_table(&mut self) {
        if let Some(mut table) = self.table.take() {
            if let Some(cell) = table.cell.take() {
                if let Some(row) = table.row.as_mut() {
                    row.push(cell);
                }
            }
            if let Some(row) = table.row.take() {
                if !row.is_empty() {
                    table.rows.push(row);
                }
            }
            if !table.head.is_empty() || !table.rows.is_empty() {
                self.blocks.push(NativeBlock::Table(TableBlock {
                    head: table.head,
                    rows: table.rows,
                }));
            }
        }
    }

    fn append_pieces(&mut self, pieces: Vec<HtmlPiece>) {
        for piece in pieces {
            match piece {
                HtmlPiece::Inline(spans) => {
                    if !spans.is_empty() {
                        self.target().extend(spans);
                    }
                }
                HtmlPiece::Block(block) => {
                    if self.heading.is_none()
                        && self.table.is_none()
                        && self.list.is_none()
                        && self.code_block.is_none()
                    {
                        self.flush_para();
                    }
                    self.blocks.push(block);
                }
            }
        }
    }
}

fn build_summary(doc: &PdfDocument<'_>) -> Option<SummaryBlock> {
    if !doc.include_highlights || doc.highlights.is_empty() {
        return None;
    }
    let source = mask_duplicate_title(doc.body_markdown, doc.title);
    let outline = collect_outline(&source);
    let note_count = doc
        .highlights
        .iter()
        .filter(|h| !h.note.trim().is_empty())
        .count();
    let domain = doc
        .source_url
        .and_then(source_domain)
        .unwrap_or_else(|| crate::i18n::t("本地剪藏").to_string());
    let meta = format!(
        "{}　/　{} {}　{} {}",
        doc.title.trim(),
        doc.highlights.len(),
        crate::i18n::t("处高亮"),
        note_count,
        crate::i18n::t("条批注"),
    );
    let mut items = Vec::new();
    for (idx, hl) in doc.highlights.iter().enumerate() {
        let color = normalize_color_key(&hl.color).to_string();
        let heading = outline
            .headings
            .iter()
            .rev()
            .find(|(end, _)| *end <= hl.start)
            .map(|(_, text)| text.clone());
        let label = heading.unwrap_or_else(|| crate::i18n::t("文首").to_string());
        let para_no = outline
            .paragraphs
            .iter()
            .find(|(range, _)| range.contains(&hl.start))
            .map(|(_, n)| *n)
            .or_else(|| {
                outline
                    .paragraphs
                    .iter()
                    .filter(|(range, _)| range.start <= hl.start)
                    .map(|(_, n)| *n)
                    .max()
            })
            .unwrap_or(0);
        let quote = if hl.quote.trim().is_empty() {
            crate::i18n::t("（无引文）").to_string()
        } else {
            hl.quote.trim().to_string()
        };
        let meta_item = if para_no > 0 {
            crate::i18n::tf("第 {n} 段", &[("n", para_no.to_string())])
        } else {
            crate::i18n::t("网页快照标注").to_string()
        };
        items.push(SummaryItem {
            number: idx + 1,
            label,
            quote,
            note: hl.note.trim().to_string(),
            meta: meta_item,
            color,
        });
    }
    Some(SummaryBlock {
        domain,
        title: crate::i18n::t("高亮与批注").to_string(),
        meta,
        items,
    })
}

pub(crate) fn build_native_document(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
) -> NativeDocument {
    let domain = doc
        .source_url
        .and_then(source_domain)
        .unwrap_or_else(|| crate::i18n::t("本地剪藏").to_string());
    let title = if doc.title.trim().is_empty() {
        crate::i18n::t("未命名剪藏").to_string()
    } else {
        doc.title.trim().to_string()
    };
    let mut blocks = vec![
        NativeBlock::Eyebrow(domain.clone()),
        NativeBlock::Title(title.clone()),
    ];
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = doc.author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(author.to_string());
    }
    if let Some(date) = doc.published_at.map(format_date).filter(|s| !s.is_empty()) {
        meta_parts.push(date);
    }
    if !meta_parts.is_empty() {
        blocks.push(NativeBlock::Meta(meta_parts.join("　　")));
    }
    if !doc.note.trim().is_empty() {
        blocks.push(NativeBlock::Note(NoteBlock {
            label: crate::i18n::t("备注").to_string(),
            text: doc.note.trim().to_string(),
        }));
    }

    let source = mask_duplicate_title(doc.body_markdown, doc.title);
    let hl_spans = highlight_spans(doc.highlights, source.len(), doc.include_highlights);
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
    if let Some(cover) = doc.cover_key {
        if !referenced.contains(&cover.replace('\\', "/"))
            && resolve_asset(cover, images).is_some()
        {
            blocks.push(figure_from_dest(cover, "", images, None));
        }
    }

    let mut builder = MarkdownBuilder {
        blocks: Vec::new(),
        para_spans: Vec::new(),
        in_blockquote: false,
        list: None,
        table: None,
        heading: None,
        code_block: None,
        style: InlineStyle::default(),
        link_stack: Vec::new(),
        images,
        videos: doc.video_assets,
        source_url: doc.source_url.unwrap_or(""),
        source: &source,
        highlights: &hl_spans,
        include_hl: doc.include_highlights,
        raw_state: RawHtmlState::default(),
    };

    let mut i = 0usize;
    while i < events.len() {
        let (event, range) = &events[i];
        if builder.raw_state.is_collecting()
            && !matches!(event, Event::Html(_) | Event::InlineHtml(_))
        {
            i += 1;
            continue;
        }
        match event {
            Event::Start(Tag::Paragraph) => {
                if builder.heading.is_none()
                    && builder.table.is_none()
                    && builder.list.is_none()
                    && builder.code_block.is_none()
                {
                    if let Some((end, img)) = paragraph_single_image(&events, i) {
                        builder.flush_para();
                        builder.blocks.push(figure_from_dest(
                            &img.dest,
                            &img.alt,
                            images,
                            None,
                        ));
                        i = end + 1;
                        continue;
                    }
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if builder.list.is_none()
                    && builder.table.is_none()
                    && builder.heading.is_none()
                    && builder.code_block.is_none()
                {
                    builder.flush_para();
                }
            }
            Event::Start(Tag::Heading { level, .. }) => builder.start_heading(*level),
            Event::End(TagEnd::Heading(_)) => builder.end_heading(),
            Event::Start(Tag::BlockQuote(_)) => {
                builder.flush_idle_para();
                builder.in_blockquote = true;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                builder.flush_para();
                builder.in_blockquote = false;
            }
            Event::Start(Tag::List(start)) => builder.start_list(start.is_some()),
            Event::End(TagEnd::List(_)) => builder.end_list(),
            Event::Start(Tag::Item) => {
                if let Some(list) = builder.list.as_mut() {
                    list.current = Some(Vec::new());
                }
            }
            Event::End(TagEnd::Item) => {
                if let Some(list) = builder.list.as_mut() {
                    if let Some(spans) = list.current.take() {
                        if !spans.iter().all(|s| s.text.trim().is_empty()) {
                            list.items.push(spans);
                        }
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(|c: char| {
                            !c.is_alphanumeric() && c != '-' && c != '+' && c != '#'
                        })
                        .to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                builder.start_code_block(lang);
            }
            Event::End(TagEnd::CodeBlock) => builder.end_code_block(),
            Event::Start(Tag::Table(_)) => builder.start_table(),
            Event::End(TagEnd::Table) => builder.end_table(),
            Event::Start(Tag::TableHead) => builder.start_table_head(),
            Event::End(TagEnd::TableHead) => builder.end_table_head(),
            Event::Start(Tag::TableRow) => builder.start_table_row(),
            Event::End(TagEnd::TableRow) => builder.end_table_row(),
            Event::Start(Tag::TableCell) => builder.start_table_cell(),
            Event::End(TagEnd::TableCell) => builder.end_table_cell(),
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
                let text = if alt.trim().is_empty() {
                    if resolve_native_image(&dest, images).is_some() {
                        "[图片]".to_string()
                    } else {
                        crate::i18n::t("图片未保存到本地").to_string()
                    }
                } else {
                    alt.trim().to_string()
                };
                let style = builder.style.clone();
                push_span(builder.target(), &text, &style, None);
                i += 1;
                continue;
            }
            Event::End(TagEnd::Image) => {}
            Event::Html(html) | Event::InlineHtml(html) => {
                let sanitized = render_raw_html(
                    html,
                    images,
                    builder.videos,
                    builder.source_url,
                    &mut builder.raw_state,
                );
                if !sanitized.is_empty() {
                    let pieces = parse_sanitized_html(&sanitized, images);
                    builder.append_pieces(pieces);
                }
            }
            Event::Rule => {
                builder.flush_idle_para();
                builder.blocks.push(NativeBlock::HorizontalRule);
            }
            Event::Text(text) => {
                if let Some((_, code)) = builder.code_block.as_mut() {
                    code.push_str(text);
                } else {
                    let style = builder.style.clone();
                    let source_ref = builder.source;
                    let highlights = builder.highlights;
                    let include = builder.include_hl;
                    let target = builder.target();
                    push_marked_text(target, range, text, source_ref, highlights, include, &style);
                }
            }
            Event::Code(code) => {
                let mut style = builder.style.clone();
                style.code = true;
                push_span(builder.target(), code, &style, None);
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                let mut style = builder.style.clone();
                style.math = true;
                push_span(builder.target(), math, &style, None);
            }
            Event::SoftBreak => {
                let style = builder.style.clone();
                push_span(builder.target(), " ", &style, None);
            }
            Event::HardBreak => {
                let style = builder.style.clone();
                push_span(builder.target(), "\n", &style, None);
            }
            Event::TaskListMarker(done) => {
                let style = builder.style.clone();
                push_span(builder.target(), if *done { "☑ " } else { "☐ " }, &style, None);
            }
            Event::Start(Tag::Strong) => builder.style.bold += 1,
            Event::End(TagEnd::Strong) => {
                builder.style.bold = builder.style.bold.saturating_sub(1)
            }
            Event::Start(Tag::Emphasis) => builder.style.italic += 1,
            Event::End(TagEnd::Emphasis) => {
                builder.style.italic = builder.style.italic.saturating_sub(1)
            }
            Event::Start(Tag::Strikethrough) => builder.style.strike += 1,
            Event::End(TagEnd::Strikethrough) => {
                builder.style.strike = builder.style.strike.saturating_sub(1)
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                builder.link_stack.push(builder.style.link.clone());
                builder.style.link = safe_link_url(dest_url);
            }
            Event::End(TagEnd::Link) => {
                builder.style.link = builder.link_stack.pop().flatten();
            }
            _ => {}
        }
        i += 1;
    }
    builder.flush_para();
    if let Some(list) = builder.list.take() {
        if !list.items.is_empty() {
            builder.blocks.push(NativeBlock::List(ListBlock {
                ordered: list.ordered,
                items: list.items,
            }));
        }
    }
    if let Some(table) = builder.table.take() {
        if !table.head.is_empty() || !table.rows.is_empty() {
            builder.blocks.push(NativeBlock::Table(TableBlock {
                head: table.head,
                rows: table.rows,
            }));
        }
    }
    blocks.append(&mut builder.blocks);
    if let Some(summary) = build_summary(doc) {
        blocks.push(NativeBlock::PageBreak);
        blocks.push(NativeBlock::Summary(summary));
    }
    NativeDocument {
        blocks,
        title,
        domain,
    }
}
