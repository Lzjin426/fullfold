//! 后台执行 A4 PDF 导出：读取文章正文与本地配图 → 生成自包含 HTML →
//! Windows 走 WebView2 PrintToPdf，macOS 走 WKWebView NSPrintOperation。

use std::path::{Component, Path, PathBuf};

use crate::{Highlight, ItemKind};

use crate::bg::{Msg, MsgSink, SharedBackend};
use crate::pdf_export::{PdfDocument, PdfImageAsset};

fn mime_for_ext(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        _ => "image/png",
    }
}

fn safe_item_relative(raw: &str) -> Option<String> {
    let normalized = crate::pdf_export::normalize_image_dest(raw)?;
    let path = Path::new(&normalized);
    if path.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) | Component::CurDir
        )
    }) {
        return None;
    }
    if !normalized.starts_with("files/") {
        return None;
    }
    Some(normalized)
}

fn load_image_asset(item_dir: &Path, key: &str, hint: Option<(u32, u32)>) -> Option<PdfImageAsset> {
    let rel = safe_item_relative(key)?;
    let path = item_dir.join(&rel);
    if !path.is_file() {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let (width, height) = hint
        .filter(|(w, h)| *w > 0 && *h > 0)
        .or_else(|| image::image_dimensions(&path).ok())
        .unwrap_or((1, 1));
    let mime = mime_for_ext(&path);
    let data_url = format!(
        "data:{mime};base64,{}",
        crate::pdf_export::base64_encode(&bytes)
    );
    Some(PdfImageAsset {
        data_url,
        width,
        height,
    })
}

fn collect_images(
    item_dir: &Path,
    item: &crate::api::Item,
) -> std::collections::HashMap<String, PdfImageAsset> {
    let mut map = std::collections::HashMap::new();
    let mut candidates: Vec<(String, Option<(u32, u32)>)> = Vec::new();
    for image in &item.inline_images {
        candidates.push((
            image.path.clone(),
            Some((image.width, image.height)),
        ));
    }
    if let Some(cover) = item.cover.as_deref() {
        candidates.push((cover.to_string(), None));
    }
    let inline_dir = item_dir.join("files").join("inline");
    if let Ok(entries) = std::fs::read_dir(&inline_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                candidates.push((format!("files/inline/{name}"), None));
            }
        }
    }
    for (key, hint) in candidates {
        let Some(normalized) = crate::pdf_export::normalize_image_dest(&key) else {
            continue;
        };
        if map.contains_key(&normalized) {
            continue;
        }
        if let Some(asset) = load_image_asset(item_dir, &normalized, hint) {
            if let Some(base) = normalized.rsplit('/').next() {
                map.entry(base.to_string()).or_insert_with(|| asset.clone());
            }
            map.insert(normalized, asset);
        }
    }
    map
}

fn load_article_document(
    backend: &SharedBackend,
    item: &crate::api::Item,
) -> Result<(String, PathBuf, Vec<Highlight>), String> {
    if item.kind != ItemKind::Article {
        return Err(crate::i18n::t("PDF 仅支持文章剪藏").to_string());
    }
    let article = backend.article(&item.id).map_err(|e| e.to_string())?;
    let item_dir = article
        .markdown_path
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .ok_or_else(|| crate::i18n::t("无法定位条目目录").to_string())?;
    let markdown = std::fs::read_to_string(&article.markdown_path)
        .map_err(|e| crate::i18n::tf("读取正文失败：{e}", &[("e", e.to_string())]))?;
    Ok((markdown, item_dir, item.highlights.clone()))
}

fn export_one_pdf(
    backend: &SharedBackend,
    id: &str,
    include_highlights: bool,
    title_override: Option<&str>,
    font_family: Option<&str>,
    font_preset: &str,
    downloads: &Path,
) -> Result<PathBuf, String> {
    let id = id.to_string();
    let item = backend.item(&id).map_err(|e| e.to_string())?;
    let (markdown, item_dir, highlights) = load_article_document(backend, &item)?;
    let images = collect_images(&item_dir, &item);
    let title = title_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| item.title.trim());
    let title = if title.is_empty() {
        crate::i18n::t("未命名剪藏")
    } else {
        title
    };
    let cover_key = item
        .cover
        .as_deref()
        .and_then(crate::pdf_export::normalize_image_dest);
    let document = PdfDocument {
        title,
        author: item.author.as_deref(),
        published_at: item.published_at.as_deref(),
        source_url: item.source_url.as_deref(),
        body_markdown: &markdown,
        note: &item.note,
        highlights: &highlights,
        include_highlights,
        font_family,
        font_preset,
        cover_key: cover_key.as_deref(),
    };
    let html = crate::pdf_export::render_a4_html(&document, &images);
    std::fs::create_dir_all(downloads)
        .map_err(|e| crate::i18n::tf("无法创建「下载」文件夹：{e}", &[("e", e.to_string())]))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = downloads.join(format!(
        ".fullfold-pdf-{}-{stamp}.pdf",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&temp);
    if let Err(err) = crate::platform::pdf::print_html_to_pdf(&html, &temp) {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    let published = crate::pdf_export::publish_pdf_temp(&temp, downloads, title);
    let _ = std::fs::remove_file(&temp);
    published
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_job(backend: Option<&SharedBackend>, tx: &MsgSink, job: crate::bg::Job) {
    let crate::bg::Job::PdfExport {
        ids,
        include_highlights,
        title_override,
        font_family,
        font_preset,
    } = job
    else {
        return;
    };
    let Some(backend) = backend.cloned() else {
        let _ = tx.send(Msg::PdfExportDone(Err(
            crate::i18n::t("尚未打开图库").to_string(),
        )));
        return;
    };
    let tx = tx.clone();
    let _ = std::thread::Builder::new()
        .name("fullfold-pdf-export".into())
        .spawn(move || {
            let result = run_export(
                &backend,
                ids,
                include_highlights,
                title_override,
                font_family,
                &font_preset,
            );
            let _ = tx.send(Msg::PdfExportDone(result));
        });
}

pub(crate) fn run_export(
    backend: &SharedBackend,
    ids: Vec<String>,
    include_highlights: bool,
    title_override: Option<String>,
    font_family: Option<String>,
    font_preset: &str,
) -> Result<Vec<PathBuf>, String> {
    if ids.is_empty() {
        return Err(crate::i18n::t("没有可导出的条目").to_string());
    }
    let downloads = crate::platform::caps::downloads_dir()
        .ok_or_else(|| crate::i18n::t("无法定位系统「下载」文件夹").to_string())?;
    let single = ids.len() == 1;
    let mut paths = Vec::new();
    for id in ids {
        let result = export_one_pdf(
            backend,
            &id,
            include_highlights,
            if single { title_override.as_deref() } else { None },
            font_family.as_deref(),
            font_preset,
            &downloads,
        );
        match result {
            Ok(path) => paths.push(path),
            Err(e) => {
                let title = backend
                    .item(&id)
                    .map(|item| item.title)
                    .unwrap_or_else(|_| id.clone());
                return Err(crate::i18n::tf(
                    "导出《{title}》失败：{e}",
                    &[("title", title), ("e", e)],
                ));
            }
        }
    }
    Ok(paths)
}
