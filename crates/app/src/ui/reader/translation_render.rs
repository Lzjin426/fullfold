//! 译文行内片段扁平化（纯函数，供轻量译文渲染复用）。

use super::translation_blocks::TranslationInline;

/// 扁平化后的译文行内片段（轻量控件直接渲染，不再创建嵌套 TextView）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TranslationRenderSpan {
    pub(super) text: String,
    pub(super) strong: bool,
    pub(super) emphasis: bool,
    pub(super) code: bool,
    pub(super) link_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TranslationRenderPiece {
    Span(TranslationRenderSpan),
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
    code: bool,
    link_url: Option<&str>,
    out: &mut Vec<TranslationRenderPiece>,
) {
    for item in items {
        match item {
            TranslationInline::Text(text) => {
                push_render_text(text, strong, emphasis, code, link_url, out)
            }
            TranslationInline::Code(value) => {
                push_render_text(value, strong, emphasis, true, link_url, out)
            }
            TranslationInline::Math(value) => {
                push_render_text(value, strong, emphasis, true, link_url, out)
            }
            TranslationInline::Strong(children) => {
                flatten_translation_inline(children, true, emphasis, code, link_url, out)
            }
            TranslationInline::Emphasis(children) => {
                flatten_translation_inline(children, strong, true, code, link_url, out)
            }
            TranslationInline::Link { children, url, .. } => {
                flatten_translation_inline(children, strong, emphasis, code, Some(url), out)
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
    code: bool,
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
            out.push(TranslationRenderPiece::Span(TranslationRenderSpan {
                text: piece.to_string(),
                strong,
                emphasis,
                code,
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

