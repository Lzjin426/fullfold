//! 所有子命令的实现。所有读写都走 `fullfold-core` 的公开接口。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Counts, Filter, Folder,
    Fullfold, ImportSource, ItemKind, ItemStatus, Page, Patch, ScopeFilter, Sort,
};
use serde_json::{json, Value};

use crate::args::Rest;
use crate::errors::{CliError, Result};
use crate::output;
use crate::settings;

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 500;
const DEFAULT_MAX_CHARS: usize = 20_000;

pub fn run(command: &str, args: Vec<String>, backend: &Fullfold, json: bool) -> Result<()> {
    let rest = Rest::new(args);
    match command {
        "status" => status(backend, json, rest),
        "list" => list(backend, json, rest, false),
        "search" => list(backend, json, rest, true),
        "read" => read(backend, json, rest),
        "import" => import(backend, json, rest),
        "tag" => tag(backend, json, rest),
        "folder" => folder(backend, json, rest),
        "archive" => set_status(backend, json, rest, ItemStatus::Archived, "archive"),
        "unarchive" => set_status(backend, json, rest, ItemStatus::Filed, "unarchive"),
        "file" => file(backend, json, rest),
        "note" => note(backend, json, rest),
        "export-quiet" => export_quiet(backend, json, rest),
        "video-intake" => crate::video_commands::video_intake(backend, json, rest),
        "video-download" => crate::video_commands::video_download(backend, json, rest),
        "video-engines" => crate::video_commands::video_engines(json, rest),
        other => Err(CliError::Usage(format!(
            "未知命令：{other}（运行 fullfold-cli --help 查看命令）"
        ))),
    }
}

// ---------------------------------------------------------------- status

fn status(backend: &Fullfold, json: bool, rest: Rest) -> Result<()> {
    rest.finish("status")?;
    let info = backend.info();
    let all = backend.counts()?;
    let clips = backend.counts_for(Some(ScopeFilter::Clips))?;
    let gallery = backend.counts_for(Some(ScopeFilter::Gallery))?;
    let folders = backend.folders()?;
    let tags = backend.tags()?;

    if json {
        let payload = json!({
            "ok": true,
            "library": {
                "path": info.root.display().to_string(),
                "name": info.name,
                "id": info.id,
            },
            "counts": counts_json(&all),
            "spaces": {
                "clips": counts_json(&clips),
                "gallery": counts_json(&gallery),
            },
            "folders": folders.iter().map(|folder| folder_json(&folders, folder)).collect::<Vec<_>>(),
            "tags": tags.iter().map(|tag| json!({"name": tag.name, "count": tag.count})).collect::<Vec<_>>(),
        });
        return output::print_json(&payload);
    }

    println!("图库：{}（{}）", info.name, info.root.display());
    println!(
        "条目：共 {} · 未归档 {} · 收件箱 {} · 归档 {} · 回收站 {}",
        all.all + all.archived + all.trashed,
        all.all,
        all.inbox,
        all.archived,
        all.trashed
    );
    println!(
        "  网页剪藏：共 {} · 收件箱 {} · 归档 {} · 回收站 {}",
        clips.all + clips.archived + clips.trashed,
        clips.inbox,
        clips.archived,
        clips.trashed
    );
    println!(
        "  图片：共 {} · 收件箱 {} · 归档 {} · 回收站 {}",
        gallery.all + gallery.archived + gallery.trashed,
        gallery.inbox,
        gallery.archived,
        gallery.trashed
    );
    println!(
        "收藏 {} · 未读 {} · 含高亮 {}",
        all.favorite, all.unread, all.highlighted
    );
    println!("文件夹（{}）：", folders.len());
    for folder in &folders {
        println!(
            "  - {} ({}, {} 条)",
            folder_path(&folders, &folder.id),
            folder.id,
            folder.item_count
        );
    }
    if tags.is_empty() {
        println!("标签：无");
    } else {
        let line = tags
            .iter()
            .map(|tag| format!("{}({})", tag.name, tag.count))
            .collect::<Vec<_>>()
            .join("  ");
        println!("标签（{}）：{}", tags.len(), line);
    }
    Ok(())
}

fn counts_json(counts: &Counts) -> Value {
    json!({
        "total": counts.all + counts.archived + counts.trashed,
        "active": counts.all,
        "inbox": counts.inbox,
        "archived": counts.archived,
        "trashed": counts.trashed,
        "favorite": counts.favorite,
        "uncategorized": counts.uncategorized,
        "untagged": counts.untagged,
        "unread": counts.unread,
        "highlighted": counts.highlighted,
    })
}

fn folder_json(folders: &[Folder], folder: &Folder) -> Value {
    json!({
        "id": folder.id,
        "name": folder.name,
        "parent": folder.parent,
        "path": folder_path(folders, &folder.id),
        "color": folder.color,
        "item_count": folder.item_count,
    })
}

fn folder_path(folders: &[Folder], id: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cursor = Some(id.to_string());
    let mut guard = 0;
    while let Some(current) = cursor {
        guard += 1;
        if guard > 32 {
            break;
        }
        let Some(folder) = folders.iter().find(|folder| folder.id == current) else {
            break;
        };
        parts.push(folder.name.clone());
        cursor = folder.parent.clone();
    }
    parts.reverse();
    parts.join(" / ")
}

// ---------------------------------------------------------------- list / search

#[derive(Default)]
struct ListOptions {
    space: Option<ScopeFilter>,
    status: Option<StatusSelect>,
    folders: Vec<String>,
    folder_ids: Vec<String>,
    tags: Vec<String>,
    colors: Vec<String>,
    favorite: bool,
    unread: bool,
    sort: Option<Sort>,
    limit: Option<usize>,
    offset: Option<usize>,
}

enum StatusSelect {
    Inbox,
    Filed,
    Archived,
    Trashed,
}

fn list(backend: &Fullfold, json: bool, mut rest: Rest, is_search: bool) -> Result<()> {
    let mut options = ListOptions::default();
    let mut keywords: Vec<String> = Vec::new();

    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--space" => {
                let value = rest.value("--space")?;
                options.space = parse_space(&value)?;
            }
            "--status" => {
                let value = rest.value("--status")?;
                options.status = Some(parse_status(&value, is_search)?);
            }
            "--folder" => options.folders.push(rest.value("--folder")?),
            "--folder-id" => options.folder_ids.push(rest.value("--folder-id")?),
            "--tag" => options.tags.push(rest.value("--tag")?),
            "--color" => options.colors.push(rest.value("--color")?),
            "--favorite" => options.favorite = true,
            "--unread" => options.unread = true,
            "--sort" => {
                let value = rest.value("--sort")?;
                options.sort = Some(parse_sort(&value)?);
            }
            "--limit" => {
                let value = rest.value("--limit")?;
                options.limit = Some(crate::args::parse_usize("--limit", &value)?);
            }
            "--offset" => {
                let value = rest.value("--offset")?;
                options.offset = Some(crate::args::parse_usize("--offset", &value)?);
            }
            "--" => {
                keywords.extend(rest.rest());
                break;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!(
                    "未知选项：{flag}（运行 fullfold-cli list --help 查看用法）"
                )));
            }
            word => keywords.push(word.to_string()),
        }
    }

    if is_search && keywords.is_empty() {
        return Err(CliError::Usage(
            "search 需要一个关键词：fullfold-cli search <关键词…>".to_string(),
        ));
    }

    let limit = options.limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 || limit > MAX_LIMIT {
        return Err(CliError::Usage(format!(
            "--limit 需在 1–{MAX_LIMIT} 之间，收到：{limit}"
        )));
    }
    let offset = options.offset.unwrap_or(0);
    let sort = options.sort.unwrap_or(Sort::AddedDesc);

    let all_folders = backend.folders()?;
    let mut filter = Filter {
        text: keywords.join(" "),
        favorite: options.favorite,
        unread: options.unread,
        tags: options.tags,
        colors: options.colors,
        scope: options.space,
        ..Filter::default()
    };
    for spec in &options.folders {
        filter.folders.push(resolve_folder(backend, &all_folders, spec)?);
    }
    for id in &options.folder_ids {
        if !all_folders.iter().any(|folder| folder.id == *id) {
            return Err(CliError::NotFound(format!(
                "找不到文件夹：{id}（用 fullfold-cli folder list 查看）"
            )));
        }
        filter.folders.push(id.clone());
    }

    let page = match options.status {
        // 默认视图：未归档（收件箱 + 已整理），与桌面程序的「全部」一致。
        None => backend.query(&filter, sort, offset, limit)?,
        Some(StatusSelect::Inbox) => {
            filter.inbox = true;
            backend.query(&filter, sort, offset, limit)?
        }
        Some(StatusSelect::Archived) => {
            filter.archived = true;
            backend.query(&filter, sort, offset, limit)?
        }
        Some(StatusSelect::Trashed) => {
            filter.trashed = true;
            backend.query(&filter, sort, offset, limit)?
        }
        Some(StatusSelect::Filed) => query_filed(backend, &filter, sort, offset, limit)?,
    };

    if json {
        let payload = json!({
            "ok": true,
            "total": page.total,
            "offset": offset,
            "limit": limit,
            "count": page.items.len(),
            "items": page.items.iter().map(summary_json).collect::<Vec<_>>(),
        });
        return output::print_json(&payload);
    }

    if page.items.is_empty() {
        println!("没有符合条件的条目（共 0 条）。");
        return Ok(());
    }
    println!(
        "共 {} 条，显示第 {}–{} 条：",
        page.total,
        offset + 1,
        offset + page.items.len()
    );
    for item in &page.items {
        let mut facts: Vec<String> = vec![
            output::kind_label(item.kind).to_string(),
            output::date(item.added_at),
        ];
        if item.favorite {
            facts.push("收藏".to_string());
        }
        if !item.read && item.kind == ItemKind::Article {
            facts.push("未读".to_string());
        }
        if item.highlight_count > 0 {
            facts.push(format!("{} 条高亮", item.highlight_count));
        }
        if !item.tags.is_empty() {
            facts.push(format!("标签：{}", item.tags.join(", ")));
        }
        if let Some(url) = &item.source_url {
            facts.push(url.clone());
        }
        println!("- {}  {}", item.id, item.title);
        println!("  {}", facts.join(" · "));
    }
    if offset + page.items.len() < page.total {
        println!(
            "还有 {} 条：加 --offset {}",
            page.total - offset - page.items.len(),
            offset + page.items.len()
        );
    }
    Ok(())
}

/// `filed` 严格模式：默认视图（收件箱 + 已整理）里排除收件箱条目。
/// 先在索引层取出同条件下的收件箱 ID（不读 item.json），再按原排序扫描，
/// 因此分页与总数仍然准确。
fn query_filed(
    backend: &Fullfold,
    filter: &Filter,
    sort: Sort,
    offset: usize,
    limit: usize,
) -> Result<Page> {
    let mut inbox_filter = filter.clone();
    inbox_filter.inbox = true;
    let mut inbox_ids: HashSet<String> = HashSet::new();
    let mut scan = 0usize;
    loop {
        let page = backend.query(&inbox_filter, sort, scan, 200)?;
        if page.items.is_empty() {
            break;
        }
        scan += page.items.len();
        for item in page.items {
            inbox_ids.insert(item.id);
        }
        if scan >= page.total {
            break;
        }
    }

    let total = backend
        .query(filter, sort, 0, 1)?
        .total
        .saturating_sub(inbox_ids.len());

    let mut items = Vec::new();
    let mut seen = 0usize;
    let mut scan = 0usize;
    while items.len() < limit {
        let page = backend.query(filter, sort, scan, 200)?;
        if page.items.is_empty() {
            break;
        }
        let fetched = page.items.len();
        for item in page.items {
            if inbox_ids.contains(&item.id) {
                continue;
            }
            if seen < offset {
                seen += 1;
                continue;
            }
            if items.len() >= limit {
                break;
            }
            items.push(item);
        }
        scan += fetched;
        if scan >= page.total {
            break;
        }
    }

    Ok(Page { items, total })
}

fn summary_json(item: &fullfold_core::ItemSummary) -> Value {
    json!({
        "id": item.id,
        "title": item.title,
        "kind": output::kind_name(item.kind),
        "ext": item.ext,
        "width": item.width,
        "height": item.height,
        "bytes": item.bytes,
        "added_at": output::timestamp(item.added_at),
        "added_at_ms": item.added_at,
        "favorite": item.favorite,
        "tags": item.tags,
        "palette": item.palette,
        "source_url": item.source_url,
        "author": item.author,
        "excerpt": item.excerpt,
        "reading_min": item.reading_min,
        "read": item.read,
        "highlight_count": item.highlight_count,
        "has_cover": item.has_cover,
        "duration_ms": item.duration_ms,
        "platform": item.platform,
        "video_ready": item.video_ready,
    })
}

fn parse_space(value: &str) -> Result<Option<ScopeFilter>> {
    match value {
        "clips" => Ok(Some(ScopeFilter::Clips)),
        "gallery" => Ok(Some(ScopeFilter::Gallery)),
        "all" => Ok(None),
        other => Err(CliError::Usage(format!(
            "--space 只接受 clips / gallery / all，收到：{other}"
        ))),
    }
}

fn parse_status(value: &str, _is_search: bool) -> Result<StatusSelect> {
    match value {
        "inbox" => Ok(StatusSelect::Inbox),
        "filed" => Ok(StatusSelect::Filed),
        "archived" => Ok(StatusSelect::Archived),
        "trashed" => Ok(StatusSelect::Trashed),
        other => Err(CliError::Usage(format!(
            "--status 只接受 inbox / filed / archived / trashed，收到：{other}"
        ))),
    }
}

fn parse_sort(value: &str) -> Result<Sort> {
    // 与设置持久化共用 `Sort::from_str`，避免两处名称漂移。
    Sort::from_str(value).ok_or_else(|| {
        CliError::Usage(format!(
            "--sort 只接受 added-desc / added-asc / title-asc / title-desc / size-desc / size-asc，收到：{value}"
        ))
    })
}

// ---------------------------------------------------------------- read

fn read(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut id: Option<String> = None;
    let mut max_chars = DEFAULT_MAX_CHARS;

    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--max-chars" => {
                let value = rest.value("--max-chars")?;
                max_chars = crate::args::parse_usize("--max-chars", &value)?;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => {
                if id.is_some() {
                    return Err(CliError::Usage(format!(
                        "read 一次只读一条，多余参数：{word}"
                    )));
                }
                id = Some(word.to_string());
            }
        }
    }
    let Some(id) = id else {
        return Err(CliError::Usage(
            "read 需要条目 ID：fullfold-cli read <id>".to_string(),
        ));
    };

    let item = backend.item(&id)?;
    let folders = backend.folders()?;
    let folder_paths: Vec<Value> = item
        .folders
        .iter()
        .map(|folder_id| {
            let name = folders
                .iter()
                .find(|folder| &folder.id == folder_id)
                .map(|folder| folder_path(&folders, &folder.id))
                .unwrap_or_else(|| folder_id.clone());
            json!({"id": folder_id, "path": name})
        })
        .collect();

    let (markdown, quarantine) = if item.kind == ItemKind::Article {
        let doc = backend.article(&id)?;
        let text = if doc.quarantine.is_some() {
            fullfold_core::quarantine_notice_markdown()
        } else {
            backend.article_markdown(&id)?
        };
        (Some(text), doc.quarantine)
    } else {
        (None, None)
    };
    let original_path = if item.kind == ItemKind::Image {
        backend.original_path(&id).ok()
    } else {
        None
    };

    let body = markdown.as_ref().map(|text| {
        let total = text.chars().count();
        let (body, truncated) = output::truncate_chars(text, max_chars);
        (body, truncated, total)
    });

    if json {
        let payload = json!({
            "ok": true,
            "item": {
                "id": item.id,
                "title": item.title,
                "kind": output::kind_name(item.kind),
                "status": output::status_name(item.status),
                "note": item.note,
                "tags": item.tags,
                "folders": folder_paths,
                "favorite": item.favorite,
                "added_at": output::timestamp(item.added_at),
                "added_at_ms": item.added_at,
                "original_filename": item.original_filename,
                "ext": item.ext,
                "bytes": item.bytes,
                "width": item.width,
                "height": item.height,
                "sha256": item.sha256,
                "palette": item.palette,
                "source_path": item.source_path,
                "source_url": item.source_url,
                "author": item.author,
                "published_at": item.published_at,
                "excerpt": item.excerpt,
                "reading_min": item.reading_min,
                "read": item.read,
                "read_progress": item.read_progress,
                "deleted_at": item.deleted_at.map(output::timestamp),
                "highlights": item.highlights.iter().map(|highlight| json!({
                    "id": highlight.id,
                    "start": highlight.start,
                    "end": highlight.end,
                    "quote": highlight.quote,
                    "color": highlight.color,
                    "style": highlight.style.as_str(),
                    "note": highlight.note,
                    "created_at": output::timestamp(highlight.created_at),
                    "prefix": highlight.prefix,
                    "suffix": highlight.suffix,
                })).collect::<Vec<_>>(),
            },
            "body": body.as_ref().map(|(text, truncated, total)| json!({
                "markdown": text,
                "truncated": truncated,
                "total_chars": total,
            })),
            "quarantined": quarantine.is_some(),
            "quarantine_reason": quarantine.map(|reason| reason.as_str()),
            "original_path": original_path.as_ref().map(|path| path.display().to_string()),
        });
        return output::print_json(&payload);
    }

    println!("标题：{}", item.title);
    println!("ID：{}", item.id);
    println!(
        "类型：{} · 状态：{}",
        output::kind_label(item.kind),
        output::status_label(item.status)
    );
    println!("添加时间：{}", output::timestamp(item.added_at));
    if !item.tags.is_empty() {
        println!("标签：{}", item.tags.join(", "));
    }
    if !folder_paths.is_empty() {
        let names = folder_paths
            .iter()
            .filter_map(|folder| folder["path"].as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        println!("文件夹：{names}");
    }
    if let Some(url) = &item.source_url {
        println!("来源：{url}");
    }
    if let Some(author) = &item.author {
        println!("作者：{author}");
    }
    if let Some(published) = &item.published_at {
        println!("发布时间：{published}");
    }
    if item.reading_min > 0 {
        println!("预计阅读：{} 分钟", item.reading_min);
    }
    if let Some(path) = &original_path {
        println!("原图：{}", path.display());
    }
    if item.kind == ItemKind::Image {
        println!("大小：{} · {}×{}", output::bytes(item.bytes), item.width, item.height);
    }
    if !item.note.trim().is_empty() {
        println!("备注：{}", item.note.trim());
    }
    if let Some(reason) = quarantine {
        println!("隔离原因：{}", reason.as_str());
    }

    println!();
    if item.highlights.is_empty() {
        println!("高亮：无");
    } else {
        println!("高亮与批注（{}）：", item.highlights.len());
        for highlight in &item.highlights {
            let quote = highlight.quote.trim().replace('\n', " ");
            let note = if highlight.note.trim().is_empty() {
                String::new()
            } else {
                format!(" —— 批注：{}", highlight.note.trim())
            };
            println!(
                "- [{} · {}] \"{}\"{} ({})",
                highlight.color,
                highlight.style.as_str(),
                quote,
                note,
                highlight.id
            );
        }
    }

    match body {
        Some((text, truncated, total)) => {
            println!();
            println!("正文（Markdown）：");
            println!("{text}");
            if truncated {
                println!();
                println!(
                    "……已截断（共 {total} 字符，当前显示 {max_chars} 字符；用 --max-chars 0 读取全文）"
                );
            }
        }
        None => {
            println!();
            println!("（图片素材没有正文；用原图路径或缩略图查看。）");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- import

struct ImportOptions {
    paths: Vec<PathBuf>,
    tags: Vec<String>,
    folders: Vec<String>,
    note: String,
    title: Option<String>,
}

fn import(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut options = ImportOptions {
        paths: Vec::new(),
        tags: Vec::new(),
        folders: Vec::new(),
        note: String::new(),
        title: None,
    };
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--tag" => options.tags.push(rest.value("--tag")?),
            "--folder" => options.folders.push(rest.value("--folder")?),
            "--note" => options.note = rest.value("--note")?,
            "--title" => options.title = Some(rest.value("--title")?),
            "--" => {
                options.paths.extend(rest.rest().into_iter().map(PathBuf::from));
                break;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            path => options.paths.push(PathBuf::from(path)),
        }
    }
    if options.paths.is_empty() {
        return Err(CliError::Usage(
            "import 需要至少一个路径：fullfold-cli import <图片或 Markdown>".to_string(),
        ));
    }

    let all_folders = backend.folders()?;
    let mut folder_ids = Vec::new();
    for spec in &options.folders {
        folder_ids.push(resolve_folder(backend, &all_folders, spec)?);
    }

    let markdown_paths: Vec<&PathBuf> = options
        .paths
        .iter()
        .filter(|path| path.is_file() && is_markdown(path))
        .collect();
    if options.title.is_some() && markdown_paths.len() > 1 {
        return Err(CliError::Usage(
            "--title 只能用于单个 Markdown 文件".to_string(),
        ));
    }
    let other_paths: Vec<PathBuf> = options
        .paths
        .iter()
        .filter(|path| !(path.is_file() && is_markdown(path)))
        .cloned()
        .collect();

    let mut imported: Vec<(String, String, ItemKind)> = Vec::new();
    let mut duplicates = 0usize;
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut image_ids: Vec<String> = Vec::new();

    for path in &other_paths {
        let report = backend.import(vec![ImportSource::Paths(vec![path.clone()])], &mut |_| {})?;
        duplicates += report.duplicates;
        failed.extend(report.failed);
        for id in report.imported_ids {
            let title = backend
                .item(&id)
                .map(|item| item.title)
                .unwrap_or_else(|_| id.clone());
            let kind = backend
                .item(&id)
                .map(|item| item.kind)
                .unwrap_or(ItemKind::Image);
            imported.push((id.clone(), title, kind));
            image_ids.push(id);
        }
    }

    for path in markdown_paths {
        match import_markdown(
            backend,
            path,
            options.title.as_deref(),
            &options.tags,
            &folder_ids,
            &options.note,
        ) {
            Ok((id, title, duplicate)) => {
                if duplicate {
                    duplicates += 1;
                } else {
                    imported.push((id, title, ItemKind::Article));
                }
            }
            Err(error) => failed.push((
                path.display().to_string(),
                error.to_string(),
            )),
        }
    }

    // 统一把标签 / 文件夹 / 备注补到本批导入的图片上（Markdown 在捕获时已带）。
    if !image_ids.is_empty() && (!options.tags.is_empty() || !folder_ids.is_empty() || !options.note.is_empty())
    {
        let patch = Patch {
            add_tags: options.tags.clone(),
            add_folders: folder_ids.clone(),
            note: if options.note.is_empty() {
                None
            } else {
                Some(options.note.clone())
            },
            ..Patch::default()
        };
        backend.patch_many(&image_ids, &patch)?;
    }

    if json {
        let payload = json!({
            "ok": true,
            "imported": imported.iter().map(|(id, title, kind)| json!({
                "id": id,
                "title": title,
                "kind": output::kind_name(*kind),
            })).collect::<Vec<_>>(),
            "duplicates": duplicates,
            "failed": failed.iter().map(|(name, reason)| json!({
                "name": name,
                "reason": reason,
            })).collect::<Vec<_>>(),
        });
        return output::print_json(&payload);
    }

    println!(
        "已导入 {} 条（重复 {}，失败 {}）。",
        imported.len(),
        duplicates,
        failed.len()
    );
    for (id, title, _) in &imported {
        println!("- {id}  {title}");
    }
    for (name, reason) in &failed {
        println!("失败：{} —— {}", name, reason);
    }
    if imported.is_empty() && failed.is_empty() && duplicates > 0 {
        println!("（这些文件已经在图库里了。）");
    }
    Ok(())
}

fn is_markdown(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("md") | Some("markdown") | Some("txt")
    )
}

fn import_markdown(
    backend: &Fullfold,
    path: &Path,
    title_override: Option<&str>,
    tags: &[String],
    folders: &[String],
    note: &str,
) -> Result<(String, String, bool)> {
    let text = fs::read_to_string(path)
        .map_err(|error| CliError::Io(format!("读取 {} 失败：{error}", path.display())))?;
    if text.trim().is_empty() {
        return Err(CliError::Unsupported("Markdown 内容为空".to_string()));
    }
    let title = title_override
        .map(str::to_string)
        .or_else(|| first_heading(&text))
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "未命名文章".to_string());
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            title: title.clone(),
            ..CaptureSource::default()
        },
        article: Some(CaptureArticle {
            markdown: text,
            ..CaptureArticle::default()
        }),
        tags: tags.to_vec(),
        folders: folders.to_vec(),
        note: note.to_string(),
        ..CapturePayload::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {})?;
    if let Some(id) = report.items.first() {
        return Ok((id.clone(), title, false));
    }
    if report.duplicates > 0 {
        return Ok((String::new(), title, true));
    }
    let reason = report
        .failed
        .first()
        .map(|(_, reason)| reason.clone())
        .unwrap_or_else(|| "未知原因".to_string());
    Err(CliError::Unsupported(reason))
}

fn first_heading(markdown: &str) -> Option<String> {
    for line in markdown.lines().take(80) {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("# ") {
            let title = rest.trim();
            if !title.is_empty() {
                return Some(title.to_string());
            }
        }
    }
    None
}

// ---------------------------------------------------------------- tag

fn tag(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut ids: Vec<String> = Vec::new();
    let mut add: Vec<String> = Vec::new();
    let mut remove: Vec<String> = Vec::new();
    let mut set: Option<Vec<String>> = None;
    let mut clear = false;

    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--add" => add.push(rest.value("--add")?),
            "--remove" => remove.push(rest.value("--remove")?),
            "--set" => {
                let value = rest.value("--set")?;
                let tags = split_tags(&value);
                set.get_or_insert_with(Vec::new).extend(tags);
            }
            "--clear" => clear = true,
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => ids.push(word.to_string()),
        }
    }
    if ids.is_empty() {
        return Err(CliError::Usage(
            "tag 需要条目 ID：fullfold-cli tag <id…> --add <标签>".to_string(),
        ));
    }
    if clear && set.is_some() {
        return Err(CliError::Usage("--clear 与 --set 不能同时使用".to_string()));
    }
    if (clear || set.is_some()) && (!add.is_empty() || !remove.is_empty()) {
        return Err(CliError::Usage(
            "--set / --clear 不能与 --add / --remove 同时使用".to_string(),
        ));
    }
    if !clear && set.is_none() && add.is_empty() && remove.is_empty() {
        return Err(CliError::Usage(
            "没有要执行的操作：用 --add / --remove / --set / --clear".to_string(),
        ));
    }

    let patch = if clear {
        Patch {
            tags: Some(Vec::new()),
            ..Patch::default()
        }
    } else if let Some(tags) = set {
        Patch {
            tags: Some(tags),
            ..Patch::default()
        }
    } else {
        Patch {
            add_tags: add,
            remove_tags: remove,
            ..Patch::default()
        }
    };
    backend.patch_many(&ids, &patch)?;

    let mut updated = Vec::new();
    for id in &ids {
        let item = backend.item(id)?;
        updated.push((item.id.clone(), item.tags.clone()));
    }
    if json {
        return output::print_json(&json!({
            "ok": true,
            "updated": updated.iter().map(|(id, tags)| json!({"id": id, "tags": tags})).collect::<Vec<_>>(),
        }));
    }
    for (id, tags) in &updated {
        println!("{id}  标签：{}", if tags.is_empty() { "（无）".to_string() } else { tags.join(", ") });
    }
    Ok(())
}

fn split_tags(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

// ---------------------------------------------------------------- folder

fn folder(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let Some(action) = rest.next() else {
        return Err(CliError::Usage(
            "folder 需要子命令：list / create / rename / color / delete / add / remove".to_string(),
        ));
    };
    match action.as_str() {
        "list" => folder_list(backend, json, rest),
        "create" => folder_create(backend, json, rest),
        "rename" => folder_rename(backend, json, rest),
        "color" => folder_color(backend, json, rest),
        "delete" => folder_delete(backend, json, rest),
        "add" => folder_link(backend, json, rest, true),
        "remove" => folder_link(backend, json, rest, false),
        other => Err(CliError::Usage(format!(
            "未知 folder 子命令：{other}（可用 list / create / rename / color / delete / add / remove）"
        ))),
    }
}

fn folder_list(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut space: Option<ScopeFilter> = None;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--space" => {
                let value = rest.value("--space")?;
                space = parse_space(&value)?;
            }
            flag => return Err(CliError::Usage(format!("未知参数：{flag}"))),
        }
    }
    let folders = backend.folders_for(space)?;
    if json {
        return output::print_json(&json!({
            "ok": true,
            "folders": folders.iter().map(|folder| folder_json(&folders, folder)).collect::<Vec<_>>(),
        }));
    }
    if folders.is_empty() {
        println!("还没有文件夹。");
        return Ok(());
    }
    let mut by_parent: HashMap<Option<String>, Vec<&Folder>> = HashMap::new();
    for folder in &folders {
        by_parent.entry(folder.parent.clone()).or_default().push(folder);
    }
    fn walk(
        by_parent: &HashMap<Option<String>, Vec<&Folder>>,
        parent: Option<&str>,
        depth: usize,
    ) {
        let Some(children) = by_parent.get(&parent.map(str::to_string)) else {
            return;
        };
        let mut children = children.clone();
        children.sort_by(|a, b| a.name.cmp(&b.name));
        for child in children {
            println!(
                "{}- {} ({}, {} 条)",
                "  ".repeat(depth),
                child.name,
                child.id,
                child.item_count
            );
            walk(by_parent, Some(&child.id), depth + 1);
        }
    }
    walk(&by_parent, None, 0);
    Ok(())
}

fn folder_create(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut positionals: Vec<String> = Vec::new();
    let mut parent_spec: Option<String> = None;
    let mut space = ScopeFilter::Gallery;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--parent" => parent_spec = Some(rest.value("--parent")?),
            "--space" => {
                let value = rest.value("--space")?;
                space = match parse_space(&value)? {
                    Some(scope) => scope,
                    None => {
                        return Err(CliError::Usage(
                            "folder create 的 --space 只接受 clips 或 gallery".to_string(),
                        ));
                    }
                };
            }
            "--" => {
                positionals.extend(rest.rest());
                break;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => positionals.push(word.to_string()),
        }
    }
    if positionals.len() > 1 {
        return Err(CliError::Usage(format!(
            "folder create 只接受一个名称，多余参数：{}（名称含空格请用引号）",
            positionals[1..].join(" ")
        )));
    }
    let Some(name) = positionals.pop() else {
        return Err(CliError::Usage(
            "folder create 需要名称：fullfold-cli folder create <名称>".to_string(),
        ));
    };
    let all = backend.folders()?;
    let parent = match parent_spec {
        Some(spec) => Some(resolve_folder(backend, &all, &spec)?),
        None => None,
    };
    let created = backend.create_folder_in(&name, parent.as_ref(), space)?;
    if json {
        let folders = backend.folders()?;
        return output::print_json(&json!({"ok": true, "folder": folder_json(&folders, &created)}));
    }
    println!("已创建文件夹：{} ({})", created.name, created.id);
    Ok(())
}

fn folder_rename(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut positionals = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            positionals.extend(rest.rest());
            break;
        }
        if arg.starts_with('-') {
            return Err(CliError::Usage(format!("未知选项：{arg}")));
        }
        positionals.push(arg);
    }
    if positionals.len() != 2 {
        return Err(CliError::Usage(
            "用法：fullfold-cli folder rename <id|名称> <新名称>".to_string(),
        ));
    }
    let all = backend.folders()?;
    let id = resolve_folder(backend, &all, &positionals[0])?;
    let renamed = backend.rename_folder(&id, &positionals[1])?;
    if json {
        let folders = backend.folders()?;
        return output::print_json(&json!({"ok": true, "folder": folder_json(&folders, &renamed)}));
    }
    println!("已重命名为：{} ({})", renamed.name, renamed.id);
    Ok(())
}

fn folder_color(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut positionals = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            positionals.extend(rest.rest());
            break;
        }
        if arg.starts_with('-') {
            return Err(CliError::Usage(format!("未知选项：{arg}")));
        }
        positionals.push(arg);
    }
    if positionals.len() != 2 {
        return Err(CliError::Usage(
            "用法：fullfold-cli folder color <id|名称> <#RRGGBB|default>".to_string(),
        ));
    }
    let all = backend.folders()?;
    let id = resolve_folder(backend, &all, &positionals[0])?;
    let color = if positionals[1].eq_ignore_ascii_case("default") {
        None
    } else {
        Some(positionals[1].as_str())
    };
    let updated = backend.set_folder_color(&id, color)?;
    if json {
        let folders = backend.folders()?;
        return output::print_json(&json!({"ok": true, "folder": folder_json(&folders, &updated)}));
    }
    match &updated.color {
        Some(color) => println!("已设置文件夹「{}」的颜色：{}", updated.name, color),
        None => println!("已恢复文件夹「{}」的默认颜色", updated.name),
    }
    Ok(())
}

fn folder_delete(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut positionals: Vec<String> = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            positionals.extend(rest.rest());
            break;
        }
        if arg.starts_with('-') {
            return Err(CliError::Usage(format!("未知选项：{arg}")));
        }
        positionals.push(arg);
    }
    if positionals.len() > 1 {
        return Err(CliError::Usage(format!(
            "folder delete 只接受一个文件夹，多余参数：{}",
            positionals[1..].join(" ")
        )));
    }
    let Some(spec) = positionals.pop() else {
        return Err(CliError::Usage(
            "用法：fullfold-cli folder delete <id|名称>".to_string(),
        ));
    };
    let all = backend.folders()?;
    let id = resolve_folder(backend, &all, &spec)?;
    backend.delete_folder(&id)?;
    if json {
        return output::print_json(&json!({"ok": true, "deleted": id}));
    }
    println!("已删除文件夹 {id}（条目本身没有删除）。");
    Ok(())
}

fn folder_link(backend: &Fullfold, json: bool, mut rest: Rest, add: bool) -> Result<()> {
    let mut positionals = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            positionals.extend(rest.rest());
            break;
        }
        if arg.starts_with('-') {
            return Err(CliError::Usage(format!("未知选项：{arg}")));
        }
        positionals.push(arg);
    }
    if positionals.len() < 2 {
        return Err(CliError::Usage(format!(
            "用法：fullfold-cli folder {} <文件夹 id|名称> <id…>",
            if add { "add" } else { "remove" }
        )));
    }
    let spec = positionals.remove(0);
    let all = backend.folders()?;
    let folder_id = resolve_folder(backend, &all, &spec)?;
    let patch = if add {
        Patch {
            add_folders: vec![folder_id.clone()],
            ..Patch::default()
        }
    } else {
        Patch {
            remove_folders: vec![folder_id.clone()],
            ..Patch::default()
        }
    };
    backend.patch_many(&positionals, &patch)?;
    if json {
        return output::print_json(&json!({
            "ok": true,
            "folder": folder_id,
            "items": positionals,
            "action": if add { "add" } else { "remove" },
        }));
    }
    println!(
        "已{}文件夹 {} 中的 {} 条条目。",
        if add { "归入" } else { "移出" },
        folder_id,
        positionals.len()
    );
    Ok(())
}

// ---------------------------------------------------------------- archive / file / note

fn set_status(
    backend: &Fullfold,
    json: bool,
    mut rest: Rest,
    status: ItemStatus,
    command: &str,
) -> Result<()> {
    let mut ids = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            ids.extend(rest.rest());
            break;
        }
        if arg.starts_with('-') {
            return Err(CliError::Usage(format!("未知选项：{arg}")));
        }
        ids.push(arg);
    }
    if ids.is_empty() {
        return Err(CliError::Usage(format!(
            "{command} 需要条目 ID：fullfold-cli {command} <id…>"
        )));
    }
    backend.patch_many(
        &ids,
        &Patch {
            status: Some(status),
            ..Patch::default()
        },
    )?;
    if json {
        return output::print_json(&json!({
            "ok": true,
            "status": output::status_name(status),
            "items": ids,
        }));
    }
    println!(
        "已{} {} 条：{}",
        if status == ItemStatus::Archived {
            "归档"
        } else {
            "取消归档"
        },
        ids.len(),
        ids.join(", ")
    );
    Ok(())
}

fn file(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut ids = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    let mut remove_folders: Vec<String> = Vec::new();
    let mut status = ItemStatus::Filed;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--folder" => folders.push(rest.value("--folder")?),
            "--remove-folder" => remove_folders.push(rest.value("--remove-folder")?),
            "--status" => {
                let value = rest.value("--status")?;
                status = match value.as_str() {
                    "filed" => ItemStatus::Filed,
                    "inbox" => ItemStatus::Inbox,
                    other => {
                        return Err(CliError::Usage(format!(
                            "file 的 --status 只接受 filed / inbox，收到：{other}"
                        )));
                    }
                };
            }
            "--" => {
                ids.extend(rest.rest());
                break;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => ids.push(word.to_string()),
        }
    }
    if ids.is_empty() {
        return Err(CliError::Usage(
            "file 需要条目 ID：fullfold-cli file <id…> [--folder <id|名称>]".to_string(),
        ));
    }
    let all = backend.folders()?;
    let mut add_folders = Vec::new();
    for spec in &folders {
        add_folders.push(resolve_folder(backend, &all, spec)?);
    }
    let mut del_folders = Vec::new();
    for spec in &remove_folders {
        del_folders.push(resolve_folder(backend, &all, spec)?);
    }
    backend.patch_many(
        &ids,
        &Patch {
            status: Some(status),
            add_folders,
            remove_folders: del_folders,
            ..Patch::default()
        },
    )?;
    if json {
        return output::print_json(&json!({
            "ok": true,
            "status": output::status_name(status),
            "items": ids,
        }));
    }
    println!(
        "已整理 {} 条（状态：{}）。",
        ids.len(),
        output::status_label(status)
    );
    Ok(())
}

fn note(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut id: Option<String> = None;
    let mut words: Vec<String> = Vec::new();
    let mut clear = false;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--clear" => clear = true,
            "--" => words.extend(rest.rest()),
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => {
                if id.is_none() {
                    id = Some(word.to_string());
                } else {
                    words.push(word.to_string());
                }
            }
        }
    }
    let Some(id) = id else {
        return Err(CliError::Usage(
            "note 需要条目 ID：fullfold-cli note <id> [文字…]".to_string(),
        ));
    };
    if !clear && words.is_empty() {
        return Err(CliError::Usage(
            "没有写入内容：给一段文字，或用 --clear 清空备注".to_string(),
        ));
    }
    let text = if clear { String::new() } else { words.join(" ") };
    let item = backend.patch(
        &id,
        &Patch {
            note: Some(text.clone()),
            ..Patch::default()
        },
    )?;
    if json {
        return output::print_json(&json!({"ok": true, "id": item.id, "note": item.note}));
    }
    if clear {
        println!("已清空 {} 的备注。", item.id);
    } else {
        println!("已更新 {} 的备注。", item.id);
    }
    Ok(())
}

// ---------------------------------------------------------------- export-quiet

fn export_quiet(backend: &Fullfold, json: bool, mut rest: Rest) -> Result<()> {
    let mut positionals: Vec<String> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut format = "md".to_string();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(rest.value("--out")?)),
            "--format" => {
                format = rest.value("--format")?;
                if format != "md" && format != "xml" {
                    return Err(CliError::Usage(format!(
                        "--format 只接受 md / xml，收到：{format}"
                    )));
                }
            }
            "--" => {
                positionals.extend(rest.rest());
                break;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => positionals.push(word.to_string()),
        }
    }
    if positionals.len() > 1 {
        return Err(CliError::Usage(format!(
            "export-quiet 只接受一个条目 ID，多余参数：{}",
            positionals[1..].join(" ")
        )));
    }
    let Some(id) = positionals.pop() else {
        return Err(CliError::Usage(
            "export-quiet 需要条目 ID：fullfold-cli export-quiet <id> --out <目录>".to_string(),
        ));
    };
    let Some(out) = out else {
        return Err(CliError::Usage(
            "缺少 --out：fullfold-cli export-quiet <id> --out <目录>".to_string(),
        ));
    };
    let mut files: Vec<PathBuf> = Vec::new();
    let mut copied_assets: Vec<PathBuf> = Vec::new();
    let mut quarantine = None;

    if format == "md" {
        // 先成功读取要导出的内容，再创建目录，避免失败时留下空目录。
        let export = backend.export_quiet_markdown(&id, true)?;
        quarantine = export.quarantine;
        let slug = slug(&export.title, &id);
        fs::create_dir_all(&out)?;
        let mut markdown = export.markdown;
        for asset in &export.assets {
            let Some(name) = asset.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let dest = unique_path(&out, name);
            fs::copy(asset, &dest)?;
            let original = asset.to_string_lossy().replace('\\', "/");
            let replacement = dest
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| name.to_string());
            markdown = markdown.replace(&original, &replacement);
            copied_assets.push(dest);
        }
        let dest = unique_path(&out, &format!("{slug}.md"));
        fs::write(&dest, markdown.as_bytes())?;
        files.push(dest);
    } else {
        let export = backend.export_quiet(&id)?;
        quarantine = export.quarantine;
        let item = backend.item(&id)?;
        let slug = slug(&item.title, &id);
        fs::create_dir_all(&out)?;
        let assets_dir = out.join(".assets");
        fs::create_dir_all(&assets_dir)?;
        for asset in &export.assets {
            if let Some(name) = asset.file_name() {
                let dest = assets_dir.join(name);
                fs::copy(asset, &dest)?;
                copied_assets.push(dest);
            }
        }
        let dest = unique_path(&out, &format!("{slug}.xml"));
        fs::write(&dest, export.xml.as_bytes())?;
        files.push(dest);
    }

    if json {
        return output::print_json(&json!({
            "ok": true,
            "format": format,
            "out_dir": out.display().to_string(),
            "files": files.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
            "assets": copied_assets.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
            "quarantined": quarantine.is_some(),
            "quarantine_reason": quarantine.map(|reason| reason.as_str()),
        }));
    }
    for file in &files {
        println!("已写出：{}", file.display());
    }
    for asset in &copied_assets {
        println!("图片：{}", asset.display());
    }
    Ok(())
}

fn slug(title: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in title.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_matches('.').trim();
    let slug: String = trimmed.chars().take(80).collect();
    if slug.is_empty() {
        fallback.to_string()
    } else {
        slug
    }
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "export".to_string());
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_string())
        .unwrap_or_default();
    for index in 2..1000 {
        let candidate = if ext.is_empty() {
            dir.join(format!("{stem}-{index}"))
        } else {
            dir.join(format!("{stem}-{index}.{ext}"))
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(name)
}

// ---------------------------------------------------------------- shared

fn resolve_folder(backend: &Fullfold, folders: &[Folder], spec: &str) -> Result<String> {
    if folders.iter().any(|folder| folder.id == spec) {
        return Ok(spec.to_string());
    }
    let matches: Vec<&Folder> = folders
        .iter()
        .filter(|folder| folder.name.eq_ignore_ascii_case(spec))
        .collect();
    match matches.len() {
        1 => Ok(matches[0].id.clone()),
        0 => {
            let _ = backend;
            Err(CliError::NotFound(format!(
                "找不到文件夹：{spec}（用 fullfold-cli folder list 查看）"
            )))
        }
        _ => {
            let ids = matches
                .iter()
                .map(|folder| format!("{} ({})", folder.name, folder.id))
                .collect::<Vec<_>>()
                .join("、");
            Err(CliError::Usage(format!(
                "文件夹名不唯一：{ids}；请改用文件夹 ID"
            )))
        }
    }
}

pub fn library_read_only(command: &str, args: &[String]) -> bool {
    match command {
        "import" | "tag" | "archive" | "unarchive" | "file" | "note"
        | "video-intake" | "video-download" => false,
        "folder" => !matches!(
            args.first().map(String::as_str),
            Some("create" | "rename" | "color" | "delete" | "add" | "remove")
        ),
        // 引擎安装会下载/写入本机文件，按写操作拦截；status 仍只读。
        "video-engines" => !args.iter().any(|arg| arg == "install"),
        // 开发版样例：--status 只读；缺省 --seed 与 --reset 均写库，按最后一个动作生效。
        #[cfg(fullfold_dev_edition)]
        "dev-samples" => {
            let mut read_only = false;
            for arg in args {
                match arg.as_str() {
                    "--status" => read_only = true,
                    "--seed" | "--reset" => read_only = false,
                    _ => {}
                }
            }
            read_only
        }
        _ => true,
    }
}

/// 打开图库：显式 `--library` > `FULLFOLD_LIBRARY` > 设置里的 `last`。
pub fn open_library(
    explicit: Option<PathBuf>,
    settings: &settings::Settings,
    read_only: bool,
) -> Result<Fullfold> {
    let root = explicit
        .or_else(|| {
            std::env::var_os(settings::LIBRARY_ENV)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| settings.library.clone())
        .ok_or_else(|| {
            let hint = settings
                .config_path
                .as_ref()
                .map(|path| {
                    if path.is_file() {
                        format!("（已读取设置：{}）", path.display())
                    } else {
                        format!("（设置文件不存在：{}）", path.display())
                    }
                })
                .unwrap_or_else(|| "（没有找到 Fullfold 设置文件）".to_string());
            CliError::Library(format!(
                "没有可用的图库：先在 Fullfold 中打开一个图库，或用 --library <路径> 指定{hint}"
            ))
        })?;

    // 旧版图库用 `.tuxia`，新版用 `.fullfold`；由核心库按同一规则解析。
    let meta = fullfold_core::meta_dir(&root).join("library.json");
    if !meta.is_file() {
        return Err(CliError::Library(format!(
            "不是 Fullfold 图库（缺少 .fullfold/library.json 或旧版 .tuxia/library.json）：{}",
            root.display()
        )));
    }
    if read_only {
        Ok(Fullfold::open_read_only(&root)?)
    } else {
        Ok(Fullfold::open(&root)?)
    }
}
