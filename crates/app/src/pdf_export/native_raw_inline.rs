//! 跨事件 raw inline HTML 状态：保留 `<a>/<strong>/<span>` 等包装、内联 `<img>/<br>` 与
//! `<video>/<iframe>/<audio>` 容器，并在脚本/样式内跳过内容。输出可应用动作给 Markdown 构建器。

use pulldown_cmark::{Event, Tag, TagEnd};

use super::native_doc::safe_link_url;
use super::raw_html::{decode_basic_entities, find_tag_end, html_attr};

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

    pub(super) fn process(&mut self, html: &str, actions: &mut Vec<RawInlineAction>) {
        let mut rest = html;
        while !rest.is_empty() {
            if let Some((open, buf)) = self.container.as_mut() {
                let lower = rest.to_ascii_lowercase();
                let close = format!("</{open}>");
                if let Some(pos) = lower.find(&close) {
                    buf.push_str(&rest[..pos + close.len()]);
                    let fragment = self.container.take().map(|(_, b)| b).unwrap_or_default();
                    actions.push(RawInlineAction::Fragment(fragment, self.style.clone()));
                    rest = &rest[pos + close.len()..];
                    continue;
                }
                buf.push_str(rest);
                return;
            }
            if let Some(close) = self.skip_until.clone() {
                let lower = rest.to_ascii_lowercase();
                if let Some(pos) = lower.find(&close) {
                    rest = &rest[pos + close.len()..];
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
                    self.skip_until = Some(format!("</{name}>"));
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

pub(super) fn is_raw_inline_boundary(event: &Event<'_>) -> bool {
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
