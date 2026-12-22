//! 纯净阅读来源信息显示层：标题下方轻元信息行、关键词微胶囊与引用块（含一键复制引用）。
//!
//! 只接管显示层渲染，不改写 `content.md`；视觉全部沿用共享 palette / metrics / 描边配方。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui_kit::assets::IconName;
use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::*;
use gpui_kit::component::{h_flex, v_flex};

use crate::palette::{Palette, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, alpha_mul};
use crate::ui::metrics::{SPACE_12, SPACE_4, SPACE_6, SPACE_8, TEXT_BODY, TEXT_CAPTION};
use crate::ui::widgets::{icon_el, with_hairline_border};

use super::reader_style::{strip_bold, strip_quote_line};

/// 行内纯文本（含加粗 / 斜体 / 行内代码），用于识别轻元信息行与关键词行。
pub(crate) fn paragraph_inline_text(node: &markdown_ast::Node) -> Option<String> {
    let markdown_ast::Node::Paragraph(para) = node else {
        return None;
    };
    let mut out = String::new();
    for child in &para.children {
        if !collect_inline_text(child, &mut out) {
            return None;
        }
    }
    Some(out)
}

fn collect_inline_text(node: &markdown_ast::Node, out: &mut String) -> bool {
    match node {
        markdown_ast::Node::Text(text) => {
            out.push_str(&text.value);
            true
        }
        markdown_ast::Node::InlineCode(code) => {
            out.push_str(&code.value);
            true
        }
        markdown_ast::Node::Emphasis(em) => em.children.iter().all(|child| collect_inline_text(child, out)),
        markdown_ast::Node::Strong(strong) => {
            strong.children.iter().all(|child| collect_inline_text(child, out))
        }
        _ => false,
    }
}

/* ---------- 标题下方轻元信息行 ---------- */

pub(crate) const META_LINE_NAME: &str = "fullfold-meta-line";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MetaLineData {
    pub(crate) text: String,
}

fn meta_label_of(segment: &str) -> Option<&str> {
    let (label, _) = segment
        .split_once('：')
        .or_else(|| segment.split_once(':'))?;
    let label = label.trim();
    matches!(label, "作者" | "机构" | "提交" | "发布" | "更新").then_some(label)
}

/// 纯文本是否是 `作者：… · 机构：… · 发布：…` 形式的轻元信息行。
pub(crate) fn is_meta_line_text(text: &str) -> bool {
    let trimmed = text.trim().trim_matches('*').trim();
    if trimmed.is_empty() || trimmed.chars().count() > 180 || trimmed.contains('。') {
        return false;
    }
    let segments: Vec<&str> = trimmed
        .split(" · ")
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    let Some(first) = segments.first() else {
        return false;
    };
    if meta_label_of(first).is_none() {
        return false;
    }
    // 值里可能自带 ` · `（如公众号「张三 · 测试公众号」）；带冒号的片段必须是已知标签。
    segments.iter().all(|segment| {
        if segment.contains('：') || segment.contains(':') {
            meta_label_of(segment).is_some()
        } else {
            true
        }
    })
}

pub(crate) struct MetaLinePlugin {
    weak: WeakEntity<crate::AppView>,
}

impl MetaLinePlugin {
    pub(crate) fn new(weak: WeakEntity<crate::AppView>) -> Self {
        Self { weak }
    }
}

impl MarkdownPlugin for MetaLinePlugin {
    fn name(&self) -> &str {
        META_LINE_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let text = paragraph_inline_text(node)?;
        if !is_meta_line_text(&text) {
            return None;
        }
        let text = text.trim().to_string();
        Some(
            MarkdownNode::new(META_LINE_NAME, MetaLineData { text: text.clone() })
                .text(text)
                .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<MetaLineData>() else {
            return div().into_any_element();
        };
        let p = self
            .weak
            .upgrade()
            .map(|entity| entity.read(cx).palette)
            .unwrap_or_else(Palette::light);
        div()
            .w_full()
            .pt(px(SPACE_6))
            .text_size(px(TEXT_CAPTION))
            .line_height(relative(1.5))
            .text_color(p.text_tertiary)
            .child(data.text.clone())
            .into_any_element()
    }
}

/* ---------- 文末来源信息：关键词微胶囊 ---------- */

/// 关键词行：`**关键词：** a · b · c`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeywordsLineData {
    pub(crate) label: String,
    pub(crate) items: Vec<String>,
}

pub(crate) const KEYWORDS_LINE_NAME: &str = "fullfold-keywords-line";

pub(crate) fn parse_keywords_line(text: &str) -> Option<KeywordsLineData> {
    let trimmed = text.trim();
    let colon = trimmed.find(|c: char| c == '：' || c == ':')?;
    let label = trimmed[..colon].trim();
    if !(label == "关键词" || label.eq_ignore_ascii_case("keyword") || label.eq_ignore_ascii_case("keywords")) {
        return None;
    }
    let rest = trimmed[colon..]
        .trim_start_matches(|c: char| c == '：' || c == ':')
        .trim();
    if rest.is_empty() {
        return None;
    }
    let items: Vec<String> = rest
        .split(" · ")
        .map(|item| item.trim().trim_matches('*').trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    if items.is_empty() {
        return None;
    }
    Some(KeywordsLineData {
        label: label.to_string(),
        items,
    })
}

pub(crate) struct KeywordsLinePlugin {
    weak: WeakEntity<crate::AppView>,
}

impl KeywordsLinePlugin {
    pub(crate) fn new(weak: WeakEntity<crate::AppView>) -> Self {
        Self { weak }
    }
}

impl MarkdownPlugin for KeywordsLinePlugin {
    fn name(&self) -> &str {
        KEYWORDS_LINE_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let text = paragraph_inline_text(node)?;
        let data = parse_keywords_line(&text)?;
        let searchable = format!("{}：{}", data.label, data.items.join(" "));
        Some(
            MarkdownNode::new(KEYWORDS_LINE_NAME, data)
                .text(searchable)
                .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<KeywordsLineData>() else {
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
            .pt(px(SPACE_4))
            .child(
                div()
                    .text_size(px(TEXT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_tertiary)
                    .child(format!("{}：", data.label)),
            );
        for item in &data.items {
            row = row.child(
                with_hairline_border(div(), p.divider)
                    .px(px(10.))
                    .py(px(2.))
                    .rounded(px(RADIUS_PILL))
                    .bg(alpha_mul(p.subtle, 0.85))
                    .text_size(px(TEXT_CAPTION))
                    .line_height(relative(1.5))
                    .text_color(p.text_secondary)
                    .child(item.clone()),
            );
        }
        row.into_any_element()
    }
}

/* ---------- 文末来源信息：引用块 + 一键复制引用 ---------- */

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CitationBlockData {
    pub(crate) label: String,
    pub(crate) body: String,
}

pub(crate) const CITATION_BLOCK_NAME: &str = "fullfold-citation-block";

/// 解析 `> **引用此数据集**` / `> **引用本文**` / `> **Cite…**` 引用块；其它引用返回 None。
pub(crate) fn parse_citation_block(source: &str) -> Option<CitationBlockData> {
    let mut lines: Vec<String> = Vec::new();
    for raw in source.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            continue;
        }
        let stripped = strip_quote_line(line)?;
        if !stripped.is_empty() {
            lines.push(stripped.to_string());
        }
    }
    let first = lines.first()?;
    let label = strip_bold(first)?.trim();
    let lower = label.to_ascii_lowercase();
    if !(label.starts_with("引用") || lower.starts_with("cite") || lower == "citation") {
        return None;
    }
    let body = lines[1..].join("\n").trim().to_string();
    if body.is_empty() {
        return None;
    }
    Some(CitationBlockData {
        label: label.to_string(),
        body,
    })
}

struct CitationCopyButton {
    body: SharedString,
    palette: Palette,
    copied: bool,
}

impl CitationCopyButton {
    fn new(body: SharedString, palette: Palette) -> Self {
        Self {
            body,
            palette,
            copied: false,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.body.to_string()));
        self.copied = true;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        });
        task.detach();
    }
}

impl Render for CitationCopyButton {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let label = if self.copied {
            crate::i18n::t("已复制")
        } else {
            crate::i18n::t("复制引用")
        };
        let icon = if self.copied { IconName::Check } else { IconName::Copy };
        let color = if self.copied { p.accent } else { p.text_secondary };
        with_hairline_border(
            h_flex()
                .items_center()
                .gap(px(SPACE_4))
                .h(px(24.))
                .px(px(SPACE_8))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.subtle, 0.75)),
            p.divider,
        )
        .id("reader-cite-copy")
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover).text_color(p.text))
        .child(icon_el(icon, 12., color))
        .child(div().text_size(px(TEXT_CAPTION)).text_color(color).child(label))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
    }
}

pub(crate) struct CitationBlockPlugin {
    weak: WeakEntity<crate::AppView>,
}

impl CitationBlockPlugin {
    pub(crate) fn new(weak: WeakEntity<crate::AppView>) -> Self {
        Self { weak }
    }
}

impl MarkdownPlugin for CitationBlockPlugin {
    fn name(&self) -> &str {
        CITATION_BLOCK_NAME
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
        let data = parse_citation_block(source)?;
        let searchable = format!("{} {}", data.label, data.body);
        Some(
            MarkdownNode::new(CITATION_BLOCK_NAME, data)
                .text(searchable)
                .markdown(source.to_string()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<CitationBlockData>() else {
            return div().into_any_element();
        };
        let p = self
            .weak
            .upgrade()
            .map(|entity| entity.read(cx).palette)
            .unwrap_or_else(Palette::light);
        let mut hasher = DefaultHasher::new();
        data.body.hash(&mut hasher);
        let key = ElementId::Name(format!("reader-cite-copy:{:x}", hasher.finish()).into());
        let body: SharedString = data.body.clone().into();
        let button = window.use_keyed_state(key, cx, move |_, _| CitationCopyButton::new(body, p));
        let display_body = data.body.replace('\n', " ");
        with_hairline_border(
            v_flex()
                .w_full()
                .my(px(SPACE_8))
                .px(px(SPACE_12))
                .py(px(SPACE_12))
                .gap(px(SPACE_6))
                .rounded(px(RADIUS_CARD))
                .bg(alpha_mul(p.subtle, 0.9)),
            p.divider,
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(SPACE_8))
                .child(
                    div()
                        .text_size(px(TEXT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child(data.label.clone()),
                )
                .child(button.into_any_element()),
        )
        .child(
            div()
                .text_size(px(TEXT_BODY))
                .line_height(relative(1.65))
                .text_color(p.text_secondary)
                .child(display_body),
        )
        .into_any_element()
    }
}
