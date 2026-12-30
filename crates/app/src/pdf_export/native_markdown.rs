//! Markdown → 原生块模型：嵌套列表栈、任务列表、多段落列表项、行内/链接图片与超时检查。

use std::collections::HashMap;
use std::ops::Range;
use std::time::Instant;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::markdown::HlSpan;
use super::native_doc::{
    figure_from_dest_with_link, resolve_native_image, safe_link_url, HtmlPiece,
    InlineSpan, ListBlock, ListItem, ListItemBlock, NativeBlock, TableBlock,
};
use super::native_html::parse_sanitized_html;
use super::native_inline_style::{push_marked_text, push_span, InlineStyle};
use super::native_raw_inline::{
    RawInlineAction, RawInlineState, RawStyle, is_raw_inline_boundary,
    raw_inline_close_ahead,
};
use super::raw_html::{mask_unclosed_raw_blocks, render_raw_html_complete};
use super::{PdfDocument, PdfImageAsset, PdfVideoAsset};
use crate::platform::pdf::check_pdf_elapsed;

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
        NativeBlock::Paragraph(spans) => blocks.push(ListItemBlock::Paragraph(spans)),
        NativeBlock::List(list) => blocks.push(ListItemBlock::List(list)),
        NativeBlock::Figure(fig) => blocks.push(ListItemBlock::Figure(fig)),
        other => blocks.push(ListItemBlock::Block(Box::new(other))),
    }
}

struct MarkdownBuilder<'a> {
    blocks: Vec<NativeBlock>,
    para_spans: Vec<InlineSpan>,
    quote_stack: Vec<usize>,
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
    quote_spans: Vec<InlineSpan>,
    raw_inline: RawInlineState,
    html_block_buffer: String,
    html_block_active: bool,
}

impl<'a> MarkdownBuilder<'a> {
    fn in_list(&self) -> bool {
        !self.lists.is_empty()
    }

    fn in_blockquote(&self) -> bool {
        !self.quote_stack.is_empty()
    }

    /// 当前最内层引用是否拥有正文：引用内新开的列表优先拿到文字，避免列表项被拼进引用段落。
    fn quote_owns_text(&self) -> bool {
        self.quote_stack
            .last()
            .is_some_and(|depth| self.lists.len() <= *depth)
    }

    fn target(&mut self) -> &mut Vec<InlineSpan> {
        let quote_owns = self.quote_owns_text();
        let in_quote = self.in_blockquote();
        if let Some((_, spans)) = self.heading.as_mut() {
            return spans;
        }
        if let Some(table) = self.table.as_mut() {
            if let Some(cell) = table.cell.as_mut() {
                return cell;
            }
        }
        if quote_owns {
            return &mut self.quote_spans;
        }
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                return &mut item.para;
            }
        }
        if in_quote {
            return &mut self.quote_spans;
        }
        &mut self.para_spans
    }

    fn style_with_raw(&self, raw: &RawStyle) -> InlineStyle {
        let mut style = self.style.clone();
        style.bold += raw.bold;
        style.italic += raw.italic;
        style.strike += raw.strike;
        style.code |= raw.code;
        style.muted |= raw.muted;
        if style.link.is_none() {
            style.link = raw.link.clone();
        }
        style
    }

    fn effective_style(&self) -> InlineStyle {
        self.style_with_raw(&self.raw_inline.style)
    }

    fn flush_para(&mut self) {
        if self.para_spans.is_empty() {
            return;
        }
        let spans = std::mem::take(&mut self.para_spans);
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return;
        }
        self.blocks.push(NativeBlock::Paragraph(spans));
    }


    fn flush_current_item_para(&mut self) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                flush_item_para(item);
            }
        }
    }

    fn take_quote_block(&mut self) -> Option<NativeBlock> {
        if self.quote_spans.is_empty() {
            return None;
        }
        let spans = std::mem::take(&mut self.quote_spans);
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            None
        } else {
            Some(NativeBlock::BlockQuote(spans))
        }
    }

    fn push_block_to_context(&mut self, block: NativeBlock) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                flush_item_para(item);
                block_to_item_block(block, &mut item.blocks);
                return;
            }
        }
        self.flush_para();
        self.blocks.push(block);
    }

    fn flush_quote_block(&mut self) {
        if let Some(block) = self.take_quote_block() {
            self.push_block_to_context(block);
        }
    }

    fn push_block_flow(&mut self, block: NativeBlock) {
        if self.quote_owns_text() {
            self.flush_quote_block();
        }
        self.push_block_to_context(block);
    }

    fn flush_before_block(&mut self) {
        if self.quote_owns_text() {
            self.flush_quote_block();
        }
        if self.in_list() {
            self.flush_current_item_para();
        } else if !self.in_blockquote() {
            self.flush_para();
        }
        self.raw_inline = RawInlineState::default();
    }

    fn end_paragraph(&mut self) {
        if self.heading.is_some() || self.table.is_some() || self.code_block.is_some() {
            return;
        }
        if self.quote_owns_text() {
            self.flush_quote_block();
        } else if self.in_list() {
            self.flush_current_item_para();
        } else if !self.in_blockquote() {
            self.flush_para();
        }
        self.raw_inline = RawInlineState::default();
    }

    fn flush_html_block(&mut self) {
        self.html_block_active = false;
        self.raw_inline = RawInlineState::default();
        let raw = std::mem::take(&mut self.html_block_buffer);
        if raw.trim().is_empty() {
            return;
        }
        let sanitized = render_raw_html_complete(
            &raw,
            self.images,
            self.videos,
            self.source_url,
        );
        if sanitized.trim().is_empty() {
            return;
        }
        let pieces = parse_sanitized_html(&sanitized, self.images);
        self.append_pieces(pieces);
    }

    fn apply_raw_fragment(&mut self, fragment: &str, raw: &RawStyle) {
        let sanitized = render_raw_html_complete(
            fragment,
            self.images,
            self.videos,
            self.source_url,
        );
        if sanitized.trim().is_empty() {
            return;
        }
        let pieces = parse_sanitized_html(&sanitized, self.images);
        let link = self.style_with_raw(raw).link;
        for mut piece in pieces {
            match &mut piece {
                HtmlPiece::Block(NativeBlock::Figure(fig)) => {
                    if fig.link.is_none() && link.is_some() {
                        fig.link = link.clone();
                    }
                }
                HtmlPiece::Block(NativeBlock::VideoCard(card)) => {
                    if card.link.is_none() && link.is_some() {
                        card.link = link.clone();
                    }
                }
                HtmlPiece::Inline(spans) => {
                    if let Some(link) = link.as_ref() {
                        for span in spans.iter_mut() {
                            if span.link.is_none() {
                                span.link = Some(link.clone());
                            }
                        }
                    }
                }
                _ => {}
            }
            self.append_pieces(vec![piece]);
        }
    }

    fn process_raw_inline_event(&mut self, html: &str) {
        let mut actions = Vec::new();
        self.raw_inline.process(html, &mut actions);
        for action in actions {
            match action {
                RawInlineAction::Text(text, raw) => {
                    let style = self.style_with_raw(&raw);
                    let target = self.target();
                    push_span(target, &text, &style, None);
                }
                RawInlineAction::Break(raw) => {
                    let style = self.style_with_raw(&raw);
                    let target = self.target();
                    push_span(target, "\n", &style, None);
                }
                RawInlineAction::Fragment(fragment, raw) => {
                    self.apply_raw_fragment(&fragment, &raw);
                }
            }
        }
    }

    fn start_heading(&mut self, level: HeadingLevel) {
        self.flush_before_block();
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
                let block = NativeBlock::Heading { level, text };
                self.push_block_flow(block);
            }
        }
        self.raw_inline = RawInlineState::default();
    }

    fn start_list(&mut self, ordered: bool, start: u64) {
        if self.quote_owns_text() {
            self.flush_quote_block();
        }
        if self.in_list() {
            self.flush_current_item_para();
        } else if !self.in_blockquote() {
            self.flush_para();
        }
        self.raw_inline = RawInlineState::default();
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
        self.raw_inline = RawInlineState::default();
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
        self.raw_inline = RawInlineState::default();
    }

    fn mark_task(&mut self, done: bool) {
        if let Some(list) = self.lists.last_mut() {
            if let Some(item) = list.current.as_mut() {
                item.task = Some(done);
                return;
            }
        }
        let style = self.effective_style();
        push_span(self.target(), if done { "☑ " } else { "☐ " }, &style, None);
    }

    fn emit_image_block(&mut self, block: NativeBlock) {
        self.push_block_flow(block);
    }

    fn append_pieces(&mut self, pieces: Vec<HtmlPiece>) {
        for piece in pieces {
            match piece {
                HtmlPiece::Inline(spans) => {
                    if !spans.is_empty() {
                        self.target().extend(spans);
                    }
                }
                HtmlPiece::Block(block) => self.push_block_flow(block),
            }
        }
    }

    fn start_code_block(&mut self, lang: String) {
        self.flush_before_block();
        self.code_block = Some((lang, String::new()));
    }

    fn end_code_block(&mut self) {
        if let Some((lang, mut text)) = self.code_block.take() {
            while text.ends_with('\n') || text.ends_with('\r') {
                text.pop();
            }
            let block = NativeBlock::CodeBlock { lang, text };
            self.push_block_flow(block);
        }
    }

    fn start_table(&mut self) {
        self.flush_before_block();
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
                let block = NativeBlock::Table(TableBlock {
                    head: table.head,
                    rows: table.rows,
                });
                self.push_block_flow(block);
            }
        }
    }

    fn finish(&mut self) {
        self.flush_html_block();
        while !self.lists.is_empty() {
            self.end_list();
        }
        while !self.quote_stack.is_empty() {
            self.quote_stack.pop();
            self.flush_quote_block();
        }
        self.flush_para();
        self.end_table();
        self.end_heading();
        self.end_code_block();
        self.raw_inline = RawInlineState::default();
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
    let masked = mask_unclosed_raw_blocks(source, started)?;
    let parse_source = masked.as_deref().unwrap_or(source);
    let events: Vec<(Event<'_>, Range<usize>)> =
        Parser::new_ext(parse_source, options).into_offset_iter().collect();
    let mut builder = MarkdownBuilder {
        blocks: Vec::new(),
        para_spans: Vec::new(),
        quote_stack: Vec::new(),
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
        quote_spans: Vec::new(),
        raw_inline: RawInlineState::default(),
        html_block_buffer: String::new(),
        html_block_active: false,
    };
    let mut i = 0usize;
    while i < events.len() {
        check_pdf_elapsed(started)?;
        let (event, range) = &events[i];
        let mut saved_suppression = None;
        if builder.raw_inline.suppress()
            && !matches!(event, Event::Html(_) | Event::InlineHtml(_))
        {
            let boundary = is_raw_inline_boundary(event);
            if boundary && raw_inline_close_ahead(&builder.raw_inline, &events, i) {
                if matches!(
                    event,
                    Event::Rule | Event::Start(Tag::CodeBlock(_)) | Event::End(TagEnd::CodeBlock)
                ) {
                    i += 1;
                    continue;
                }
                saved_suppression = Some(builder.raw_inline.clone());
            } else if boundary {
                builder.raw_inline = RawInlineState::default();
            } else {
                i += 1;
                continue;
            }
        }
        if !builder.html_block_buffer.is_empty()
            && !matches!(
                event,
                Event::Html(_)
                    | Event::InlineHtml(_)
                    | Event::Start(Tag::HtmlBlock)
                    | Event::End(TagEnd::HtmlBlock)
            )
        {
            builder.flush_html_block();
        }
        match event {
            Event::Start(Tag::HtmlBlock) => {
                if !builder.html_block_buffer.is_empty() {
                    builder.flush_html_block();
                }
                builder.html_block_active = true;
                builder.html_block_buffer.clear();
            }
            Event::End(TagEnd::HtmlBlock) => builder.flush_html_block(),
            Event::Start(Tag::Paragraph) => {
                if builder.heading.is_none()
                    && builder.table.is_none()
                    && !builder.in_list()
                    && !builder.in_blockquote()
                    && builder.code_block.is_none()
                {
                    builder.flush_para();
                }
            }
            Event::End(TagEnd::Paragraph) => builder.end_paragraph(),
            Event::Start(Tag::Heading { level, .. }) => builder.start_heading(*level),
            Event::End(TagEnd::Heading(_)) => builder.end_heading(),
            Event::Start(Tag::BlockQuote(_)) => {
                builder.flush_before_block();
                builder.quote_stack.push(builder.lists.len());
                builder.quote_spans.clear();
                builder.raw_inline = RawInlineState::default();
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                builder.quote_stack.pop();
                builder.flush_quote_block();
                builder.raw_inline = RawInlineState::default();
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
                let link = builder.effective_style().link;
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
                    let style = builder.effective_style();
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
            Event::Html(html) => {
                if builder.raw_inline.suppress() {
                    builder.process_raw_inline_event(html);
                } else {
                    builder.html_block_buffer.push_str(html);
                }
            }
            Event::InlineHtml(html) => {
                if builder.html_block_active {
                    builder.html_block_buffer.push_str(html);
                } else {
                    builder.process_raw_inline_event(html);
                }
            }
            Event::Rule => {
                builder.flush_before_block();
                let block = NativeBlock::HorizontalRule;
                builder.push_block_flow(block);
            }
            Event::Text(text) => {
                if let Some((_, code)) = builder.code_block.as_mut() {
                    code.push_str(text);
                } else {
                    let style = builder.effective_style();
                    let source_ref = builder.source;
                    let highlights = builder.highlights;
                    let include = builder.include_hl;
                    let target = builder.target();
                    push_marked_text(target, range, text, source_ref, highlights, include, &style);
                }
            }
            Event::Code(code) => {
                let mut style = builder.effective_style();
                style.code = true;
                push_span(builder.target(), code, &style, None);
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                let mut style = builder.effective_style();
                style.math = true;
                push_span(builder.target(), math, &style, None);
            }
            Event::SoftBreak => {
                let style = builder.effective_style();
                push_span(builder.target(), " ", &style, None);
            }
            Event::HardBreak => {
                let style = builder.effective_style();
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
        if let Some(saved) = saved_suppression {
            builder.raw_inline = saved;
        }
        i += 1;
    }
    check_pdf_elapsed(started)?;
    builder.finish();
    Ok(builder.blocks)
}
