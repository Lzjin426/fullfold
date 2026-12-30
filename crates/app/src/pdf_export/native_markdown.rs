//! Markdown → 原生块模型：嵌套列表栈、任务列表、多段落列表项、行内/链接图片与超时检查。

use std::collections::HashMap;
use std::ops::Range;
use std::time::Instant;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::markdown::{hl_color_at, HlSpan, SourceTextMap};
use super::native_doc::{
    figure_from_dest_with_link, resolve_native_image, safe_link_url, HtmlPiece,
    InlineSpan, ListBlock, ListItem, ListItemBlock, NativeBlock, TableBlock,
};
use super::native_html::parse_sanitized_html;
use super::raw_html::{render_raw_html, RawHtmlState};
use super::{PdfDocument, PdfImageAsset, PdfVideoAsset};
use crate::platform::pdf::check_pdf_elapsed;

#[derive(Clone, Default)]
pub(super) struct InlineStyle {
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

struct ListItemBuilder {
    task: Option<bool>,
    blocks: Vec<ListItemBlock>,
    para: Vec<InlineSpan>,
}

struct ListState {
    ordered: bool,
    start: u64,
    items: Vec<ListItem>,
    current: Option<ListItemBuilder>,
}

struct TableState {
    head: Vec<Vec<Vec<InlineSpan>>>,
    rows: Vec<Vec<Vec<InlineSpan>>>,
    row: Option<Vec<Vec<InlineSpan>>>,
    cell: Option<Vec<InlineSpan>>,
}

fn flush_item_para(item: &mut ListItemBuilder) {
    if item.para.is_empty() {
        return;
    }
    let spans = std::mem::take(&mut item.para);
    if spans.iter().all(|s| s.text.trim().is_empty()) {
        return;
    }
    item.blocks.push(ListItemBlock::Paragraph(spans));
}

fn finish_item(mut item: ListItemBuilder) -> Option<ListItem> {
    flush_item_para(&mut item);
    if item.blocks.is_empty() && item.task.is_none() {
        return None;
    }
    Some(ListItem {
        task: item.task,
        blocks: item.blocks,
    })
}

fn block_to_item_block(block: NativeBlock, blocks: &mut Vec<ListItemBlock>) {
    match block {
        NativeBlock::Paragraph(spans) | NativeBlock::BlockQuote(spans) => {
            blocks.push(ListItemBlock::Paragraph(spans));
        }
        NativeBlock::List(list) => blocks.push(ListItemBlock::List(list)),
        NativeBlock::Figure(fig) => blocks.push(ListItemBlock::Figure(fig)),
        NativeBlock::CodeBlock { text, .. } => blocks.push(ListItemBlock::Paragraph(vec![
            InlineSpan {
                text,
                code: true,
                ..Default::default()
            },
        ])),
        NativeBlock::MissingImage(label) => blocks.push(ListItemBlock::Paragraph(vec![
            InlineSpan {
                text: label,
                muted: true,
                ..Default::default()
            },
        ])),
        _ => {}
    }
}

struct MarkdownBuilder<'a> {
    blocks: Vec<NativeBlock>,
    para_spans: Vec<InlineSpan>,
    in_blockquote: bool,
    lists: Vec<ListState>,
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
    fn in_list(&self) -> bool {
        !self.lists.is_empty()
    }

    fn target(&mut self) -> &mut Vec<InlineSpan> {
        if let Some((_, spans)) = self.heading.as_mut() {
            return spans;
        }
        if let Some(table) = self.table.as_mut() {
            if let Some(cell) = table.cell.as_mut() {
                return cell;
            }
        }
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                return &mut item.para;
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
            || self.in_list()
            || self.code_block.is_some()
        {
            return;
        }
        self.flush_para();
    }

    fn flush_current_item_para(&mut self) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                flush_item_para(item);
            }
        }
    }

    fn end_paragraph(&mut self) {
        if self.heading.is_some() || self.table.is_some() || self.code_block.is_some() {
            return;
        }
        if self.in_list() {
            self.flush_current_item_para();
        } else {
            self.flush_para();
        }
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

    fn start_list(&mut self, ordered: bool, start: u64) {
        if self.lists.is_empty() {
            self.flush_idle_para();
        } else {
            self.flush_current_item_para();
        }
        self.lists.push(ListState {
            ordered,
            start,
            items: Vec::new(),
            current: None,
        });
    }

    fn end_list(&mut self) {
        let Some(mut list) = self.lists.pop() else {
            return;
        };
        if let Some(item) = list.current.take().and_then(finish_item) {
            list.items.push(item);
        }
        if list.items.is_empty() {
            return;
        }
        let block = ListBlock {
            ordered: list.ordered,
            start: list.start,
            items: list.items,
        };
        if let Some(parent) = self.lists.last_mut() {
            if let Some(parent_item) = parent.current.as_mut() {
                parent_item.blocks.push(ListItemBlock::List(block));
            } else {
                parent.items.push(ListItem {
                    task: None,
                    blocks: vec![ListItemBlock::List(block)],
                });
            }
        } else {
            self.blocks.push(NativeBlock::List(block));
        }
    }

    fn start_item(&mut self) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.take().and_then(finish_item) {
                list.items.push(item);
            }
            list.current = Some(ListItemBuilder {
                task: None,
                blocks: Vec::new(),
                para: Vec::new(),
            });
        }
    }

    fn end_item(&mut self) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.take().and_then(finish_item) {
                list.items.push(item);
            }
        }
    }

    fn mark_task(&mut self, done: bool) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                item.task = Some(done);
                return;
            }
        }
        let style = self.style.clone();
        push_span(self.target(), if done { "☑ " } else { "☐ " }, &style, None);
    }

    fn emit_image_block(&mut self, block: NativeBlock) {
        if self.in_list() {
            self.flush_current_item_para();
            let mut fallback = None;
            if let Some(list) = self.lists.last_mut() {
                if let Some(item) = list.current.as_mut() {
                    match block {
                        NativeBlock::Figure(fig) => item.blocks.push(ListItemBlock::Figure(fig)),
                        NativeBlock::MissingImage(label) => {
                            if !label.trim().is_empty() {
                                item.para.push(InlineSpan {
                                    text: label,
                                    muted: true,
                                    ..Default::default()
                                });
                            }
                        }
                        other => block_to_item_block(other, &mut item.blocks),
                    }
                } else {
                    fallback = Some(block);
                }
            }
            if let Some(other) = fallback {
                self.flush_para();
                self.blocks.push(other);
            }
            return;
        }
        self.flush_para();
        self.blocks.push(block);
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
                    if self.in_list() {
                        self.emit_image_block(block);
                    } else {
                        self.flush_para();
                        self.blocks.push(block);
                    }
                }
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

    fn finish(&mut self) {
        while !self.lists.is_empty() {
            self.end_list();
        }
        self.flush_para();
        self.end_table();
        self.end_heading();
        self.end_code_block();
    }
}

pub(super) fn build_markdown_blocks(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
    source: &str,
    hl_spans: &[HlSpan],
    started: Instant,
) -> Result<Vec<NativeBlock>, String> {
    check_pdf_elapsed(started)?;
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    let events: Vec<(Event<'_>, Range<usize>)> =
        Parser::new_ext(source, options).into_offset_iter().collect();
    let mut builder = MarkdownBuilder {
        blocks: Vec::new(),
        para_spans: Vec::new(),
        in_blockquote: false,
        lists: Vec::new(),
        table: None,
        heading: None,
        code_block: None,
        style: InlineStyle::default(),
        link_stack: Vec::new(),
        images,
        videos: doc.video_assets,
        source_url: doc.source_url.unwrap_or(""),
        source,
        highlights: hl_spans,
        include_hl: doc.include_highlights,
        raw_state: RawHtmlState::default(),
    };
    let mut i = 0usize;
    while i < events.len() {
        check_pdf_elapsed(started)?;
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
                    && !builder.in_list()
                    && builder.code_block.is_none()
                {
                    builder.flush_para();
                }
            }
            Event::End(TagEnd::Paragraph) => builder.end_paragraph(),
            Event::Start(Tag::Heading { level, .. }) => builder.start_heading(*level),
            Event::End(TagEnd::Heading(_)) => builder.end_heading(),
            Event::Start(Tag::BlockQuote(_)) => {
                builder.flush_idle_para();
                builder.flush_current_item_para();
                builder.in_blockquote = true;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                builder.flush_para();
                builder.in_blockquote = false;
            }
            Event::Start(Tag::List(start)) => builder.start_list(start.is_some(), start.unwrap_or(1)),
            Event::End(TagEnd::List(_)) => builder.end_list(),
            Event::Start(Tag::Item) => builder.start_item(),
            Event::End(TagEnd::Item) => builder.end_item(),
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
                let alt_trim = alt.trim().to_string();
                let link = builder.style.link.clone();
                if builder.heading.is_some() || builder.table.is_some() {
                    let label = if alt_trim.is_empty() {
                        if resolve_native_image(&dest, images).is_some() {
                            "[图片]".to_string()
                        } else {
                            crate::i18n::t("图片未保存到本地").to_string()
                        }
                    } else {
                        alt_trim
                    };
                    let style = builder.style.clone();
                    let target = builder.target();
                    push_span(target, &label, &style, None);
                } else {
                    let block = figure_from_dest_with_link(&dest, &alt_trim, images, None, link);
                    builder.emit_image_block(block);
                }
                i += 1;
                continue;
            }
            Event::End(TagEnd::Image) => {}
            Event::Html(html) | Event::InlineHtml(html) => {
                let sanitized = render_raw_html(
                    html,
                    builder.images,
                    builder.videos,
                    builder.source_url,
                    &mut builder.raw_state,
                );
                if !sanitized.is_empty() {
                    let pieces = parse_sanitized_html(&sanitized, builder.images);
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
            Event::TaskListMarker(done) => builder.mark_task(*done),
            Event::Start(Tag::Strong) => builder.style.bold += 1,
            Event::End(TagEnd::Strong) => builder.style.bold = builder.style.bold.saturating_sub(1),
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
    check_pdf_elapsed(started)?;
    builder.finish();
    Ok(builder.blocks)
}
