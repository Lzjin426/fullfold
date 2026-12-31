use super::*;
use super::css::esc;
use super::markdown::{collect_outline, mask_duplicate_title};

pub(super) fn render_highlights_summary(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
) -> String {
    if !doc.include_highlights || doc.highlights.is_empty() {
        return String::new();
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
    let mut out = String::new();
    out.push_str("<section class=\"summary\">");
    out.push_str(&format!("<div class=\"eyebrow\">{}</div>", esc(&domain)));
    out.push_str(&format!(
        "<h1>{}</h1>",
        esc(crate::i18n::t("高亮与批注"))
    ));
    out.push_str(&format!(
        "<div class=\"meta\">{}　/　{} {}　{} {}</div>",
        esc(doc.title.trim()),
        doc.highlights.len(),
        esc(crate::i18n::t("处高亮")),
        note_count,
        esc(crate::i18n::t("条批注")),
    ));
    for (idx, hl) in doc.highlights.iter().enumerate() {
        let color = normalize_color_key(&hl.color);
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
        out.push_str("<div class=\"hl-item\">");
        out.push_str(&format!(
            "<div class=\"hl-head\"><span class=\"hl-num\">{:02}</span><span class=\"hl-label\">{}</span></div>",
            idx + 1,
            esc(&label)
        ));
        let quote = if hl.quote.trim().is_empty() {
            crate::i18n::t("（无引文）").to_string()
        } else {
            hl.quote.trim().to_string()
        };
        out.push_str(&format!(
            "<div class=\"hl-quote hl-{color}\">{}</div>",
            esc(&quote)
        ));
        if !hl.note.trim().is_empty() {
            out.push_str(&format!(
                "<div class=\"hl-note\">{}</div>",
                esc(hl.note.trim()).replace('\n', "<br>")
            ));
        }
        // 打印分页由 WebView 的打印引擎在排版阶段决定，HTML 里拿不到元素实际页码；
        // 与样张「第 N 页 / 第 M 段」的页码差异按已知边界记录，这里只给可靠的段号。
        let meta = if para_no > 0 {
            crate::i18n::tf("第 {n} 段", &[("n", para_no.to_string())])
        } else {
            crate::i18n::t("网页快照标注").to_string()
        };
        out.push_str(&format!("<div class=\"hl-meta\">{}</div>", esc(&meta)));
        out.push_str("</div>");
    }
    if doc.cover_key.is_none() && images.is_empty() {
        // 无图文档也保持相同版式；此处不追加内容，避免汇总页出现空块。
    }
    out.push_str("</section>\n");
    out
}
