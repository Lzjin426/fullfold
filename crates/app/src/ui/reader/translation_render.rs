//! 译文行内片段扁平化（纯函数，供轻量译文渲染复用）。
//!
//! `Code` 与 `Math` 是原子片段：不按空白拆分，保证行内代码保持单个节点、
//! 公式走数学排版而不是退化成普通文本或 code 样式。

use super::translation_blocks::TranslationInline;

/// 扁平化后的译文行内片段（轻量控件直接渲染，不再创建嵌套 TextView）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TranslationRenderSpan {
    pub(super) text: String,
    pub(super) strong: bool,
    pub(super) emphasis: bool,
    pub(super) strikethrough: bool,
    pub(super) link_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TranslationRenderPiece {
    /// 普通文字，按空白拆成可换行的词片段。
    Text(TranslationRenderSpan),
    /// 行内代码：整段一个原子节点，绝不按空白/标点拆分。
    Code(TranslationRenderSpan),
    /// 行内公式：整段一个原子节点，渲染时交给 KaTeX 排版。
    Math(TranslationRenderSpan),
    LineBreak,
    Image {
        src: String,
        alt: String,
    },
}

fn flatten_translation_inline(
    items: &[TranslationInline],
    strong: bool,
    emphasis: bool,
    strikethrough: bool,
    link_url: Option<&str>,
    out: &mut Vec<TranslationRenderPiece>,
) {
    for item in items {
        match item {
            TranslationInline::Text(text) => {
                push_render_text(text, strong, emphasis, strikethrough, link_url, out)
            }
            TranslationInline::Code(value) => {
                if !value.is_empty() {
                    out.push(TranslationRenderPiece::Code(TranslationRenderSpan {
                        text: value.clone(),
                        strong,
                        emphasis,
                        strikethrough,
                        link_url: link_url.map(str::to_string),
                    }));
                }
            }
            TranslationInline::Math(value) => {
                if !value.is_empty() {
                    out.push(TranslationRenderPiece::Math(TranslationRenderSpan {
                        text: value.clone(),
                        strong,
                        emphasis,
                        strikethrough,
                        link_url: link_url.map(str::to_string),
                    }));
                }
            }
            TranslationInline::Strong(children) => {
                flatten_translation_inline(children, true, emphasis, strikethrough, link_url, out)
            }
            TranslationInline::Emphasis(children) => {
                flatten_translation_inline(children, strong, true, strikethrough, link_url, out)
            }
            TranslationInline::Strikethrough(children) => {
                flatten_translation_inline(children, strong, emphasis, true, link_url, out)
            }
            TranslationInline::Link { children, url, .. } => {
                flatten_translation_inline(
                    children,
                    strong,
                    emphasis,
                    strikethrough,
                    Some(url),
                    out,
                )
            }
            TranslationInline::Image { alt, url } => {
                out.push(TranslationRenderPiece::Image {
                    src: url.clone(),
                    alt: alt.clone(),
                });
            }
        }
    }
}

fn push_render_text(
    text: &str,
    strong: bool,
    emphasis: bool,
    strikethrough: bool,
    link_url: Option<&str>,
    out: &mut Vec<TranslationRenderPiece>,
) {
    let mut lines = text.split('\n').peekable();
    let mut first = true;
    while let Some(line) = lines.next() {
        if !first {
            out.push(TranslationRenderPiece::LineBreak);
        }
        first = false;
        let mut rest = line;
        while !rest.is_empty() {
            let is_ws = rest.chars().next().is_some_and(char::is_whitespace);
            let end = rest
                .char_indices()
                .find(|(_, ch)| ch.is_whitespace() != is_ws)
                .map(|(ix, _)| ix)
                .unwrap_or(rest.len());
            let (piece, next) = rest.split_at(end);
            out.push(TranslationRenderPiece::Text(TranslationRenderSpan {
                text: piece.to_string(),
                strong,
                emphasis,
                strikethrough,
                link_url: link_url.map(str::to_string),
            }));
            rest = next;
        }
    }
}

pub(super) fn flatten_translation_pieces(items: &[TranslationInline]) -> Vec<TranslationRenderPiece> {
    let mut out = Vec::new();
    flatten_translation_inline(items, false, false, false, None, &mut out);
    out
}
