//! 正文译文块 Markdown 插件：把 `<!--ff-tr:...-->` 注释渲染为柔和副色译文段落，
//! 失败块渲染为可点击的「翻译失败 · 重试」温和提示。
//!
//! 译文块不进入原文 Markdown，也不给右侧批注区添加任何竖线/卡片/阴影。

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

use crate::palette::{Palette, RADIUS_CHIP};
use super::translation_render::{flatten_translation_pieces, TranslationRenderPiece};
use crate::AppView;

/// 译文块注释前缀（后接 `block_id:hex_text-->`）。
pub(crate) const TR_MARKER_PREFIX: &str = "<!--ff-tr:";
/// 失败块注释前缀（后接 `block_id-->`）。
pub(crate) const TR_ERR_PREFIX: &str = "<!--ff-tr-err:";
/// 自定义块注册名。
pub(crate) const TR_BLOCK_NAME: &str = "fullfold-translation-block";

/// 展示层译文输入（原文块 + 已得译文 + 失败块 + 当前显示模式）。
pub(crate) struct TranslationDisplayInput<'a> {
    pub blocks: &'a [fullfold_core::translate::ArticleBlock],
    pub translations: &'a std::collections::HashMap<String, String>,
    pub failed: &'a std::collections::HashMap<String, String>,
    pub mode: fullfold_core::translate::TranslationMode,
}

/// 译文块解析数据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TranslationBlockData {
    pub block_id: String,
    pub text: String,
    pub failed: bool,
    /// 解析缓存：译文行内结构只在插件 parse 时解析一次，render 不再每帧解析 Markdown。
    pub inline: Vec<TranslationInline>,
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(hex: &str) -> Option<String> {
    let bytes = hex.as_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((val(pair[0])? << 4) | val(pair[1])?);
    }
    String::from_utf8(out).ok()
}

/// 生成译文块注释（单行 HTML 注释块，hex 编码保证不破坏 Markdown）。
pub(crate) fn translation_marker(block_id: &str, text: &str) -> String {
    format!("{TR_MARKER_PREFIX}{block_id}:{}-->", hex_encode(text.as_bytes()))
}

/// 生成失败提示注释块。
pub(crate) fn translation_error_marker(block_id: &str) -> String {
    format!("{TR_ERR_PREFIX}{block_id}-->")
}

/// 为译文数据填充行内解析缓存（parse 阶段一次；render 不再解析）。
pub(crate) fn with_cached_inline(mut data: TranslationBlockData) -> TranslationBlockData {
    if !data.failed {
        data.inline = parse_translation_inline(&data.text);
    }
    data
}

/// 解析译文块 HTML 注释；非本插件注释返回 `None`。
pub(crate) fn parse_translation_comment(html: &str) -> Option<TranslationBlockData> {
    let raw = html.trim();
    if let Some(rest) = raw.strip_prefix(TR_ERR_PREFIX) {
        let id = rest.strip_suffix("-->")?.trim();
        if id.is_empty() || id.contains(':') {
            return None;
        }
        return Some(TranslationBlockData {
            block_id: id.to_string(),
            text: String::new(),
            failed: true,
            inline: Vec::new(),
        });
    }
    let rest = raw.strip_prefix(TR_MARKER_PREFIX)?.strip_suffix("-->")?;
    let (block_id, hex) = rest.split_once(':')?;
    let block_id = block_id.trim();
    if block_id.is_empty() {
        return None;
    }
    let text = hex_decode(hex)?;
    Some(TranslationBlockData {
        block_id: block_id.to_string(),
        text,
        failed: false,
        inline: Vec::new(),
    })
}

/// 译文行内结构（仅由 Markdown AST 解析得到，不把模型输出当 HTML）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TranslationInline {
    Text(String),
    Code(String),
    /// 行内公式（`$...$` / `\(...\)`），保留原公式文本。
    Math(String),
    Strong(Vec<TranslationInline>),
    Emphasis(Vec<TranslationInline>),
    Link {
        children: Vec<TranslationInline>,
        url: String,
        clickable: bool,
    },
    /// 行内图片：在译文块内安全解析本地/远程图源并渲染，仅译文模式不丢失图片。
    Image {
        alt: String,
        url: String,
    },
}

/// 仅 http/https 链接允许点击打开；其余协议一律降级为纯文本。
pub(crate) fn is_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if trimmed.contains(['<', '>']) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        !rest.trim_matches('/').is_empty()
    } else if let Some(rest) = lower.strip_prefix("http://") {
        !rest.trim_matches('/').is_empty()
    } else {
        false
    }
}

/// 译文链接保留范围：http(s)、mailto、相对路径与锚点不被无故降级；javascript/data 仍拒绝。
pub(crate) fn is_allowed_link_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if trimmed.contains(['<', '>']) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("file:")
    {
        return false;
    }
    if is_http_url(trimmed) {
        return true;
    }
    if lower.strip_prefix("mailto:").is_some_and(|r| !r.trim().is_empty()) {
        return true;
    }
    if trimmed.starts_with('#') {
        return trimmed.len() > 1;
    }
    trimmed.starts_with('/') || trimmed.starts_with("./") || trimmed.starts_with("../")
}

/// 解析译文中的行内 Markdown（代码、链接、粗体、斜体与纯文本），供安全渲染与单测。
pub(crate) fn parse_translation_inline(text: &str) -> Vec<TranslationInline> {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let Ok(markdown::mdast::Node::Root(root)) = markdown::to_mdast(text, &options) else {
        return vec![TranslationInline::Text(text.to_string())];
    };
    let mut out = Vec::new();
    for child in &root.children {
        let mut part = convert_block_node(child);
        if part.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(TranslationInline::Text("\n\n".to_string()));
        }
        out.append(&mut part);
    }
    out
}

fn convert_block_node(node: &markdown::mdast::Node) -> Vec<TranslationInline> {
    match node {
        markdown::mdast::Node::Root(root) => convert_inline_nodes(&root.children),
        markdown::mdast::Node::Paragraph(para) => convert_inline_nodes(&para.children),
        markdown::mdast::Node::Heading(heading) => convert_inline_nodes(&heading.children),
        markdown::mdast::Node::Code(code) => vec![TranslationInline::Code(code.value.clone())],
        markdown::mdast::Node::Html(html) => vec![TranslationInline::Text(html.value.clone())],
        markdown::mdast::Node::Text(text) => vec![TranslationInline::Text(text.value.clone())],
        markdown::mdast::Node::Break(_) => vec![TranslationInline::Text("\n".to_string())],
        other => match other.children() {
            Some(children) => convert_inline_nodes(children),
            None => Vec::new(),
        },
    }
}

fn convert_inline_nodes(children: &[markdown::mdast::Node]) -> Vec<TranslationInline> {
    let mut out = Vec::new();
    for child in children {
        out.extend(convert_inline_node(child));
    }
    out
}

fn convert_inline_node(node: &markdown::mdast::Node) -> Vec<TranslationInline> {
    match node {
        markdown::mdast::Node::Text(text) => vec![TranslationInline::Text(text.value.clone())],
        markdown::mdast::Node::InlineCode(code) => {
            vec![TranslationInline::Code(code.value.clone())]
        }
        markdown::mdast::Node::InlineMath(math) => {
            vec![TranslationInline::Math(math.value.clone())]
        }
        markdown::mdast::Node::Emphasis(em) => {
            vec![TranslationInline::Emphasis(convert_inline_nodes(&em.children))]
        }
        markdown::mdast::Node::Strong(strong) => {
            vec![TranslationInline::Strong(convert_inline_nodes(&strong.children))]
        }
        markdown::mdast::Node::Link(link) => vec![TranslationInline::Link {
            clickable: is_allowed_link_url(&link.url),
            url: link.url.trim().to_string(),
            children: convert_inline_nodes(&link.children),
        }],
        markdown::mdast::Node::Break(_) => vec![TranslationInline::Text("\n".to_string())],
        markdown::mdast::Node::Image(image) => vec![TranslationInline::Image {
            alt: image.alt.clone(),
            url: image.url.trim().to_string(),
        }],
        // 原始 HTML 按字面文本降级，绝不透传给 HTML 渲染器。
        markdown::mdast::Node::Html(html) => vec![TranslationInline::Text(html.value.clone())],
        other => match other.children() {
            Some(children) => convert_inline_nodes(children),
            None => Vec::new(),
        },
    }
}

/// 把译文行内 AST 重新序列化为安全的 Markdown 文本（只含允许的行内语法）。
pub(crate) fn sanitized_translation_markdown(text: &str) -> String {
    serialize_translation_inlines(&parse_translation_inline(text))
}

fn serialize_translation_inlines(items: &[TranslationInline]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            TranslationInline::Text(text) => out.push_str(&escape_markdown_text(text)),
            TranslationInline::Code(code) => out.push_str(&serialize_code_span(code)),
            TranslationInline::Math(math) => {
                out.push('$');
                out.push_str(math);
                out.push('$');
            }
            TranslationInline::Strong(children) => {
                out.push_str("**");
                out.push_str(&serialize_translation_inlines(children));
                out.push_str("**");
            }
            TranslationInline::Emphasis(children) => {
                out.push('*');
                out.push_str(&serialize_translation_inlines(children));
                out.push('*');
            }
            TranslationInline::Image { alt, url } => {
                out.push_str("![");
                out.push_str(&escape_markdown_text(alt));
                out.push_str("](");
                out.push_str(&serialize_link_destination(url));
                out.push(')');
            }
            TranslationInline::Link {
                children,
                url,
                clickable,
            } => {
                let label = serialize_translation_inlines(children);
                if *clickable && is_allowed_link_url(url) {
                    out.push('[');
                    out.push_str(&label);
                    out.push_str("](");
                    out.push_str(&serialize_link_destination(url));
                    out.push(')');
                } else {
                    out.push_str(&label);
                }
            }
        }
    }
    out
}

fn escape_markdown_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(
            ch,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '&' | '~' | '|' | '#' | '+' | '-' | '!' | '{' | '}'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn serialize_code_span(code: &str) -> String {
    let mut max_ticks = 0usize;
    let mut run = 0usize;
    for ch in code.chars() {
        if ch == '`' {
            run += 1;
            max_ticks = max_ticks.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(max_ticks + 1);
    if code.is_empty() || code.chars().all(|c| c == ' ') {
        format!("{fence}{code}{fence}")
    } else {
        // 两侧补一个空格由 CommonMark 规则剥除，保证以反引号/空格开头结尾的代码原样保留。
        format!("{fence} {code} {fence}")
    }
}

fn serialize_link_destination(url: &str) -> String {
    let url = url.trim();
    if url.contains(['(', ')']) {
        format!("<{url}>")
    } else {
        url.to_string()
    }
}

/// 失败块重试控件：显式命中高度 + 阻止正文选择层吞掉 mouse_down，确保真实鼠标可点。
fn render_retry_control(
    block_id: String,
    weak: WeakEntity<AppView>,
    label: &'static str,
    text_color: Hsla,
    font_px: f32,
) -> AnyElement {
    div()
        .id(format!("rp:tr-retry:{}", block_id))
        .occlude()
        .flex()
        .items_center()
        .h(px(24.))
        .px(px(6.))
        .rounded(px(RADIUS_CHIP))
        .cursor_pointer()
        .text_size(px(font_px))
        .line_height(relative(1.5))
        .text_color(text_color)
        .hover(|s| s.underline())
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let block_id = block_id.clone();
            let _ = weak.update(cx, |app, cx| {
                app.translation_retry_block(block_id, cx);
            });
        })
        .into_any_element()
}

/// 译文文字样式（`same` 与正文同色，`secondary` 用该主题副文字色）。
///
/// 单一真相源：颜色在渲染时从当前 `Palette` 解析，绝不缓存浅色副色跨主题复用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TranslationTextStyle {
    Secondary,
    Same,
}

impl TranslationTextStyle {
    pub(crate) fn from_setting(raw: &str) -> Self {
        if raw == "same" {
            Self::Same
        } else {
            Self::Secondary
        }
    }

    pub(crate) fn resolve(self, palette: &Palette) -> Hsla {
        match self {
            Self::Secondary => palette.text_secondary,
            Self::Same => palette.text,
        }
    }
}

/// 从主题调色板解析译文文字色（深色画布用深色 `text_secondary` `#A6A6AD`，
/// 浅色用浅色 `text_secondary` `#4E4E55`，均不裸写色值）。
pub(crate) fn translation_text_color(palette: &Palette, style: TranslationTextStyle) -> Hsla {
    style.resolve(palette)
}

/// 正文译文块插件（按当前主题/字号渲染副色译文）。
pub(crate) struct ReaderTranslationPlugin {
    weak: WeakEntity<AppView>,
    body_px: f32,
    line_height: f32,
    text_style: TranslationTextStyle,
    base_url: Option<String>,
    resolver: crate::reader_images::ReaderImageResolver,
    image_sizes: std::collections::HashMap<String, (f32, f32)>,
}

impl ReaderTranslationPlugin {
    pub(crate) fn new(
        weak: WeakEntity<AppView>,
        body_px: f32,
        line_height: f32,
        text_style: TranslationTextStyle,
        base_url: Option<String>,
        resolver: crate::reader_images::ReaderImageResolver,
        image_sizes: std::collections::HashMap<String, (f32, f32)>,
    ) -> Self {
        Self {
            weak,
            body_px,
            line_height,
            text_style,
            base_url,
            resolver,
            image_sizes,
        }
    }
}

impl MarkdownPlugin for ReaderTranslationPlugin {
    fn name(&self) -> &str {
        TR_BLOCK_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Html(html) = node else {
            return None;
        };
        // 解析结果随 MarkdownNode 缓存，每帧 render 只遍历已解析的行内片段。
        let data = with_cached_inline(parse_translation_comment(&html.value)?);
        let text = data.text.clone();
        Some(
            MarkdownNode::new(TR_BLOCK_NAME, data)
                .text(text)
                .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<TranslationBlockData>() else {
            return div().into_any_element();
        };
        let body_px = self.body_px;
        let line_height = self.line_height;
        // 每帧从当前 AppView.palette 解析译文色：主题切换后无需重建 TextView 扩展，
        // 深色画布绝不沿用浅色副色 `#4E4E55`。
        let palette = self
            .weak
            .upgrade()
            .map(|entity| entity.read(cx).palette)
            .unwrap_or_else(Palette::light);
        let text_color = translation_text_color(&palette, self.text_style);
        if data.failed {
            let label = crate::i18n::t("翻译失败 · 重试");
            return div()
                .w_full()
                .pt(px(2.))
                .pb(px(2.))
                .child(render_retry_control(
                    data.block_id.clone(),
                    self.weak.clone(),
                    label,
                    palette.text_secondary,
                    (body_px * 0.86).clamp(11., 14.),
                ))
                .into_any_element();
        }
        let link_color = cx.theme().link;
        let font_px = (body_px * 0.96).max(12.);
        let pieces = if data.inline.is_empty() {
            flatten_translation_pieces(&parse_translation_inline(&data.text))
        } else {
            flatten_translation_pieces(&data.inline)
        };
        let mut body = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .text_size(px(font_px))
            .line_height(relative(line_height))
            .font_weight(FontWeight::LIGHT)
            .text_color(text_color);
        let base_url = self.base_url.clone();
        let mut span_ix = 0usize;
        for piece in pieces {
            match piece {
                TranslationRenderPiece::LineBreak => {
                    body = body.child(div().w_full().h(px(2.)));
                }
                TranslationRenderPiece::Image { src, .. } => {
                    let lower = src.to_ascii_lowercase();
                    if src.trim().is_empty()
                        || lower.starts_with("javascript:")
                        || lower.starts_with("data:")
                        || lower.starts_with("file:")
                        || lower.starts_with("vbscript:")
                    {
                        continue;
                    }
                    span_ix += 1;
                    let source = crate::reader_images::safe_static_source(&self.resolver, &src);
                    let (w, h) = self
                        .image_sizes
                        .get(&src)
                        .copied()
                        .map(|(w, h)| {
                            let scale = (320.0 / w.max(1.0))
                                .min(240.0 / h.max(1.0))
                                .min(1.0);
                            ((w * scale).max(1.0), (h * scale).max(1.0))
                        })
                        .unwrap_or((240.0, 160.0));
                    body = body.child(
                        img(source)
                            .id(format!("rp:tr-img:{}:{}", data.block_id, span_ix))
                            .w(px(w))
                            .h(px(h))
                            .max_w(relative(1.))
                            .rounded(px(4.))
                            .object_fit(ObjectFit::Contain),
                    );
                }
                TranslationRenderPiece::Span(span) => {
                    if span.text.is_empty() {
                        continue;
                    }
                    span_ix += 1;
                    let mut el = div()
                        .id(format!("rp:tr-sp:{}:{}", data.block_id, span_ix))
                        .child(span.text);
                    if span.strong {
                        el = el.font_weight(FontWeight::BOLD);
                    }
                    if span.emphasis {
                        el = el.italic();
                    }
                    if span.code {
                        el = el
                            .px(px(3.))
                            .rounded(px(3.))
                            .bg(palette.hover)
                            .text_size(px((font_px * 0.92).max(11.)));
                    }
                    if let Some(url) = span.link_url.as_deref() {
                        let resolved = if is_http_url(url) {
                            Some(url.to_string())
                        } else {
                            super::logic::resolve_link_url(url, base_url.as_deref())
                        };
                        let openable = resolved.as_deref().is_some_and(|u| {
                            is_http_url(u) || u.to_ascii_lowercase().starts_with("mailto:")
                        });
                        el = el.text_color(link_color).underline().cursor_pointer();
                        if let (true, Some(target)) = (openable, resolved) {
                            el = el.on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            });
                            el = el.on_click(move |_, _, cx| {
                                cx.open_url(&target);
                            });
                        }
                    }
                    body = body.child(el);
                }
            }
        }
        div()
            .w_full()
            .pt(px(2.))
            .pb(px(4.))
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn marker_roundtrip_handles_unicode_and_newlines() {
        let marker = translation_marker("b3", "译文第一行\n第二行 `code`");
        let parsed = parse_translation_comment(&marker).unwrap();
        assert_eq!(parsed.block_id, "b3");
        assert_eq!(parsed.text, "译文第一行\n第二行 `code`");
        assert!(!parsed.failed);
        assert!(marker.starts_with("<!--") && marker.ends_with("-->"));
        assert!(!marker.contains('\n'));
    }

    #[::core::prelude::v1::test]
    fn error_marker_parses() {
        let parsed = parse_translation_comment(&translation_error_marker("b7")).unwrap();
        assert!(parsed.failed);
        assert_eq!(parsed.block_id, "b7");
    }

    fn collect_text(items: &[TranslationInline], out: &mut String) {
        for item in items {
            match item {
                TranslationInline::Text(text) => out.push_str(text),
                TranslationInline::Code(_)
                | TranslationInline::Math(_)
                | TranslationInline::Image { .. } => {}
                TranslationInline::Strong(children)
                | TranslationInline::Emphasis(children)
                | TranslationInline::Link { children, .. } => collect_text(children, out),
            }
        }
    }

    #[::core::prelude::v1::test]
    fn translation_inline_renders_code_links_bold_and_italic_via_ast() {
        let source = "例如，函数 `render_blocks` 返回列表，而 [Markdown 规范](https://spec.commonmark.org/) 解释了 **规则** 与 *语法*。";
        let parsed = parse_translation_inline(source);
        let mut saw_code = false;
        let mut saw_link = false;
        let mut saw_strong = false;
        let mut saw_emphasis = false;
        for item in &parsed {
            match item {
                TranslationInline::Code(code) => {
                    assert_eq!(code, "render_blocks");
                    saw_code = true;
                }
                TranslationInline::Link { url, clickable, .. } => {
                    assert!(clickable, "https link must stay clickable");
                    assert_eq!(url, "https://spec.commonmark.org/");
                    saw_link = true;
                }
                TranslationInline::Strong(children) => {
                    let mut text = String::new();
                    collect_text(children, &mut text);
                    assert_eq!(text, "规则");
                    saw_strong = true;
                }
                TranslationInline::Emphasis(children) => {
                    let mut text = String::new();
                    collect_text(children, &mut text);
                    assert_eq!(text, "语法");
                    saw_emphasis = true;
                }
                _ => {}
            }
        }
        assert!(saw_code && saw_link && saw_strong && saw_emphasis);
        let mut plain = String::new();
        collect_text(&parsed, &mut plain);
        assert!(!plain.contains('`'), "行内代码不应留字面反引号：{plain}");
        assert!(!plain.contains("]("), "链接不应留字面链接语法：{plain}");
        assert!(!plain.contains("**") && !plain.contains('*'), "强调语法不应裸露：{plain}");

        let rendered = sanitized_translation_markdown(source);
        assert!(rendered.contains('`') && rendered.contains("render_blocks"));
        assert!(rendered.contains("](https://spec.commonmark.org/)"));
        assert!(rendered.contains("**规则**") && rendered.contains("*语法*"));
        assert_eq!(
            parse_translation_inline(&rendered),
            parsed,
            "安全序列化后的 Markdown 重解析应还原同一行内结构：{rendered}"
        );
    }

    #[::core::prelude::v1::test]
    fn translation_inline_non_http_links_and_raw_html_stay_plain_text() {
        for bad in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///tmp/a",
            "/relative/path",
            "ftp://example.com/x",
            "https://",
            "https://example.com/a b",
        ] {
            assert!(!is_http_url(bad), "非 http(s) 链接不可点击：{bad}");
        }
        for good in ["https://example.com", "http://example.com/a_(b)", "HTTPS://EXAMPLE.COM/"] {
            assert!(is_http_url(good), "http(s) 链接应可点击：{good}");
        }
        let source = "看 [恶意链接](javascript:alert(1)) 与 [相对链接](/docs) 以及 [规范](https://example.com/a_(b))。";
        let parsed = parse_translation_inline(source);
        let links: Vec<(&str, bool)> = parsed
            .iter()
            .filter_map(|item| match item {
                TranslationInline::Link { url, clickable, .. } => Some((url.as_str(), *clickable)),
                _ => None,
            })
            .collect();
        assert_eq!(
            links,
            vec![
                ("javascript:alert(1)", false),
                ("/docs", true),
                ("https://example.com/a_(b)", true),
            ]
        );
        let rendered = sanitized_translation_markdown(source);
        assert!(!rendered.contains("javascript:"), "危险协议只保留可见文字：{rendered}");
        assert!(rendered.contains("](/docs)"), "相对链接保留可点击结构：{rendered}");
        assert!(rendered.contains("](<https://example.com/a_(b)>)"));

        let html_source = "正文 <script>alert(1)</script> 结束";
        let html_parsed = parse_translation_inline(html_source);
        assert!(html_parsed
            .iter()
            .all(|item| matches!(item, TranslationInline::Text(_))));
        let mut html_text = String::new();
        collect_text(&html_parsed, &mut html_text);
        assert_eq!(html_text, html_source);
        let html_rendered = sanitized_translation_markdown(html_source);
        assert!(!html_rendered.contains("<script>"), "原始 HTML 不得透传：{html_rendered}");
        assert!(!parse_translation_inline(&html_rendered)
            .iter()
            .any(|item| matches!(item, TranslationInline::Strong(_) | TranslationInline::Emphasis(_))));
    }

    #[::core::prelude::v1::test]
    fn translation_retry_control_stops_mouse_down_before_click() {
        let source = include_str!("translation_blocks.rs").replace("\r\n", "\n");
        let start = source
            .find("fn render_retry_control(")
            .expect("retry control helper exists");
        let end = source[start..]
            .find("\n}\n")
            .map(|offset| start + offset)
            .expect("retry control helper ends");
        let body = &source[start..end];
        let mouse_down = body
            .find(".on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())")
            .expect("重试控件必须在 mouse_down 停止传播，避免被正文选择层吞掉");
        let click = body.find(".on_click(").expect("retry control has click handler");
        assert!(mouse_down < click, "stop_propagation 必须先于/挂在同一可点击控件上");
        assert!(body.contains(".occlude()"), "重试控件需要独立命中框");
        assert!(body.contains(".h(px(24.))"), "重试控件需要足够命中高度");
        assert!(body.contains("app.translation_retry_block(block_id, cx)"));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/translation_contrast_tests.rs"]
mod translation_contrast_tests;
