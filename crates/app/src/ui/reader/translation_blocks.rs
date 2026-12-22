//! 正文译文块 Markdown 插件：把 `<!--ff-tr:...-->` 注释渲染为柔和副色译文段落，
//! 失败块渲染为可点击的「翻译失败 · 重试」温和提示。
//!
//! 译文块不进入原文 Markdown，也不给右侧批注区添加任何竖线/卡片/阴影。

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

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
    })
}

/// 正文译文块插件（按当前主题/字号渲染副色译文）。
pub(crate) struct ReaderTranslationPlugin {
    weak: WeakEntity<AppView>,
    body_px: f32,
    line_height: f32,
    text_color: Hsla,
}

impl ReaderTranslationPlugin {
    pub(crate) fn new(
        weak: WeakEntity<AppView>,
        body_px: f32,
        line_height: f32,
        text_color: Hsla,
    ) -> Self {
        Self {
            weak,
            body_px,
            line_height,
            text_color,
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
        let data = parse_translation_comment(&html.value)?;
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
        let text_color = self.text_color;
        if data.failed {
            let block_id = data.block_id.clone();
            let weak = self.weak.clone();
            let label = crate::i18n::t("翻译失败 · 重试");
            return div()
                .w_full()
                .pt(px(2.))
                .pb(px(2.))
                .child(
                    div()
                        .id(format!("rp:tr-retry:{}", data.block_id))
                        .cursor_pointer()
                        .text_size(px((body_px * 0.86).clamp(11., 14.)))
                        .line_height(relative(1.5))
                        .text_color(cx.theme().muted_foreground)
                        .hover(|s| s.underline())
                        .child(label)
                        .on_click(move |_, _, cx| {
                            let block_id = block_id.clone();
                            let _ = weak.update(cx, |app, cx| {
                                app.translation_retry_block(block_id, cx);
                            });
                        }),
                )
                .into_any_element();
        }
        div()
            .w_full()
            .pt(px(2.))
            .pb(px(4.))
            .text_size(px((body_px * 0.96).max(12.)))
            .font_weight(FontWeight::LIGHT)
            .line_height(relative(line_height))
            .text_color(text_color)
            .child(data.text.clone())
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
}
