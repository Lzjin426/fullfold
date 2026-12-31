//! 跨平台 A4 文档模型构建入口：把 `PdfDocument` 解析为块与内联样式，供 macOS 原生渲染使用。
//! Markdown 细节在 `native_markdown.rs`，高亮汇总在 `native_summary.rs`，纯逻辑可单测。

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use pulldown_cmark::{Event, Options, Parser, Tag};

use super::css::format_date;
use super::markdown::{highlight_spans, mask_duplicate_title, resolve_asset};
use super::{normalize_image_dest, source_domain, PdfDocument, PdfImageAsset};
use crate::platform::pdf::check_pdf_elapsed;

pub(crate) use super::native_types::*;

/// 正文链接只允许 http/https/mailto，与 HTML 版清洗规则一致。
pub(super) fn safe_link_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:"))
    {
        return None;
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '"' | '<' | '>' | '`' | '|' | '^' | '\\')
    }) {
        return None;
    }
    Some(trimmed.to_string())
}

pub(super) fn resolve_native_image(
    dest: &str,
    images: &HashMap<String, PdfImageAsset>,
) -> Option<NativeImage> {
    let asset = resolve_asset(dest, images)?;
    let norm = normalize_image_dest(dest)?;
    let key = if images.contains_key(&norm) {
        norm
    } else {
        norm.rsplit('/').next().unwrap_or(&norm).to_string()
    };
    Some(NativeImage {
        key,
        width: asset.width,
        height: asset.height,
    })
}

pub(super) fn figure_from_dest_with_link(
    dest: &str,
    alt: &str,
    images: &HashMap<String, PdfImageAsset>,
    portrait_override: Option<bool>,
    link: Option<String>,
) -> NativeBlock {
    let alt_trim = alt.trim();
    let Some(image) = resolve_native_image(dest, images) else {
        let label = if alt_trim.is_empty() {
            crate::i18n::t("图片未保存到本地").to_string()
        } else {
            alt_trim.to_string()
        };
        return NativeBlock::MissingImage(label);
    };
    let portrait = portrait_override.unwrap_or(image.height > image.width);
    NativeBlock::Figure(FigureBlock {
        image,
        alt: alt_trim.to_string(),
        portrait,
        link,
    })
}

fn collect_cover_block(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
    source: &str,
    started: Instant,
) -> Result<Option<NativeBlock>, String> {
    let Some(cover) = doc.cover_key else {
        return Ok(None);
    };
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    let mut referenced: HashSet<String> = HashSet::new();
    for (idx, (ev, _)) in Parser::new_ext(source, options).into_offset_iter().enumerate() {
        if idx % 64 == 0 {
            check_pdf_elapsed(started)?;
        }
        if let Event::Start(Tag::Image { dest_url, .. }) = ev {
            if let Some(norm) = normalize_image_dest(&dest_url) {
                referenced.insert(norm);
            }
        }
    }
    if referenced.contains(&cover.replace('\\', "/")) || resolve_asset(cover, images).is_none() {
        return Ok(None);
    }
    Ok(Some(figure_from_dest_with_link(cover, "", images, None, None)))
}

/// 仅测试/无超时场景使用；生产 macOS 路径必须调 `build_native_document_at` 传播错误。
#[cfg(test)]
pub(crate) fn build_native_document(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
) -> NativeDocument {
    build_native_document_at(doc, images, Instant::now())
        .unwrap_or_else(|_| NativeDocument {
            blocks: Vec::new(),
            title: doc.title.to_string(),
            domain: String::new(),
        })
}

pub(crate) fn build_native_document_at(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
    started: Instant,
) -> Result<NativeDocument, String> {
    check_pdf_elapsed(started)?;
    let domain = doc
        .source_url
        .and_then(source_domain)
        .unwrap_or_else(|| crate::i18n::t("本地剪藏").to_string());
    let title = if doc.title.trim().is_empty() {
        crate::i18n::t("未命名剪藏").to_string()
    } else {
        doc.title.trim().to_string()
    };
    let mut blocks = vec![
        NativeBlock::Eyebrow(domain.clone()),
        NativeBlock::Title(title.clone()),
    ];
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = doc.author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(author.to_string());
    }
    if let Some(date) = doc.published_at.map(format_date).filter(|s| !s.is_empty()) {
        meta_parts.push(date);
    }
    if !meta_parts.is_empty() {
        blocks.push(NativeBlock::Meta(meta_parts.join("　　")));
    }
    if !doc.note.trim().is_empty() {
        blocks.push(NativeBlock::Note(NoteBlock {
            label: crate::i18n::t("备注").to_string(),
            text: doc.note.trim().to_string(),
        }));
    }

    let base_source = mask_duplicate_title(doc.body_markdown, doc.title);
    let masked = super::raw_html::mask_unclosed_raw_blocks(&base_source, started)?;
    let source = masked.as_deref().unwrap_or(&base_source);
    let hl_spans = highlight_spans(doc.highlights, source.len(), doc.include_highlights);
    if let Some(cover) = collect_cover_block(doc, images, source, started)? {
        blocks.push(cover);
    }
    let mut markdown_blocks = super::native_markdown::build_markdown_blocks(
        doc, images, source, &hl_spans, started,
    )?;
    blocks.append(&mut markdown_blocks);
    check_pdf_elapsed(started)?;
    if let Some(summary) = super::native_summary::build_summary(doc, Some(started))? {
        blocks.push(NativeBlock::PageBreak);
        blocks.push(NativeBlock::Summary(summary));
    }
    check_pdf_elapsed(started)?;
    Ok(NativeDocument {
        blocks,
        title,
        domain,
    })
}
