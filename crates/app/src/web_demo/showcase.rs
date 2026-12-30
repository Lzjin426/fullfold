//! 网页试玩的外置精选演示库：运行时按需加载 `demo-assets/showcase/manifest.json`。
//!
//! 构建脚本把本机 Fullfold 演示库（63 图 + 精选剪藏）转成 WebP 与清单，放在
//! `website/demo/demo-assets/showcase/`；wasm 二进制本身不内嵌任何图片。
//! 清单缺失或标记为 `builtin` 时（普通开发机 / CI 没有外置素材），
//! `DemoBackend::new` 回退到 `web_demo.rs` 内置的 24 图精简样本，
//! 首屏与门禁都不受影响。
//!
//! 清单只描述「条目 + 文件夹 + 正文 + 批注」，图片以同源 URL 异步加载；
//! 正文里的相对图片目标会在装载时补成页面绝对 URL，批注偏移随正文重排重算。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use super::*;
use crate::i18n::Lang;

thread_local! {
    /// 页面启动时 fetch 到的演示清单；`DemoBackend::new` 取走一次后清空。
    static MANIFEST: RefCell<Option<Arc<Manifest>>> = const { RefCell::new(None) };
}

pub(crate) struct Manifest {
    folders: Vec<MFolder>,
    items: Vec<MItem>,
}

struct MFolder {
    id: String,
    name: String,
    name_en: Option<String>,
    parent: Option<String>,
    scope: ScopeFilter,
}

struct MItem {
    id: String,
    kind: ItemKind,
    title: String,
    title_en: Option<String>,
    note: String,
    note_en: Option<String>,
    tags: Vec<String>,
    tags_en: Vec<String>,
    folders: Vec<String>,
    favorite: bool,
    status: ItemStatus,
    added_at: i64,
    original_filename: String,
    ext: String,
    bytes: u64,
    width: u32,
    height: u32,
    sha256: String,
    palette: Vec<String>,
    source_url: Option<String>,
    source_url_en: Option<String>,
    author: Option<String>,
    author_en: Option<String>,
    published_at: Option<String>,
    excerpt: Option<String>,
    excerpt_en: Option<String>,
    reading_min: u32,
    duration_ms: u64,
    read: bool,
    read_progress: f32,
    cover: Option<String>,
    inline_images: Vec<InlineImage>,
    asset: Option<String>,
    thumb: Option<String>,
    snapshot: Option<String>,
    markdown: Option<String>,
    markdown_en: Option<String>,
    highlights: Vec<Highlight>,
    highlights_en: Option<Vec<Highlight>>,
}

/// 解析并暂存清单；启动流程在网络层拿到字节后调用。
pub(crate) fn install(bytes: &[u8]) -> std::result::Result<(), String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("演示清单不是有效 JSON：{e}"))?;
    // 无外置素材库的构建会输出 `{"mode":"builtin"}` 标记：走内置样本，
    // 既不报错也不在浏览器网络面板留下 404。
    if value.get("mode").and_then(Value::as_str) == Some("builtin") {
        MANIFEST.with(|slot| *slot.borrow_mut() = None);
        return Ok(());
    }
    let manifest = parse_manifest(&value)?;
    MANIFEST.with(|slot| *slot.borrow_mut() = Some(Arc::new(manifest)));
    Ok(())
}

/// 取走清单；没有外置清单时返回 `None`，调用方走内置样本。
pub(super) fn take() -> Option<Arc<Manifest>> {
    MANIFEST.with(|slot| slot.borrow_mut().take())
}

fn parse_manifest(value: &Value) -> std::result::Result<Manifest, String> {
    let version = value.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version != 1 {
        return Err(format!("不支持的演示清单版本：{version}"));
    }
    let folders = value
        .get("folders")
        .and_then(Value::as_array)
        .ok_or("演示清单缺少 folders")?
        .iter()
        .filter_map(parse_folder)
        .collect::<Vec<_>>();
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or("演示清单缺少 items")?
        .iter()
        .filter_map(parse_item)
        .collect::<Vec<_>>();
    if items.is_empty() {
        return Err("演示清单没有任何条目".to_string());
    }
    Ok(Manifest { folders, items })
}

fn parse_folder(value: &Value) -> Option<MFolder> {
    let id = text(value, "id");
    if id.is_empty() {
        return None;
    }
    Some(MFolder {
        id,
        name: text(value, "name"),
        name_en: opt_text(value, "name_en"),
        parent: opt_text(value, "parent"),
        scope: if text(value, "scope") == "clips" {
            ScopeFilter::Clips
        } else {
            ScopeFilter::Gallery
        },
    })
}

fn parse_item(value: &Value) -> Option<MItem> {
    let id = text(value, "id");
    if id.is_empty() {
        return None;
    }
    Some(MItem {
        id,
        kind: match text(value, "kind").as_str() {
            "article" => ItemKind::Article,
            "video" => ItemKind::Video,
            _ => ItemKind::Image,
        },
        title: text(value, "title"),
        title_en: opt_text(value, "title_en"),
        note: text(value, "note"),
        note_en: opt_text(value, "note_en"),
        tags: texts(value, "tags"),
        tags_en: texts(value, "tags_en"),
        folders: texts(value, "folders"),
        favorite: boolean(value, "favorite"),
        status: match text(value, "status").as_str() {
            "inbox" => ItemStatus::Inbox,
            "archived" => ItemStatus::Archived,
            _ => ItemStatus::Filed,
        },
        added_at: integer(value, "added_at"),
        original_filename: text(value, "original_filename"),
        ext: text(value, "ext"),
        bytes: unsigned(value, "bytes"),
        width: unsigned(value, "width").min(u64::from(u32::MAX)) as u32,
        height: unsigned(value, "height").min(u64::from(u32::MAX)) as u32,
        sha256: text(value, "sha256"),
        palette: texts(value, "palette"),
        source_url: opt_text(value, "source_url"),
        source_url_en: opt_text(value, "source_url_en"),
        author: opt_text(value, "author"),
        author_en: opt_text(value, "author_en"),
        published_at: opt_text(value, "published_at"),
        excerpt: opt_text(value, "excerpt"),
        excerpt_en: opt_text(value, "excerpt_en"),
        reading_min: unsigned(value, "reading_min").min(u64::from(u32::MAX)) as u32,
        duration_ms: unsigned(value, "duration_ms"),
        read: boolean(value, "read"),
        read_progress: value
            .get("read_progress")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
        cover: opt_text(value, "cover"),
        inline_images: parse_inline_images(value),
        asset: opt_text(value, "asset"),
        thumb: opt_text(value, "thumb"),
        snapshot: opt_text(value, "snapshot"),
        markdown: opt_text(value, "markdown"),
        markdown_en: opt_text(value, "markdown_en"),
        highlights: parse_highlights(value),
        highlights_en: value
            .get("highlights_en")
            .and_then(Value::as_array)
            .map(|_| parse_highlights_from(value, "highlights_en")),
    })
}

fn parse_inline_images(value: &Value) -> Vec<InlineImage> {
    value
        .get("inline_images")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|entry| serde_json::from_value::<InlineImage>(entry.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_highlights(value: &Value) -> Vec<Highlight> {
    parse_highlights_from(value, "highlights")
}

fn parse_highlights_from(value: &Value, key: &str) -> Vec<Highlight> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|entry| serde_json::from_value::<Highlight>(entry.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn opt_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn texts(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn boolean(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn integer(value: &Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .or_else(|| {
            value
                .get(key)
                .and_then(Value::as_f64)
                .map(|v| v as i64)
        })
        .unwrap_or(0)
}

fn unsigned(value: &Value, key: &str) -> u64 {
    value
        .get(key)
        .and_then(Value::as_u64)
        .or_else(|| value.get(key).and_then(Value::as_f64).map(|v| v.max(0.0) as u64))
        .unwrap_or(0)
}

/// 正文与内联图片路径补成同源绝对 URL：GPUI 的图片源只把绝对 URL 当远程资源，
/// 相对路径会被当作内嵌资源而加载失败。
fn qualify(markdown: &str, base: &str) -> String {
    markdown
        .replace("](demo-assets/", &format!("]({base}demo-assets/"))
        .replace("](<demo-assets/", &format!("](<{base}demo-assets/"))
        .replace("src=\"demo-assets/", &format!("src=\"{base}demo-assets/"))
        .replace("src='demo-assets/", &format!("src='{base}demo-assets/"))
}

fn qualify_path(path: &str, base: &str) -> String {
    if path.starts_with("demo-assets/") {
        format!("{base}{path}")
    } else {
        path.to_string()
    }
}

/// 正文补全 URL 后长度会变，批注偏移按引文重新定位。
fn relocate_highlights(markdown: &str, highlights: &[Highlight]) -> Vec<Highlight> {
    highlights
        .iter()
        .map(|highlight| {
            let mut next = highlight.clone();
            if !highlight.quote.is_empty() {
                let nearest = markdown
                    .match_indices(&highlight.quote)
                    .map(|(offset, _)| offset)
                    .min_by_key(|offset| offset.abs_diff(highlight.start));
                if let Some(start) = nearest {
                    next.start = start;
                    next.end = start + highlight.quote.len();
                }
            }
            next
        })
        .collect()
}

/// 用清单按指定语言组装演示库数据。`base` 是页面目录绝对 URL（以 `/` 结尾）。
pub(super) fn build_data(
    manifest: &Manifest,
    base: &str,
    now: i64,
    lang: Lang,
) -> DemoData {
    let mut markdown = HashMap::new();
    let mut asset_files = HashMap::new();
    let mut thumb_files = HashMap::new();
    let mut snapshots = HashMap::new();
    let mut items = Vec::with_capacity(manifest.items.len());
    let english = lang == Lang::En;
    let pick_text = |zh: &str, en: &Option<String>| -> String {
        if english {
            en.clone().unwrap_or_else(|| zh.to_string())
        } else {
            zh.to_string()
        }
    };
    for (index, seed) in manifest.items.iter().enumerate() {
        let raw_markdown = if english {
            seed.markdown_en.as_deref().or(seed.markdown.as_deref())
        } else {
            seed.markdown.as_deref()
        };
        let body = raw_markdown.map(|md| qualify(md, base));
        let raw_highlights = if english {
            seed.highlights_en.as_ref().unwrap_or(&seed.highlights)
        } else {
            &seed.highlights
        };
        let highlights = match &body {
            Some(md) => relocate_highlights(md, raw_highlights),
            None => raw_highlights.clone(),
        };
        if let Some(md) = &body {
            markdown.insert(seed.id.clone(), md.clone());
        }
        if let Some(asset) = &seed.asset {
            asset_files.insert(seed.id.clone(), PathBuf::from(asset));
        }
        if let Some(thumb) = &seed.thumb {
            thumb_files.insert(seed.id.clone(), PathBuf::from(thumb));
        }
        if let Some(snapshot) = &seed.snapshot {
            snapshots.insert(seed.id.clone(), PathBuf::from(snapshot));
        }
        let inline_images = seed
            .inline_images
            .iter()
            .map(|image| InlineImage {
                path: qualify_path(&image.path, base),
                width: image.width,
                height: image.height,
            })
            .collect();
        let added_at = if seed.added_at > 0 {
            seed.added_at
        } else {
            now - (index as i64 + 1) * 60_000
        };
        let tags = if english && !seed.tags_en.is_empty() {
            &seed.tags_en
        } else {
            &seed.tags
        };
        items.push(Item {
            id: seed.id.clone(),
            title: pick_text(&seed.title, &seed.title_en),
            note: pick_text(&seed.note, &seed.note_en),
            tags: tags
                .iter()
                .map(|tag| tag.to_lowercase())
                .collect::<Vec<_>>(),
            folders: seed.folders.clone(),
            favorite: seed.favorite,
            kind: seed.kind,
            status: seed.status,
            added_at,
            original_filename: seed.original_filename.clone(),
            ext: seed.ext.to_lowercase(),
            bytes: seed.bytes,
            width: seed.width,
            height: seed.height,
            sha256: seed.sha256.clone(),
            palette: seed.palette.clone(),
            source_path: Some(
                super::pick(lang, "演示素材库", "Demo showcase library").to_string(),
            ),
            source_url: if english {
                seed.source_url_en.clone().or_else(|| seed.source_url.clone())
            } else {
                seed.source_url.clone()
            },
            source_open_url: None,
            author: if english {
                seed.author_en.clone().or_else(|| seed.author.clone())
            } else {
                seed.author.clone()
            },
            published_at: seed.published_at.clone(),
            excerpt: Some(pick_text(
                seed.excerpt.as_deref().unwrap_or(""),
                &seed.excerpt_en,
            ))
            .filter(|value| !value.is_empty()),
            reading_min: seed.reading_min,
            duration_ms: seed.duration_ms,
            expected_bytes: None,
            platform: None,
            video_file: None,
            videos: Vec::new(),
            cover: seed.cover.clone(),
            inline_images,
            image_widths: Default::default(),
            site_icon: None,
            author_avatar: None,
            render: None,
            read: seed.read,
            read_progress: seed.read_progress.clamp(0.0, 1.0),
            highlights,
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: true,
            deleted_at: None,
            quiet_doc: None,
            rating: 0,
            sources: Vec::new(),
            template: None,
            is_live_photo: false,
            live_photo_video: None,
            chat: None,
        });
    }
    let folders = manifest
        .folders
        .iter()
        .map(|seed| DemoFolder {
            folder: Folder {
                id: seed.id.clone(),
                name: pick_text(&seed.name, &seed.name_en),
                parent: seed.parent.clone(),
                color: None,
                icon: None,
                item_count: 0,
            },
            scope: seed.scope,
        })
        .collect();
    DemoData {
        items,
        folders,
        markdown,
        extra_tags: [Vec::new(), Vec::new()],
        tag_styles: Default::default(),
        next_folder: 10_000,
        asset_files,
        thumb_files,
        snapshots,
        lang,
    }
}

/// 同源演示素材 URL 判定：正文插图经页面基址改写为 `demo-assets/...` 完整 URL。
pub(crate) fn is_demo_asset_url(url: &str) -> bool {
    super::PAGE_BASE.with(|b| {
        b.borrow()
            .as_deref()
            .is_some_and(|base| url.starts_with(&format!("{base}{}", super::PREFIX)))
    })
}
