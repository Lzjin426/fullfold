//! Native PDF 渲染用的安全 HTML 片段解析：输入是 `raw_html::render_raw_html`
//! 清洗后的受限 HTML，只转换为文档模型（文本/图片/表格/视频降级），不执行脚本。

use std::collections::HashMap;

use super::native_doc::{
    FigureBlock, HtmlPiece, InlineSpan, ListBlock, ListItem, ListItemBlock, NativeBlock,
    NativeImage, VideoCardBlock,
};
use super::PdfImageAsset;
use super::native_html_parse::{parse_html, Child, Node};

fn attr<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn class_contains(node: &Node, needle: &str) -> bool {
    attr(node, "class")
        .map(|c| c.split_whitespace().any(|w| w == needle))
        .unwrap_or(false)
}

fn find_descendant<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
    for child in &node.children {
        if let Child::Node(n) = child {
            if n.name == name {
                return Some(n);
            }
            if let Some(found) = find_descendant(n, name) {
                return Some(found);
            }
        }
    }
    None
}

fn resolve_data_url_image(src: &str, images: &HashMap<String, PdfImageAsset>) -> Option<NativeImage> {
    let (key, asset) = images
        .iter()
        .find(|(_, a)| a.data_url == src)
        .map(|(k, a)| (k.clone(), a))?;
    Some(NativeImage {
        key,
        width: asset.width,
        height: asset.height,
    })
}

fn plain_text_spans(spans: &[InlineSpan]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect::<String>().trim().to_string()
}

#[derive(Clone, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    muted: bool,
    link: Option<String>,
}

fn push_text_span(out: &mut Vec<InlineSpan>, text: &str, style: &InlineStyle) {
    if text.is_empty() {
        return;
    }
    out.push(InlineSpan {
        text: text.to_string(),
        bold: style.bold,
        italic: style.italic,
        strike: style.strike,
        code: style.code,
        link: style.link.clone(),
        highlight: None,
        math: false,
        muted: style.muted,
    });
}

fn collect_inline_nodes(nodes: &[Child], images: &HashMap<String, PdfImageAsset>) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut style = InlineStyle::default();
    collect_inline_into(nodes, images, &mut style, &mut out);
    out
}

fn collect_inline_into(
    nodes: &[Child],
    images: &HashMap<String, PdfImageAsset>,
    style: &mut InlineStyle,
    out: &mut Vec<InlineSpan>,
) {
    for child in nodes {
        match child {
            Child::Text(text) => push_text_span(out, text, style),
            Child::Node(node) => match node.name.as_str() {
                "br" => push_text_span(out, "\n", style),
                "img" => {
                    let alt = attr(node, "alt").unwrap_or("").trim();
                    let label = if alt.is_empty() {
                        crate::i18n::t("图片未保存到本地").to_string()
                    } else {
                        alt.to_string()
                    };
                    let mut muted_style = style.clone();
                    muted_style.muted = true;
                    push_text_span(out, &label, &muted_style);
                }
                "strong" | "b" => {
                    let old = style.bold;
                    style.bold = true;
                    collect_inline_into(&node.children, images, style, out);
                    style.bold = old;
                }
                "em" | "i" => {
                    let old = style.italic;
                    style.italic = true;
                    collect_inline_into(&node.children, images, style, out);
                    style.italic = old;
                }
                "s" | "del" => {
                    let old = style.strike;
                    style.strike = true;
                    collect_inline_into(&node.children, images, style, out);
                    style.strike = old;
                }
                "code" | "kbd" => {
                    let old = style.code;
                    style.code = true;
                    collect_inline_into(&node.children, images, style, out);
                    style.code = old;
                }
                "a" => {
                    let old = style.link.clone();
                    if let Some(href) = attr(node, "href") {
                        if super::native_doc::safe_link_url(href).is_some() {
                            style.link = Some(href.trim().to_string());
                        }
                    }
                    collect_inline_into(&node.children, images, style, out);
                    style.link = old;
                }
                "span" => {
                    let old = style.muted;
                    if class_contains(node, "img-missing") || class_contains(node, "embed-placeholder") {
                        style.muted = true;
                    }
                    collect_inline_into(&node.children, images, style, out);
                    style.muted = old;
                }
                "mark" => {
                    let old = style.muted;
                    collect_inline_into(&node.children, images, style, out);
                    style.muted = old;
                }
                _ => collect_inline_into(&node.children, images, style, out),
            },
        }
    }
}

fn is_block_node(node: &Node) -> bool {
    matches!(
        node.name.as_str(),
        "figure"
            | "img"
            | "p"
            | "div"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "ul"
            | "ol"
            | "table"
            | "hr"
            | "pre"
            | "details"
            | "summary"
    )
}

fn figure_from_node(
    node: &Node,
    images: &HashMap<String, PdfImageAsset>,
    fallback_alt: &str,
    link: Option<String>,
) -> NativeBlock {
    let img = if node.name == "img" { Some(node) } else { find_descendant(node, "img") };
    let Some(img) = img else {
        let alt = if fallback_alt.is_empty() {
            crate::i18n::t("图片未保存到本地").to_string()
        } else {
            fallback_alt.to_string()
        };
        return NativeBlock::MissingImage(alt);
    };
    let src = attr(img, "src").unwrap_or("");
    let alt_attr = attr(img, "alt").unwrap_or("");
    let caption = find_descendant(node, "figcaption")
        .map(|cap| plain_text_spans(&collect_inline_nodes(&cap.children, images)))
        .unwrap_or_default();
    let alt = if !caption.is_empty() {
        caption
    } else {
        alt_attr.trim().to_string()
    };
    let Some(image) = resolve_data_url_image(src, images) else {
        let label = if alt.is_empty() {
            crate::i18n::t("图片未保存到本地").to_string()
        } else {
            alt
        };
        return NativeBlock::MissingImage(label);
    };
    let portrait = class_contains(node, "portrait") || image.height > image.width;
    NativeBlock::Figure(FigureBlock {
        image,
        alt,
        portrait,
        link,
    })
}

fn video_card_from_node(node: &Node, images: &HashMap<String, PdfImageAsset>) -> NativeBlock {
    let poster = find_descendant(node, "img")
        .and_then(|img| attr(img, "src"))
        .and_then(|src| resolve_data_url_image(src, images));
    let mut prefix = String::new();
    let mut link = None;
    if let Some(cap) = find_descendant(node, "figcaption") {
        if let Some(a) = find_descendant(cap, "a") {
            if let Some(href) = attr(a, "href") {
                if super::native_doc::safe_link_url(href).is_some() {
                    link = Some(href.trim().to_string());
                }
            }
            collect_text_outside_a(&cap.children, &mut prefix);
        } else {
            prefix = plain_text_spans(&collect_inline_nodes(&cap.children, images));
        }
    }
    let prefix = prefix.trim().to_string();
    let prefix = if prefix.is_empty() && link.is_some() {
        crate::i18n::t("视频未嵌入 PDF · 原文视频链接：").to_string()
    } else {
        prefix
    };
    NativeBlock::VideoCard(VideoCardBlock { poster, prefix, link })
}

fn collect_text_outside_a(nodes: &[Child], out: &mut String) {
    for child in nodes {
        match child {
            Child::Text(t) => out.push_str(t),
            Child::Node(n) if n.name == "a" => {}
            Child::Node(n) => collect_text_outside_a(&n.children, out),
        }
    }
}

fn collect_table_rows(node: &Node, images: &HashMap<String, PdfImageAsset>) -> Vec<(bool, Vec<Vec<InlineSpan>>)> {
    let mut rows = Vec::new();
    fn walk(
        node: &Node,
        in_head: bool,
        images: &HashMap<String, PdfImageAsset>,
        rows: &mut Vec<(bool, Vec<Vec<InlineSpan>>)>,
    ) {
        for child in &node.children {
            let Child::Node(n) = child else { continue };
            match n.name.as_str() {
                "thead" => walk(n, true, images, rows),
                "tbody" => walk(n, false, images, rows),
                "tr" => {
                    let mut cells = Vec::new();
                    for c in &n.children {
                        let Child::Node(cell) = c else { continue };
                        if cell.name == "th" || cell.name == "td" {
                            let mut spans = collect_inline_nodes(&cell.children, images);
                            if spans.iter().all(|s| s.text.trim().is_empty()) {
                                spans.clear();
                            }
                            cells.push(spans);
                        }
                    }
                    if !cells.is_empty() {
                        let head_row = in_head
                            || n.children.iter().any(|c| {
                                matches!(c, Child::Node(cell) if cell.name == "th")
                            });
                        rows.push((head_row, cells));
                    }
                }
                _ => {}
            }
        }
    }
    walk(node, false, images, &mut rows);
    rows
}

fn convert_block(node: &Node, images: &HashMap<String, PdfImageAsset>) -> Vec<HtmlPiece> {
    match node.name.as_str() {
        "figure" => {
            let block = if class_contains(node, "video-card") {
                video_card_from_node(node, images)
            } else {
                figure_from_node(node, images, "", None)
            };
            vec![HtmlPiece::Block(block)]
        }
        "img" => vec![HtmlPiece::Block(figure_from_node(node, images, "", None))],
        "hr" => vec![HtmlPiece::Block(NativeBlock::HorizontalRule)],
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = match node.name.as_str() {
                "h1" | "h2" => 2,
                "h3" => 3,
                _ => 4,
            };
            let text = plain_text_spans(&collect_inline_nodes(&node.children, images));
            if text.is_empty() {
                Vec::new()
            } else {
                vec![HtmlPiece::Block(NativeBlock::Heading { level, text })]
            }
        }
        "pre" => {
            let text = plain_text_raw(&node.children);
            let lang = attr(node, "data-lang").unwrap_or("").to_string();
            vec![HtmlPiece::Block(NativeBlock::CodeBlock { lang, text })]
        }
        "blockquote" => {
            let spans = collect_inline_nodes(&node.children, images);
            if plain_text_spans(&spans).is_empty() {
                Vec::new()
            } else {
                vec![HtmlPiece::Block(NativeBlock::BlockQuote(spans))]
            }
        }
        "ul" | "ol" => {
            let list = list_from_html_node(node, images);
            if list.items.is_empty() {
                Vec::new()
            } else {
                vec![HtmlPiece::Block(NativeBlock::List(list))]
            }
        }
        "table" => {
            let rows = collect_table_rows(node, images);
            if rows.is_empty() {
                return Vec::new();
            }
            let mut head = Vec::new();
            let mut body = Vec::new();
            for (is_head, cells) in rows {
                if is_head && body.is_empty() {
                    head.push(cells);
                } else {
                    body.push(cells);
                }
            }
            vec![HtmlPiece::Block(NativeBlock::Table(super::native_doc::TableBlock {
                head,
                rows: body,
            }))]
        }
        "p" | "div" | "section" | "article" | "header" | "footer" | "details" | "summary" => {
            if class_contains(node, "img-missing") {
                let label = plain_text_spans(&collect_inline_nodes(&node.children, images));
                let label = if label.is_empty() {
                    crate::i18n::t("图片未保存到本地").to_string()
                } else {
                    label
                };
                return vec![HtmlPiece::Block(NativeBlock::MissingImage(label))];
            }
            let has_block_child = node.children.iter().any(|c| match c {
                Child::Node(n) => is_block_node(n) || has_img_descendant(n),
                Child::Text(_) => false,
            });
            if has_block_child {
                convert_children_sequence(&node.children, images)
            } else {
                let spans = collect_inline_nodes(&node.children, images);
                if plain_text_spans(&spans).is_empty() {
                    Vec::new()
                } else {
                    vec![HtmlPiece::Block(NativeBlock::Paragraph(spans))]
                }
            }
        }
        _ => convert_children_sequence(&node.children, images),
    }
}

fn plain_text_raw(nodes: &[Child]) -> String {
    let mut out = String::new();
    fn walk(nodes: &[Child], out: &mut String) {
        for child in nodes {
            match child {
                Child::Text(t) => out.push_str(t),
                Child::Node(n) => walk(&n.children, out),
            }
        }
    }
    walk(nodes, &mut out);
    out
}

fn list_from_html_node(node: &Node, images: &HashMap<String, PdfImageAsset>) -> ListBlock {
    let ordered = node.name == "ol";
    let start = attr(node, "start")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(1);
    let mut items = Vec::new();
    for child in &node.children {
        let Child::Node(li) = child else { continue };
        if li.name != "li" {
            continue;
        }
        let pieces = convert_children_sequence(&li.children, images);
        let mut blocks = Vec::new();
        let mut pending: Vec<InlineSpan> = Vec::new();
        for piece in pieces {
            match piece {
                HtmlPiece::Inline(spans) => pending.extend(spans),
                HtmlPiece::Block(NativeBlock::Paragraph(spans)) => {
                    if !plain_text_spans(&pending).is_empty() {
                        blocks.push(ListItemBlock::Paragraph(std::mem::take(&mut pending)));
                    } else {
                        pending.clear();
                    }
                    blocks.push(ListItemBlock::Paragraph(spans));
                }
                HtmlPiece::Block(NativeBlock::List(list)) => {
                    if !plain_text_spans(&pending).is_empty() {
                        blocks.push(ListItemBlock::Paragraph(std::mem::take(&mut pending)));
                    } else {
                        pending.clear();
                    }
                    blocks.push(ListItemBlock::List(list));
                }
                HtmlPiece::Block(NativeBlock::Figure(fig)) => {
                    if !plain_text_spans(&pending).is_empty() {
                        blocks.push(ListItemBlock::Paragraph(std::mem::take(&mut pending)));
                    } else {
                        pending.clear();
                    }
                    blocks.push(ListItemBlock::Figure(fig));
                }
                HtmlPiece::Block(NativeBlock::MissingImage(label)) => {
                    pending.push(InlineSpan {
                        text: label,
                        muted: true,
                        ..Default::default()
                    });
                }
                HtmlPiece::Block(NativeBlock::BlockQuote(spans)) => pending.extend(spans),
                HtmlPiece::Block(NativeBlock::CodeBlock { text, .. }) => {
                    pending.push(InlineSpan {
                        text,
                        code: true,
                        ..Default::default()
                    });
                }
                HtmlPiece::Block(_) => {}
            }
        }
        if !plain_text_spans(&pending).is_empty() {
            blocks.push(ListItemBlock::Paragraph(pending));
        }
        if !blocks.is_empty() {
            items.push(ListItem { task: None, blocks });
        }
    }
    ListBlock {
        ordered,
        start,
        items,
    }
}

fn has_img_descendant(node: &Node) -> bool {
    if node.name == "img" {
        return true;
    }
    node.children.iter().any(|c| match c {
        Child::Node(n) => has_img_descendant(n),
        Child::Text(_) => false,
    })
}

fn flush_pending(out: &mut Vec<HtmlPiece>, pending: &mut Vec<InlineSpan>) {
    if !plain_text_spans(pending).is_empty() {
        out.push(HtmlPiece::Inline(std::mem::take(pending)));
    } else {
        pending.clear();
    }
}

fn convert_inline_with_images(
    nodes: &[Child],
    images: &HashMap<String, PdfImageAsset>,
    style: &mut InlineStyle,
    pending: &mut Vec<InlineSpan>,
    out: &mut Vec<HtmlPiece>,
) {
    for child in nodes {
        match child {
            Child::Text(text) => push_text_span(pending, text, style),
            Child::Node(node) if node.name == "img" => {
                flush_pending(out, pending);
                out.push(HtmlPiece::Block(figure_from_node(
                    node,
                    images,
                    "",
                    style.link.clone(),
                )));
            }
            Child::Node(node) if is_block_node(node) => {
                flush_pending(out, pending);
                out.extend(convert_block(node, images));
            }
            Child::Node(node) if has_img_descendant(node) => match node.name.as_str() {
                "a" => {
                    let old = style.link.clone();
                    if let Some(href) = attr(node, "href") {
                        if super::native_doc::safe_link_url(href).is_some() {
                            style.link = Some(href.trim().to_string());
                        }
                    }
                    convert_inline_with_images(&node.children, images, style, pending, out);
                    style.link = old;
                }
                "strong" | "b" => {
                    let old = style.bold;
                    style.bold = true;
                    convert_inline_with_images(&node.children, images, style, pending, out);
                    style.bold = old;
                }
                "em" | "i" => {
                    let old = style.italic;
                    style.italic = true;
                    convert_inline_with_images(&node.children, images, style, pending, out);
                    style.italic = old;
                }
                "s" | "del" => {
                    let old = style.strike;
                    style.strike = true;
                    convert_inline_with_images(&node.children, images, style, pending, out);
                    style.strike = old;
                }
                "code" | "kbd" => {
                    let old = style.code;
                    style.code = true;
                    convert_inline_with_images(&node.children, images, style, pending, out);
                    style.code = old;
                }
                "span" => {
                    let old = style.muted;
                    if class_contains(node, "img-missing")
                        || class_contains(node, "embed-placeholder")
                    {
                        style.muted = true;
                    }
                    convert_inline_with_images(&node.children, images, style, pending, out);
                    style.muted = old;
                }
                _ => {
                    convert_inline_with_images(&node.children, images, style, pending, out);
                }
            },
            Child::Node(_) => {
                collect_inline_into(
                    std::slice::from_ref(child),
                    images,
                    style,
                    pending,
                );
            }
        }
    }
}

fn convert_children_sequence(
    children: &[Child],
    images: &HashMap<String, PdfImageAsset>,
) -> Vec<HtmlPiece> {
    let mut out = Vec::new();
    let mut pending = Vec::new();
    let mut style = InlineStyle::default();
    convert_inline_with_images(children, images, &mut style, &mut pending, &mut out);
    flush_pending(&mut out, &mut pending);
    out
}

/// 解析清洗后的 HTML 片段为文档模型片段（内联样式或块）。
pub(super) fn parse_sanitized_html(
    html: &str,
    images: &HashMap<String, PdfImageAsset>,
) -> Vec<HtmlPiece> {
    let root = parse_html(html);
    convert_children_sequence(&root.children, images)
}
