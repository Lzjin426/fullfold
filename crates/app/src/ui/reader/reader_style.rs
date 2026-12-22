//! 纯净阅读排版显示层：引用块样式、外链卡片、文末话题行、来源信息与元信息行。
//!
//! 只接管显示层渲染，不改写 `content.md`；旧剪藏 Markdown 原样命中同一套规则。


use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::*;
use gpui_kit::component::{h_flex, v_flex};

use crate::palette::{Palette, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, alpha_mul, inner_border_radius};
use crate::ui::metrics::{
    SPACE_12, SPACE_4, SPACE_6, SPACE_8, TEXT_BODY, TEXT_CAPTION, TEXT_TITLE_M,
};
use crate::ui::widgets::with_hairline_border;

use super::logic::resolve_link_url;

/// 话题/标签行字号与独立上间距。
pub(crate) const TAG_LINE_FONT_PX: f32 = TEXT_BODY;
pub(crate) const TAG_LINE_SPACING_PX: f32 = SPACE_8;

/// 外链卡片解析结果（X 等站点生成的引用块形式）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LinkCardData {
    pub(crate) domain: String,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) description: Option<String>,
    pub(crate) image: Option<String>,
}

/// 剥掉行首 `>` 引用标记（可嵌套，至多吃一个空格）。
pub(super) fn strip_quote_line(line: &str) -> Option<&str> {
    let mut rest = line.trim_start();
    let mut had = false;
    while let Some(next) = rest.strip_prefix('>') {
        had = true;
        rest = next.strip_prefix(' ').unwrap_or(next);
    }
    had.then_some(rest.trim())
}

pub(super) fn strip_bold(text: &str) -> Option<&str> {
    text.strip_prefix("**")?.strip_suffix("**")
}

fn extract_markdown_image_dest(line: &str) -> Option<String> {
    let start = line.find("![")?;
    let after = &line[start + 2..];
    let close_alt = after.find("](")?;
    let rest = &after[close_alt + 2..];
    let end = rest.find(')')?;
    Some(rest[..end].trim().to_string())
}

/// 解析 `**domain**` + `**[title](url)**` 形式的外链卡片引用块。
///
/// 只接受完全匹配的块；任何额外行或不符合语法的内容返回 `None`，保持原引用块摊平，
/// 绝不吞掉用户正文。
pub(crate) fn parse_link_card(source: &str) -> Option<LinkCardData> {
    let mut quoted_lines = Vec::new();
    for raw in source.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            continue;
        }
        let Some(stripped) = strip_quote_line(line) else {
            return None;
        };
        if !stripped.is_empty() {
            quoted_lines.push(stripped.to_string());
        }
    }
    let mut lines = quoted_lines.into_iter();
    let domain_line = lines.next()?;
    if domain_line.starts_with("**引用") || domain_line.starts_with("**Quote") {
        return None;
    }
    let domain = strip_bold(&domain_line)?.trim();
    if domain.is_empty()
        || domain.chars().any(char::is_whitespace)
        || !domain.contains('.')
        || domain.contains('[')
        || domain.contains(']')
    {
        return None;
    }
    let title_line = lines.next()?;
    let inner = title_line.strip_prefix("**[")?.strip_suffix(")**")?;
    let (title, url) = inner.rsplit_once("](")?;
    let title = title.trim();
    let url = url.trim();
    if title.is_empty() || url.is_empty() || url.contains('\n') {
        return None;
    }
    let mut description: Option<String> = None;
    let mut image: Option<String> = None;
    for line in lines {
        if line.starts_with("[![") || line.starts_with("![") {
            if image.is_some() {
                return None;
            }
            let dest = extract_markdown_image_dest(&line)?;
            if dest.is_empty() {
                return None;
            }
            image = Some(dest);
        } else {
            if image.is_some() {
                // 图片之后还有正文：保守让出，保持原引用块完整。
                return None;
            }
            match &mut description {
                Some(existing) => {
                    existing.push(' ');
                    existing.push_str(&line);
                }
                None => description = Some(line.to_string()),
            }
        }
    }
    Some(LinkCardData {
        domain: domain.to_string(),
        title: title.to_string(),
        url: url.to_string(),
        description,
        image,
    })
}

/// 外链卡片块插件：只认领 `parse_link_card` 确认的引用块。
pub(crate) struct ReaderLinkCardPlugin {
    resolver: crate::reader_images::ReaderImageResolver,
    base_url: Option<String>,
    sizes: std::collections::HashMap<String, (f32, f32)>,
    weak: WeakEntity<crate::AppView>,
}

impl ReaderLinkCardPlugin {
    pub(crate) fn new(
        resolver: crate::reader_images::ReaderImageResolver,
        base_url: Option<String>,
        sizes: std::collections::HashMap<String, (f32, f32)>,
        weak: WeakEntity<crate::AppView>,
    ) -> Self {
        Self {
            resolver,
            base_url,
            sizes,
            weak,
        }
    }
}

pub(crate) const LINK_CARD_NAME: &str = "fullfold-link-card";

impl MarkdownPlugin for ReaderLinkCardPlugin {
    fn name(&self) -> &str {
        LINK_CARD_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        if !matches!(node, markdown_ast::Node::Blockquote(_)) {
            return None;
        }
        let source = cx.node_source(node)?;
        let card = parse_link_card(source)?;
        let searchable = format!(
            "{} {} {}",
            card.domain,
            card.title,
            card.description.as_deref().unwrap_or_default()
        );
        Some(
            MarkdownNode::new(LINK_CARD_NAME, card.clone())
                .text(searchable.trim().to_string())
                .markdown(source.to_string()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(card) = node.data::<LinkCardData>() else {
            return div().into_any_element();
        };
        let p = self
            .weak
            .upgrade()
            .map(|entity| entity.read(cx).palette)
            .unwrap_or_else(Palette::light);
        let start = node.source_range().map(|range| range.start).unwrap_or(0);
        let target = resolve_link_url(&card.url, self.base_url.as_deref())
            .unwrap_or_else(|| card.url.clone());
        let mut card_box = v_flex()
            .id(ElementId::Name(format!("reader-card:{start}").into()))
            .w_full()
            .my(px(SPACE_4))
            .p(px(SPACE_12))
            .gap(px(SPACE_6))
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(p.divider)
            .bg(alpha_mul(p.subtle, 0.9))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click({
                let target = target.clone();
                move |_, _, cx| cx.open_url(&target)
            })
            .child(
                div()
                    .text_size(px(TEXT_CAPTION))
                    .line_height(relative(1.3))
                    .text_color(p.text_tertiary)
                    .child(card.domain.clone()),
            )
            .child(
                div()
                    .text_size(px(TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.35))
                    .text_color(p.text)
                    .child(card.title.clone()),
            );
        if let Some(desc) = &card.description {
            card_box = card_box.child(
                div()
                    .text_size(px(TEXT_BODY))
                    .line_height(relative(1.5))
                    .text_color(p.text_secondary)
                    .child(desc.clone()),
            );
        }
        if let Some(image_dest) = &card.image {
            let img_radius = inner_border_radius(RADIUS_CONTROL, 0.0);
            let height = self
                .sizes
                .get(image_dest.trim())
                .map(|(_, h)| (*h).clamp(120.0, 260.0))
                .unwrap_or(180.0);
            let start = node.source_range().map(|range| range.start).unwrap_or(0);
            let fallback = self.resolver.static_override(image_dest);
            let media = crate::ui::animated_image::animated_or_none(
                window,
                cx,
                &format!("link-card:{start}:{image_dest}"),
                self.resolver.local_original_path(image_dest),
                fallback,
                ObjectFit::Cover,
                img_radius,
                false,
            )
            .unwrap_or_else(|| {
                img(crate::reader_images::safe_static_source(
                    &self.resolver,
                    image_dest,
                ))
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(px(img_radius))
                .into_any_element()
            });
            card_box = card_box.child(
                div()
                    .w_full()
                    .h(px(height))
                    .rounded(px(RADIUS_CONTROL))
                    .overflow_hidden()
                    .bg(p.subtle)
                    .child(media),
            );
        }
        card_box.into_any_element()
    }
}

/// 话题/标签行：仅由 `#话题` 空白分隔组成、且位于文档末尾的段落。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagLineData {
    pub(crate) text: String,
}

/// 纯文本是否整行都是 `#话题` 标记。
pub(crate) fn is_tag_line_text(text: &str) -> bool {
    let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
    if trimmed.is_empty() || !trimmed.starts_with('#') {
        return false;
    }
    trimmed
        .split_whitespace()
        .all(|token| token.starts_with('#') && token.chars().count() > 1)
}

fn paragraph_plain_text(node: &markdown_ast::Node) -> Option<String> {
    let markdown_ast::Node::Paragraph(para) = node else {
        return None;
    };
    let mut out = String::new();
    for child in &para.children {
        match child {
            markdown_ast::Node::Text(text) => out.push_str(&text.value),
            _ => return None,
        }
    }
    Some(out)
}

/// 文末话题行插件：淡灰微胶囊弱化，仍保留原文与偏移。
pub(crate) struct TagLinePlugin {
    weak: WeakEntity<crate::AppView>,
}

impl TagLinePlugin {
    pub(crate) fn new(weak: WeakEntity<crate::AppView>) -> Self {
        Self { weak }
    }
}

pub(crate) const TAG_LINE_NAME: &str = "fullfold-tag-line";

impl MarkdownPlugin for TagLinePlugin {
    fn name(&self) -> &str {
        TAG_LINE_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let text = paragraph_plain_text(node)?;
        if !is_tag_line_text(&text) {
            return None;
        }
        let position = node.position()?;
        let source = cx.source();
        let end = position.end.offset.min(source.len());
        if !source.get(end..)?.trim().is_empty() {
            return None;
        }
        let text = text.trim().to_string();
        Some(
            MarkdownNode::new(TAG_LINE_NAME, TagLineData { text: text.clone() })
                .text(text)
                .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<TagLineData>() else {
            return div().into_any_element();
        };
        let p = self
            .weak
            .upgrade()
            .map(|entity| entity.read(cx).palette)
            .unwrap_or_else(Palette::light);
        let mut row = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(SPACE_6))
            .pt(px(TAG_LINE_SPACING_PX));
        for token in data.text.split_whitespace() {
            row = row.child(
                with_hairline_border(div(), p.divider)
                    .px(px(10.))
                    .py(px(2.))
                    .rounded(px(RADIUS_PILL))
                    .bg(alpha_mul(p.subtle, 0.85))
                    .text_size(px(TEXT_CAPTION))
                    .line_height(relative(1.5))
                    .text_color(p.text_secondary)
                    .child(token.to_string()),
            );
        }
        row.into_any_element()
    }
}
