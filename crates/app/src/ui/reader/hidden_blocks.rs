//! 展示层隐藏连续视频的「成组占位注释」。
//!
//! 连续 `<video data-ff-id>` 节点中，仅保留第一块用于渲染整组；
//! 其余块在展示 Markdown 里替换为单行 HTML 注释（TextView 解析为空 HTML 根，高度与
//! 段落间距均为 0），原始字节/偏移通过 `IndentMap` 的 rewrite 映射保留。
//! 注释内以十六进制保存原 Markdown，供视频组插件还原同组后续条目。
//!
//! 连续纯图片段落不再折叠（全部交给 `CenteredImagePlugin` 按原图比例完整竖排）。

use std::ops::Range;

use gpui_kit::component::text::markdown_ast::Node;

use crate::ui::reader_inline_html::InlineHtmlRewrite;
use crate::ui::reader_video::{VideoBlockData, parse_video_block_node};

const VIDEO_PREFIX: &str = "<!--fullfold-hidden-video:";
const COMMENT_SUFFIX: &str = "-->";

fn parse_options() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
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

fn hidden_comment(prefix: &str, markdown: &str) -> String {
    format!(
        "{prefix}{}{COMMENT_SUFFIX}",
        hex_encode(markdown.trim().as_bytes())
    )
}

pub(crate) fn hidden_video_comment(markdown: &str) -> String {
    hidden_comment(VIDEO_PREFIX, markdown)
}

fn decode_hidden_markdown(html: &str, prefix: &str) -> Option<String> {
    let body = html.trim().strip_prefix(prefix)?.strip_suffix(COMMENT_SUFFIX)?;
    let raw = hex_decode(body)?;
    let raw = raw.trim().to_string();
    (!raw.is_empty()).then_some(raw)
}

pub(crate) fn parse_hidden_video_markdown(raw: &str) -> Option<VideoBlockData> {
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(raw, &parse_options())
    }))
    .ok()?
    .ok()?;
    let Node::Root(root) = parsed else {
        return None;
    };
    parse_video_block_node(root.children.first()?)
}

/// 解析隐藏视频注释（`Node::Html` 值）。
pub(crate) fn parse_hidden_video_comment(html: &str) -> Option<VideoBlockData> {
    let raw = decode_hidden_markdown(html, VIDEO_PREFIX)?;
    parse_hidden_video_markdown(&raw)
}

/// 生成展示层隐藏连续视频后续块的 rewrite 集合；
/// 连续纯图片段落保持原样，不再折叠成网格图组。
fn could_be_trailing_tag_pair(orig: &str) -> bool {
    let mut non_empty = orig.lines().rev().filter(|line| !line.trim().is_empty());
    let Some(last) = non_empty.next() else {
        return false;
    };
    let Some(prev) = non_empty.next() else {
        return false;
    };
    let tag_only_line = |line: &str| {
        let mut tokens = line.split_whitespace();
        tokens.next().is_some()
            && tokens.all(|token| {
                token
                    .strip_prefix('#')
                    .is_some_and(|rest| !rest.is_empty())
            })
            && line
                .split_whitespace()
                .all(|token| token.strip_prefix('#').is_some_and(|rest| !rest.is_empty()))
    };
    tag_only_line(last) && tag_only_line(prev)
}

pub(crate) fn hidden_group_rewrites(orig: &str) -> Vec<InlineHtmlRewrite> {
    if !orig.contains("<video") && !could_be_trailing_tag_pair(orig) {
        return Vec::new();
    }
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(orig, &parse_options())
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let nodes = &root.children;
    let mut i = 0usize;
    while i < nodes.len() {
        if parse_video_block_node(&nodes[i]).is_some() {
            let mut hidden = Vec::new();
            let mut j = i + 1;
            while j < nodes.len() {
                if parse_video_block_node(&nodes[j]).is_none() {
                    break;
                }
                if let Some(pos) = nodes[j].position() {
                    hidden.push(pos.start.offset..pos.end.offset);
                }
                j += 1;
            }
            for range in hidden {
                if let Some(raw) = orig.get(range.clone()) {
                    out.push(InlineHtmlRewrite {
                        src: range,
                        replacement: hidden_video_comment(raw),
                    });
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    // 兼容旧剪藏：若正文最后两个段落均为纯 #话题 行且内容重复，展示层隐藏重复末段（不改原文件）。
    if nodes.len() >= 2
        && let (Node::Paragraph(prev), Node::Paragraph(last)) = (&nodes[nodes.len() - 2], &nodes[nodes.len() - 1])
        && let (Some(prev_pos), Some(last_pos)) = (prev.position.as_ref(), last.position.as_ref())
        && let (Some(prev_raw), Some(last_raw)) = (
            orig.get(prev_pos.start.offset..prev_pos.end.offset),
            orig.get(last_pos.start.offset..last_pos.end.offset),
        )
        && duplicate_trailing_tag_paragraph(prev_raw, last_raw)
    {
        out.push(InlineHtmlRewrite {
            src: last_pos.start.offset..last_pos.end.offset,
            replacement: "<!--ff-dup-tags-->".to_string(),
        });
    }
    out
}

fn normalized_hashtag_tokens(raw: &str) -> Option<Vec<String>> {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|tok| tok.trim())
        .filter(|tok| !tok.is_empty())
        .map(|tok| {
            let stripped = tok.trim_start_matches('#');
            if tok.starts_with('#') && !stripped.is_empty() {
                Some(stripped.to_lowercase())
            } else {
                None
            }
        })
        .collect::<Option<Vec<_>>>()?;
    (!tokens.is_empty()).then_some(tokens)
}

fn duplicate_trailing_tag_paragraph(prev_raw: &str, last_raw: &str) -> bool {
    match (
        normalized_hashtag_tokens(prev_raw),
        normalized_hashtag_tokens(last_raw),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// 检查重写区间是否与给定区间重叠（供展示层合并事件时去重）。
pub(crate) fn ranges_overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}
