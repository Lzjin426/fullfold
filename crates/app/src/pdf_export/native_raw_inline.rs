//! 跨事件 raw inline HTML 状态：保留 `<a>/<strong>/<span>` 等包装、内联 `<img>/<br>` 与
//! `<video>/<iframe>/<audio>` 容器，并在脚本/样式内跳过内容。输出可应用动作给 Markdown 构建器。

use std::ops::Range;

use pulldown_cmark::{Event, Tag, TagEnd};

use super::native_doc::safe_link_url;
use super::raw_html::{
    decode_basic_entities, find_closing_tag, find_tag_end, html_attr, html_contains_closing_tag,
    html_starts_with_closing_tag,
};

#[derive(Debug, Clone, Default)]
pub(super) struct RawStyle {
    pub bold: usize,
    pub italic: usize,
    pub strike: usize,
    pub code: bool,
    pub link: Option<String>,
    pub muted: bool,
}

#[derive(Debug, Clone)]
pub(super) enum RawInlineAction {
    Text(String, RawStyle),
    Break(RawStyle),
    Fragment(String, RawStyle),
}

#[derive(Debug, Default)]
pub(super) struct RawInlineState {
    pub style: RawStyle,
    stack: Vec<(String, RawStyle)>,
    container: Option<(String, String)>,
    skip_until: Option<String>,
}

impl RawInlineState {
    pub(super) fn suppress(&self) -> bool {
        self.container.is_some() || self.skip_until.is_some()
    }

    pub(super) fn pending_close_name(&self) -> Option<String> {
        if let Some((open, _)) = &self.container {
            return Some(open.clone());
        }
        self.skip_until.as_deref().map(str::to_string)
    }

    pub(super) fn process(&mut self, html: &str, actions: &mut Vec<RawInlineAction>) {
        let mut rest = html;
        while !rest.is_empty() {
            if let Some((open, buf)) = self.container.as_mut() {
                if let Some((_, end)) = find_closing_tag(rest, open) {
                    buf.push_str(&rest[..end]);
                    let fragment = self.container.take().map(|(_, b)| b).unwrap_or_default();
                    actions.push(RawInlineAction::Fragment(fragment, self.style.clone()));
                    rest = &rest[end..];
                    continue;
                }
                buf.push_str(rest);
                return;
            }
            if let Some(name) = self.skip_until.clone() {
                if let Some((_, end)) = find_closing_tag(rest, &name) {
                    rest = &rest[end..];
                    self.skip_until = None;
                    continue;
                }
                return;
            }
            let Some(lt) = rest.find('<') else {
                actions.push(RawInlineAction::Text(
                    decode_basic_entities(rest),
                    self.style.clone(),
                ));
                break;
            };
            if lt > 0 {
                actions.push(RawInlineAction::Text(
                    decode_basic_entities(&rest[..lt]),
                    self.style.clone(),
                ));
                rest = &rest[lt..];
            }
            if rest.starts_with("<!--") {
                if let Some(end) = rest.find("-->") {
                    rest = &rest[end + 3..];
                    continue;
                }
                actions.push(RawInlineAction::Text(rest.to_string(), self.style.clone()));
                break;
            }
            let Some(gt) = find_tag_end(rest) else {
                actions.push(RawInlineAction::Text(
                    decode_basic_entities(rest),
                    self.style.clone(),
                ));
                break;
            };
            let tag = &rest[1..gt];
            rest = &rest[gt + 1..];
            let trimmed = tag.trim();
            if trimmed.is_empty() {
                continue;
            }
            let closing = trimmed.starts_with('/');
            let name = trimmed
                .trim_start_matches('/')
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            if matches!(name.as_str(), "script" | "style") {
                if !closing {
                    self.skip_until = Some(name.clone());
                }
                continue;
            }
            if matches!(name.as_str(), "video" | "iframe" | "audio") {
                if closing {
                    continue;
                }
                let fragment = format!("<{tag}>");
                if trimmed.ends_with('/') {
                    actions.push(RawInlineAction::Fragment(fragment, self.style.clone()));
                } else {
                    self.container = Some((name, fragment));
                }
                continue;
            }
            if name == "img" {
                actions.push(RawInlineAction::Fragment(
                    format!("<{tag}>"),
                    self.style.clone(),
                ));
                continue;
            }
            if name == "br" {
                actions.push(RawInlineAction::Break(self.style.clone()));
                continue;
            }
            let wrapper = matches!(
                name.as_str(),
                "a" | "strong"
                    | "b"
                    | "em"
                    | "i"
                    | "s"
                    | "del"
                    | "code"
                    | "kbd"
                    | "span"
                    | "mark"
                    | "u"
                    | "ins"
                    | "sup"
                    | "sub"
                    | "small"
            );
            if !wrapper {
                continue;
            }
            if closing {
                if let Some(pos) = self.stack.iter().rposition(|(n, _)| *n == name) {
                    let saved = self.stack[pos].1.clone();
                    self.style = saved;
                    self.stack.truncate(pos);
                }
                continue;
            }
            if trimmed.ends_with('/') {
                continue;
            }
            let saved = self.style.clone();
            self.stack.push((name.clone(), saved));
            match name.as_str() {
                "a" => {
                    if let Some(href) = html_attr(trimmed, "href") {
                        if let Some(valid) = safe_link_url(&href) {
                            self.style.link = Some(valid);
                        }
                    }
                }
                "strong" | "b" => self.style.bold = self.style.bold.saturating_add(1),
                "em" | "i" => self.style.italic = self.style.italic.saturating_add(1),
                "s" | "del" => self.style.strike = self.style.strike.saturating_add(1),
                "code" | "kbd" => self.style.code = true,
                "span" => {
                    if let Some(class) = html_attr(trimmed, "class") {
                        if class
                            .split_whitespace()
                            .any(|w| w == "img-missing" || w == "embed-placeholder")
                        {
                            self.style.muted = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn remaining_close_exists(
    events: &[(Event<'_>, Range<usize>)],
    start: usize,
    name: &str,
) -> bool {
    let mut in_html_block = false;
    let mut first_html_in_block = false;
    for (event, _) in events.iter().skip(start) {
        match event {
            Event::Start(Tag::HtmlBlock) => {
                in_html_block = true;
                first_html_in_block = true;
            }
            Event::End(TagEnd::HtmlBlock) => {
                in_html_block = false;
                first_html_in_block = false;
            }
            Event::InlineHtml(html) => {
                if html_contains_closing_tag(html, name) {
                    return true;
                }
            }
            Event::Html(html) => {
                if in_html_block {
                    if first_html_in_block {
                        if html_starts_with_closing_tag(html, name) {
                            return true;
                        }
                        return false;
                    }
                } else if html_contains_closing_tag(html, name) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// 非 HTML 事件在 raw inline 抑制期间的决策：`true` 跳过该事件；`false` 由主循环
/// 重置抑制并按正常 Markdown 边界处理（已闭合标签仍存在于后续事件时保持抑制）。
pub(super) fn raw_inline_should_skip(
    raw: &mut RawInlineState,
    events: &[(Event<'_>, Range<usize>)],
    start: usize,
    event: &Event<'_>,
) -> bool {
    if matches!(event, Event::Html(_) | Event::InlineHtml(_)) {
        return false;
    }
    if !raw.suppress() {
        return false;
    }
    if raw
        .pending_close_name()
        .is_some_and(|name| remaining_close_exists(events, start, &name))
    {
        return true;
    }
    if is_raw_inline_boundary(event) {
        *raw = RawInlineState::default();
        return false;
    }
    true
}

fn is_raw_inline_boundary(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Rule
            | Event::Start(Tag::Paragraph)
            | Event::End(TagEnd::Paragraph)
            | Event::Start(Tag::Heading { .. })
            | Event::End(TagEnd::Heading(_))
            | Event::Start(Tag::BlockQuote(_))
            | Event::End(TagEnd::BlockQuote(_))
            | Event::Start(Tag::List(_))
            | Event::End(TagEnd::List(_))
            | Event::Start(Tag::Item)
            | Event::End(TagEnd::Item)
            | Event::Start(Tag::CodeBlock(_))
            | Event::End(TagEnd::CodeBlock)
            | Event::Start(Tag::Table(_))
            | Event::End(TagEnd::Table)
            | Event::Start(Tag::TableHead)
            | Event::End(TagEnd::TableHead)
            | Event::Start(Tag::TableRow)
            | Event::End(TagEnd::TableRow)
            | Event::Start(Tag::TableCell)
            | Event::End(TagEnd::TableCell)
            | Event::Start(Tag::HtmlBlock)
            | Event::End(TagEnd::HtmlBlock)
    )
}
