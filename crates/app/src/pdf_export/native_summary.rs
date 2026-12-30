//! 高亮/批注汇总页数据：章节标签、文首回退、段落编号、引用与批注，带截止时间检查。

use std::time::Instant;

use fullfold_core::highlight::normalize_color_key;

use super::markdown::{collect_outline, mask_duplicate_title};
use super::{source_domain, PdfDocument};
use crate::platform::pdf::check_pdf_elapsed;

pub(super) fn build_summary(
    doc: &PdfDocument<'_>,
    started: Option<Instant>,
) -> Result<Option<super::native_types::SummaryBlock>, String> {
    if !doc.include_highlights || doc.highlights.is_empty() {
        return Ok(None);
    }
    if let Some(started) = started {
        check_pdf_elapsed(started)?;
    }
    let source = mask_duplicate_title(doc.body_markdown, doc.title);
    let outline = collect_outline(&source);
    let note_count = doc
        .highlights
        .iter()
        .filter(|h| !h.note.trim().is_empty())
        .count();
    let domain = doc
        .source_url
        .and_then(source_domain)
        .unwrap_or_else(|| crate::i18n::t("本地剪藏").to_string());
    let meta = format!(
        "{}　/　{} {}　{} {}",
        doc.title.trim(),
        doc.highlights.len(),
        crate::i18n::t("处高亮"),
        note_count,
        crate::i18n::t("条批注"),
    );
    let mut items = Vec::new();
    for (idx, hl) in doc.highlights.iter().enumerate() {
        if idx % 32 == 0 {
            if let Some(started) = started {
                check_pdf_elapsed(started)?;
            }
        }
        let color = normalize_color_key(&hl.color).to_string();
        let heading = outline
            .headings
            .iter()
            .rev()
            .find(|(end, _)| *end <= hl.start)
            .map(|(_, text)| text.clone());
        let label = heading.unwrap_or_else(|| crate::i18n::t("文首").to_string());
        let para_no = outline
            .paragraphs
            .iter()
            .find(|(range, _)| range.contains(&hl.start))
            .map(|(_, n)| *n)
            .or_else(|| {
                outline
                    .paragraphs
                    .iter()
                    .filter(|(range, _)| range.start <= hl.start)
                    .map(|(_, n)| *n)
                    .max()
            })
            .unwrap_or(0);
        let quote = if hl.quote.trim().is_empty() {
            crate::i18n::t("（无引文）").to_string()
        } else {
            hl.quote.trim().to_string()
        };
        let meta_item = if para_no > 0 {
            crate::i18n::tf("第 {n} 段", &[("n", para_no.to_string())])
        } else {
            crate::i18n::t("网页快照标注").to_string()
        };
        items.push(super::native_types::SummaryItem {
            number: idx + 1,
            label,
            quote,
            note: hl.note.trim().to_string(),
            meta: meta_item,
            color,
        });
    }
    if let Some(started) = started {
        check_pdf_elapsed(started)?;
    }
    Ok(Some(super::native_types::SummaryBlock {
        domain,
        title: crate::i18n::t("高亮与批注").to_string(),
        meta,
        items,
    }))
}
