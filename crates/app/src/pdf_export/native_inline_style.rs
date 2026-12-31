//! Markdown/raw inline 样式与高亮 span 合并工具（native_markdown 使用）。

use std::ops::Range;

use super::markdown::{hl_color_at, HlSpan, SourceTextMap};
use super::native_doc::InlineSpan;

#[derive(Clone, Default)]
pub(super) struct InlineStyle {
    pub bold: usize,
    pub italic: usize,
    pub strike: usize,
    pub code: bool,
    pub link: Option<String>,
    pub math: bool,
    pub muted: bool,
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

pub(super) fn push_span(
    out: &mut Vec<InlineSpan>,
    text: &str,
    style: &InlineStyle,
    highlight: Option<String>,
) {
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

pub(super) fn push_marked_text(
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
