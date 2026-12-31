//! 后台执行 A4 PDF 导出：读取文章正文 / 视频剪藏元数据与本地配图 → 生成自包含 HTML →
//! Windows 走 WebView2 PrintToPdf，macOS 走 CoreGraphics + CoreText 原生渲染（后台线程直接生成）。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use crate::api::{Item, ItemKind};
use crate::bg::{Msg, MsgSink, SharedBackend};
use crate::pdf_export::{PdfDocument, PdfImageAsset, PdfVideoAsset};
use crate::Highlight;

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

fn is_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| {
            matches!(
                e.as_str(),
                "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "svg"
            )
        })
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

fn load_image_asset(
    item_dir: &Path,
    key: &str,
    hint: Option<(u32, u32)>,
    budget: &mut Option<crate::platform::pdf::ImageBudget>,
    started: Instant,
) -> Result<Option<PdfImageAsset>, String> {
    let Some(rel) = safe_item_relative(key) else {
        return Ok(None);
    };
    let path = item_dir.join(&rel);
    if !path.is_file() {
        return Ok(None);
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    // 读取前只查 metadata 大小与预算，绝不先读入/编码超大图。
    let meta_len = if let Some(b) = budget.as_ref() {
        b.check_file(&path)?
    } else {
        std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
    };
    if meta_len == 0 {
        return Ok(None);
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    let Some(bytes) = std::fs::read(&path).ok() else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    if let Some(b) = budget.as_mut() {
        b.check_len(bytes.len() as u64)?;
        b.commit(bytes.len());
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
    crate::platform::pdf::check_pdf_elapsed(started)?;
    Ok(Some(PdfImageAsset {
        data_url,
        width,
        height,
    }))
}

fn attr_values(text: &str, attr: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(attr) {
        let at = from + rel;
        from = at + attr.len();
        if lower[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        let after = text[at + attr.len()..].trim_start();
        let Some(rest) = after.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let mut chars = rest.chars();
        let value = match chars.next() {
            Some(q @ ('"' | '\'')) => rest[q.len_utf8()..]
                .split(q)
                .next()
                .map(str::to_string),
            Some(_) => rest
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .map(str::to_string),
            None => None,
        };
        if let Some(value) = value {
            out.push(value);
        }
    }
    out
}

fn collect_images(
    item_dir: &Path,
    item: &Item,
    markdown: &str,
    started: Instant,
    budget: &mut Option<crate::platform::pdf::ImageBudget>,
) -> Result<HashMap<String, PdfImageAsset>, String> {
    let mut map = HashMap::new();
    let mut candidates: Vec<(String, Option<(u32, u32)>)> = Vec::new();
    for image in &item.inline_images {
        candidates.push((image.path.clone(), Some((image.width, image.height))));
    }
    if let Some(cover) = item.cover.as_deref() {
        candidates.push((cover.to_string(), None));
    }
    // 视频封面（单视频 poster / 条目封面 / 正文视频块 poster 属性）随文内嵌，供降级卡片使用。
    for video in item.effective_videos() {
        if let Some(poster) = video.poster.as_deref() {
            candidates.push((poster.to_string(), None));
        }
    }
    for value in attr_values(markdown, "poster")
        .into_iter()
        .chain(attr_values(markdown, "src"))
    {
        if let Some(normalized) = crate::pdf_export::normalize_image_dest(&value)
            && normalized.starts_with("files/")
        {
            candidates.push((normalized, None));
        }
    }
    for relative in ["files/inline", "files/videos"] {
        let dir = item_dir.join(relative);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            files.sort();
            for path in files {
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && is_image_name(name)
                {
                    candidates.push((format!("{relative}/{name}"), None));
                }
            }
        }
    }
    for (key, hint) in candidates {
        crate::platform::pdf::check_pdf_elapsed(started)?;
        let Some(normalized) = crate::pdf_export::normalize_image_dest(&key) else {
            continue;
        };
        if map.contains_key(&normalized) {
            continue;
        }
        if let Some(asset) = load_image_asset(item_dir, &normalized, hint, budget, started)? {
            if let Some(base) = normalized.rsplit('/').next() {
                map.entry(base.to_string()).or_insert_with(|| asset.clone());
            }
            map.insert(normalized, asset);
        }
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    Ok(map)
}

fn is_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '"' | '<' | '>' | '`' | '|' | '^' | '\\')
        })
}

fn load_thumbnail_asset(
    backend: &SharedBackend,
    id: &crate::api::ItemId,
    started: Instant,
    budget: &mut Option<crate::platform::pdf::ImageBudget>,
) -> Result<Option<PdfImageAsset>, String> {
    let Ok(path) = backend.thumbnail(id, 512) else {
        return Ok(None);
    };
    crate::platform::pdf::check_pdf_elapsed(started)?;
    // 缩略图缺失/元数据失败时降级为无封面，不让单个封面拖垮整篇导出；预算超限仍报错。
    let meta = match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => meta,
        _ => return Ok(None),
    };
    let meta_len = meta.len();
    if meta_len == 0 {
        return Ok(None);
    }
    if let Some(b) = budget.as_ref() {
        b.check_len(meta_len)?;
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    let Some(bytes) = std::fs::read(&path).ok() else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    if let Some(b) = budget.as_mut() {
        b.check_len(bytes.len() as u64)?;
        b.commit(bytes.len());
    }
    let (width, height) = image::image_dimensions(&path).ok().unwrap_or((1, 1));
    let mime = mime_for_ext(&path);
    let asset = PdfImageAsset {
        data_url: format!(
            "data:{mime};base64,{}",
            crate::pdf_export::base64_encode(&bytes)
        ),
        width,
        height,
    };
    crate::platform::pdf::check_pdf_elapsed(started)?;
    Ok(Some(asset))
}

fn collect_video_assets(
    backend: &SharedBackend,
    item: &Item,
    images: &mut HashMap<String, PdfImageAsset>,
    started: Instant,
    budget: &mut Option<crate::platform::pdf::ImageBudget>,
) -> Result<HashMap<String, PdfVideoAsset>, String> {
    let mut assets = HashMap::new();
    let mut thumb: Option<PdfImageAsset> = None;
    let mut thumb_key: Option<String> = None;
    for video in item.effective_videos() {
        crate::platform::pdf::check_pdf_elapsed(started)?;
        let link = [
            video.page_url.as_str(),
            video.media_url.as_deref().unwrap_or(""),
            item.source_url.as_deref().unwrap_or(""),
        ]
        .into_iter()
        .map(str::trim)
        .find(|s| is_http_url(s))
        .unwrap_or("")
        .to_string();
        let mut poster_key = video
            .poster
            .as_deref()
            .and_then(crate::pdf_export::normalize_image_dest)
            .filter(|key| images.contains_key(key));
        if poster_key.is_none() {
            poster_key = ["jpg", "jpeg", "png", "webp", "gif", "bmp", "svg"]
                .iter()
                .find_map(|ext| {
                    let key = format!("files/videos/{}.{}", video.id, ext);
                    images.contains_key(&key).then_some(key)
                });
        }
        if poster_key.is_none() {
            if thumb.is_none() {
                thumb = load_thumbnail_asset(backend, &item.id, started, budget)?;
            }
            if let Some(asset) = thumb.as_ref() {
                let key = thumb_key.get_or_insert_with(|| {
                    let key = format!("__video_poster__/{}", item.id);
                    images.insert(key.clone(), asset.clone());
                    key
                });
                poster_key = Some(key.clone());
            }
        }
        assets.insert(
            video.id.clone(),
            PdfVideoAsset {
                link,
                poster_key,
            },
        );
    }
    crate::platform::pdf::check_pdf_elapsed(started)?;
    Ok(assets)
}

fn video_item_markdown(item: &Item) -> String {
    let mut out = String::new();
    for video in item.effective_videos() {
        let id = video.id.trim();
        if !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            out.push_str("<video data-ff-id=\"");
            out.push_str(id);
            out.push_str("\"></video>\n\n");
        }
    }
    let note = item.note.trim();
    if !note.is_empty() {
        out.push_str(note);
        out.push('\n');
    }
    out
}

fn item_directory_for(backend: &SharedBackend, item: &Item) -> PathBuf {
    let library = fullfold_core::ai_ref::AiLibraryRef::new(backend.info().root, false);
    let computed = fullfold_core::ai_ref::item_dir_path(
        &library,
        item.added_at,
        &item.id,
        item.deleted_at.is_some(),
    );
    if computed.join("item.json").is_file() {
        return computed;
    }
    if let Ok(original) = backend.original_path(&item.id) {
        let mut cur = original.as_path();
        while let Some(dir) = cur.parent() {
            if dir.join("item.json").is_file() {
                return dir.to_path_buf();
            }
            cur = dir;
        }
    }
    computed
}

fn load_pdf_source(
    backend: &SharedBackend,
    item: &Item,
) -> Result<(String, PathBuf, Vec<Highlight>), String> {
    match item.kind {
        ItemKind::Article => {
            let article = backend.article(&item.id).map_err(|e| e.to_string())?;
            if article.quarantine.is_some() {
                return Err(format!(
                    "{}。{}",
                    crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_TITLE),
                    crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_BODY)
                ));
            }
            let item_dir = article
                .markdown_path
                .parent()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
                .ok_or_else(|| crate::i18n::t("无法定位条目目录").to_string())?;
            let markdown = backend.article_markdown(&item.id).map_err(|e| e.to_string())?;
            Ok((markdown, item_dir, item.highlights.clone()))
        }
        ItemKind::Video => {
            // 视频剪藏没有正文文件：用原位视频块 + 备注组装正文，走同一套降级卡片排版。
            let markdown = video_item_markdown(item);
            let item_dir = item_directory_for(backend, item);
            Ok((markdown, item_dir, item.highlights.clone()))
        }
        _ => Err(crate::i18n::t("PDF 仅支持文章与视频剪藏").to_string()),
    }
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
    let started = Instant::now();
    let id = id.to_string();
    let item = backend.item(&id).map_err(|e| e.to_string())?;
    crate::platform::pdf::check_pdf_elapsed(started)?;
    let (markdown, item_dir, highlights) = load_pdf_source(backend, &item)?;
    crate::platform::pdf::check_pdf_elapsed(started)?;
    let mut image_budget = if cfg!(target_os = "macos") {
        Some(crate::platform::pdf::ImageBudget::new(
            crate::platform::pdf::PDF_IMAGE_PREBUDGET_BYTES,
            crate::platform::pdf::PDF_SINGLE_IMAGE_MAX_BYTES,
        ))
    } else {
        None
    };
    let mut images = collect_images(&item_dir, &item, &markdown, started, &mut image_budget)?;
    let video_assets =
        collect_video_assets(backend, &item, &mut images, started, &mut image_budget)?;
    crate::platform::pdf::check_pdf_elapsed(started)?;
    let is_video = item.kind == ItemKind::Video;
    let title = title_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| item.title.trim());
    let title = if title.is_empty() {
        crate::i18n::t("未命名剪藏")
    } else {
        title
    };
    let cover_key = if is_video {
        None
    } else {
        item.cover
            .as_deref()
            .and_then(crate::pdf_export::normalize_image_dest)
    };
    let note = if is_video { "" } else { item.note.as_str() };
    let document = PdfDocument {
        title,
        author: item.author.as_deref(),
        published_at: item.published_at.as_deref(),
        source_url: item.source_url.as_deref(),
        body_markdown: &markdown,
        note,
        highlights: &highlights,
        include_highlights,
        font_family,
        font_preset,
        cover_key: cover_key.as_deref(),
        video_assets: &video_assets,
    };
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
    crate::platform::pdf::check_pdf_elapsed(started)?;
    #[cfg(target_os = "macos")]
    let render_result = crate::platform::pdf::render_document_to_pdf(
        &document, &images, &temp, started,
    );
    #[cfg(not(target_os = "macos"))]
    let render_result = {
        let html = match crate::platform::pdf::check_pdf_elapsed(started) {
            Ok(()) => crate::pdf_export::render_a4_html(&document, &images),
            Err(err) => {
                let _ = std::fs::remove_file(&temp);
                return Err(err);
            }
        };
        let result = crate::platform::pdf::print_html_to_pdf(&html, &temp);
        if result.is_ok() {
            if let Err(err) = crate::platform::pdf::check_pdf_elapsed(started) {
                let _ = std::fs::remove_file(&temp);
                return Err(err);
            }
        }
        result
    };
    if let Err(err) = render_result {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    if let Err(err) = crate::platform::pdf::check_pdf_elapsed(started) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::pdf::ImageBudget;

    #[test]
    fn oversized_image_is_rejected_by_metadata_before_read_or_encode() {
        let base = std::env::temp_dir().join(format!(
            "fullfold-pdf-budget-dir-{}",
            std::process::id()
        ));
        let dir = base.join("files").join("inline");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("huge.jpg");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(1025).unwrap();
        drop(file);
        let mut budget = Some(ImageBudget::new(2048, 1024));
        let err = load_image_asset(
            &base,
            "files/inline/huge.jpg",
            None,
            &mut budget,
            Instant::now(),
        )
        .unwrap_err();
        assert!(err.contains("单张图片"), "err={err}");
        assert_eq!(budget.unwrap().used, 0);
        let _ = std::fs::remove_dir_all(&base);
    }
}
