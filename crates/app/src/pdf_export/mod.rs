//! A4 PDF 导出：纯 HTML 排版、文件名保护与高亮/批注汇总。
//!
//! 版式对照「A-清爽单栏」纸样：A4 竖版、上下留白克制、单栏 12pt/22pt 正文，
//! 正文字体继承阅读器当前字体；正文高亮只画轻色下划线，打印不糊字。
//! 网页字体/图片均由后台在导出前解析：本地图片内嵌为 data URL，等待
//! `document.fonts.ready` 与全部图片解码后再调用原生 WebView2 `PrintToPdf`。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::Highlight;
use fullfold_core::highlight::{HIGHLIGHT_COLORS, normalize_color_key};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// 一张已读取的本地配图（内嵌 data URL，避免打印时再触网或跨域）。
#[derive(Debug, Clone)]
pub(crate) struct PdfImageAsset {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
}

/// 视频块降级信息：PDF 不嵌入视频帧或播放器，只输出封面图与原文视频链接标注。
#[derive(Debug, Clone, Default)]
pub(crate) struct PdfVideoAsset {
    /// 原文视频页 / 直链（仅 http/https 会在页面中渲染为可点击链接）。
    pub link: String,
    /// 已内嵌封面图在 `images` 映射中的键；取不到封面时为 `None`。
    pub poster_key: Option<String>,
}

/// 一篇待排版的 A4 PDF 文档。
pub(crate) struct PdfDocument<'a> {
    pub title: &'a str,
    pub author: Option<&'a str>,
    pub published_at: Option<&'a str>,
    pub source_url: Option<&'a str>,
    pub body_markdown: &'a str,
    pub note: &'a str,
    pub highlights: &'a [Highlight],
    pub include_highlights: bool,
    /// 阅读器当前命中的实际字族；`None` 按预设回退平台候选。
    pub font_family: Option<&'a str>,
    pub font_preset: &'a str,
    /// 未被正文引用的封面（可选）；若存在会排在图 01 位置。
    pub cover_key: Option<&'a str>,
    /// 视频元数据映射：键为 `data-ff-id`（如 `v0`），供视频块降级取封面与原文链接。
    pub video_assets: &'a HashMap<String, PdfVideoAsset>,
}

/// 标题清洗：复用整库导出的文件名清洗规则，空标题回退「未命名剪藏」。
pub(crate) fn pdf_title_stem(title: &str) -> String {
    let fallback = crate::i18n::t("未命名剪藏");
    fullfold_core::library_export::sanitize_path_segment(title, fallback, 120)
}

/// 目标目录内首个不存在的 PDF 路径：`<标题>.pdf`、`<标题> (2).pdf`…
pub(crate) fn unique_pdf_path(dir: &Path, title: &str) -> PathBuf {
    let stem = pdf_title_stem(title);
    let first = dir.join(format!("{stem}.pdf"));
    if !first.exists() {
        return first;
    }
    for n in 2..=9999u32 {
        let candidate = dir.join(format!("{stem} ({n}).pdf"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem} (9999).pdf"))
}

/// 把已生成的临时 PDF 落到目标目录：按重名递增选择最终名，绝不覆盖已有文件。
pub(crate) fn publish_pdf_temp(temp: &Path, dir: &Path, title: &str) -> Result<PathBuf, String> {
    let bytes = std::fs::read(temp).map_err(|e| crate::i18n::tf("读取生成的 PDF 失败：{e}", &[("e", e.to_string())]))?;
    if bytes.len() < 5 || &bytes[..5] != b"%PDF-" {
        return Err(crate::i18n::t("生成的 PDF 文件无效").to_string());
    }
    let stem = pdf_title_stem(title);
    for n in 1..=9999u32 {
        let name = if n == 1 {
            format!("{stem}.pdf")
        } else {
            format!("{stem} ({n}).pdf")
        };
        let candidate = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                use std::io::Write;
                if let Err(e) = file.write_all(&bytes) {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(crate::i18n::tf("写入 PDF 失败：{e}", &[("e", e.to_string())]));
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(crate::i18n::tf("无法写入「下载」文件夹：{e}", &[("e", e.to_string())]));
            }
        }
    }
    Err(crate::i18n::t("无法生成不重名的 PDF 文件名").to_string())
}

/// 提取来源域名：用于页脚与文首页眉，不依赖任何网络请求。
pub(crate) fn source_domain(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rest = trimmed
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(trimmed);
    let host = rest.split(['/', '?', '#']).next()?.trim();
    if host.is_empty() {
        return None;
    }
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    let host = host.trim_start_matches("www.").trim();
    (!host.is_empty()).then(|| host.to_string())
}

mod css;
mod markdown;
pub(crate) mod palette;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod native_doc;
#[cfg(any(target_os = "macos", test))]
mod native_markdown;
#[cfg(any(target_os = "macos", test))]
mod native_inline_style;
#[cfg(any(target_os = "macos", test))]
mod native_raw_inline;
#[cfg(any(target_os = "macos", test))]
mod native_summary;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod native_types;
#[cfg(any(target_os = "macos", test))]
mod native_html;
#[cfg(any(target_os = "macos", test))]
mod native_html_parse;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod native_layout;
mod raw_html;
mod summary;

pub(crate) use css::{base64_encode, normalize_image_dest};
use css::{body_font_stack, css_string, esc, format_date, page_css, underline_hex};
use markdown::render_body;
use summary::render_highlights_summary;

/// 生成完整 A4 PDF 文档 HTML（自包含：本地图片已转 data URL）。
pub(crate) fn render_a4_html(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
) -> String {
    let domain = doc
        .source_url
        .and_then(source_domain)
        .unwrap_or_else(|| crate::i18n::t("本地剪藏").to_string());
    let body_font = body_font_stack(doc.font_preset, doc.font_family);
    let mut hl_classes = String::new();
    for color in HIGHLIGHT_COLORS {
        hl_classes.push_str(&format!(
            ".hl-{}, .hl-quote.hl-{} {{ text-decoration-color: {}; }}\n",
            color.key,
            color.key,
            underline_hex(color.light_line)
        ));
    }
    let css = page_css()
        .replace("__DOMAIN__", &css_string(&domain))
        .replace("__BODY_FONT__", &body_font)
        .replace("__HL_CLASSES__", &hl_classes);
    let body = render_body(
        doc.body_markdown,
        doc.title,
        images,
        doc.highlights,
        doc.include_highlights,
        doc.cover_key,
        doc.video_assets,
        doc.source_url.unwrap_or(""),
    );
    let summary = render_highlights_summary(doc, images);
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = doc.author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(esc(author));
    }
    if let Some(date) = doc.published_at.map(format_date).filter(|s| !s.is_empty()) {
        meta_parts.push(esc(&date));
    }
    let meta = if meta_parts.is_empty() {
        String::new()
    } else {
        format!("<div class=\"meta\">{}</div>", meta_parts.join("　　"))
    };
    let note = if doc.note.trim().is_empty() {
        String::new()
    } else {
        format!(
            "<div class=\"note-block\"><div class=\"note-label\">{}</div>{}</div>",
            esc(crate::i18n::t("备注")),
            esc(doc.note.trim()).replace('\n', "<br>")
        )
    };
    let title = if doc.title.trim().is_empty() {
        crate::i18n::t("未命名剪藏")
    } else {
        doc.title.trim()
    };
    let mut html = String::with_capacity(body.len() + css.len() + 4096);
    html.push_str("<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">");
    html.push_str(&format!("<title>{}</title>", esc(title)));
    html.push_str("<style>");
    html.push_str(&css);
    html.push_str("</style></head><body><article>");
    html.push_str(&format!("<div class=\"eyebrow\">{}</div>", esc(&domain)));
    html.push_str(&format!("<h1 class=\"doc-title\">{}</h1>", esc(title)));
    html.push_str(&meta);
    html.push_str(&note);
    html.push_str(&body);
    html.push_str("</article>");
    html.push_str(&summary);
    html.push_str(READY_SCRIPT);
    html.push_str("</body></html>");
    html
}

/// 等待全部图片加载/解码与字体就绪，然后通过 wry IPC 通知宿主开始打印。
const READY_SCRIPT: &str = r#"<script>
(async () => {
  try {
    const imgs = Array.from(document.images || []);
    await Promise.all(imgs.map((img) => {
      if (img.complete && img.naturalWidth) return Promise.resolve();
      return new Promise((resolve) => {
        img.addEventListener('load', resolve, { once: true });
        img.addEventListener('error', resolve, { once: true });
        setTimeout(resolve, 8000);
      });
    }));
    if (document.fonts && document.fonts.ready) { await document.fonts.ready; }
    await new Promise((resolve) => {
      let settled = false;
      const done = () => { if (!settled) { settled = true; resolve(); } };
      if (window.requestAnimationFrame) {
        requestAnimationFrame(() => requestAnimationFrame(done));
      }
      // 离屏/无窗口宿主可能暂停 rAF；图片与字体已就绪，超时也继续打印。
      setTimeout(done, 120);
    });
    window.__fullfoldPdfReady = 'pdf-ready';
  } catch (err) {
    window.__fullfoldPdfReady = 'pdf-error:' + String(err);
  }
})();
</script>"#;

#[cfg(test)]
#[path = "../../tests/unit/pdf_export_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/pdf_native_tests.rs"]
mod native_tests;
