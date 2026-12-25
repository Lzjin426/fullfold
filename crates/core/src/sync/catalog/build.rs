//! Catalog 图库只读扫描与分片构建（`catalog` 的子模块，公开接口由父模块再导出）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::api::{ItemKind, ItemStatus};
use crate::model::{read_item_json, ItemJson};
use crate::sync::catalog::{
    canonical_shard_json, ensure_safe_nonnegative, is_valid_catalog_id, validate_catalog_item,
    validate_catalog_manifest, validate_library_id, CatalogItem, CatalogItemKind,
    CatalogItemStatus, CatalogManifest, CatalogPreview, CatalogShard, CatalogShardRef,
    CATALOG_MAX_FOLDERS, CATALOG_MAX_ITEMS_PER_SHARD, CATALOG_MAX_LABEL_UNITS,
    CATALOG_MAX_SAFE_INTEGER, CATALOG_MAX_SHARDS, CATALOG_MAX_TAGS, CATALOG_SHARD_MAX_BYTES,
    CATALOG_SHARD_TARGET_BYTES, CATALOG_SHARD_VERSION, CATALOG_VERSION,
};
use crate::sync::preview::generate_preview;
use crate::sync::scope::{item_category_from_json, ItemCategory, SyncScope};
use crate::sync::protocol::{is_valid_sha256_hex, sha256_hex, ProtocolError};
use crate::sync::snapshot::resolve_item_relative;
use crate::sync_manifest::{is_excluded_path, normalize_rel_path};
use crate::util::{mtime_ms, rfc3339_to_ms};

/// `build_catalog` 的产物：manifest、对应分片与待上传的预览字节。
#[derive(Debug, Clone)]
pub struct BuiltCatalog {
    /// 规范 manifest（`manifest.shards[i]` 对应 `shards[i]`）。
    pub manifest: CatalogManifest,
    /// 按 manifest 顺序排列的分片对象。
    pub shards: Vec<CatalogShard>,
    /// 预览图字节，按 `sha256` 去重（上传到 `o/<sha256>`）。
    pub previews: BTreeMap<String, Vec<u8>>,
}

/// 将条目按 `id` UTF-8 字节升序排序并分片：单片条目 ≤10000、规范字节目标 ≤512 KiB。
///
/// 返回 `(分片, 分片引用)` 列表，顺序即 manifest `shards` 顺序；空输入返回空列表。
pub fn build_catalog_shards(
    library_id: &str,
    mut items: Vec<CatalogItem>,
) -> Result<Vec<(CatalogShard, CatalogShardRef)>, ProtocolError> {
    validate_library_id(library_id)?;
    for item in &items {
        validate_catalog_item(item)?;
    }
    items.sort_by(|left, right| left.id.as_bytes().cmp(right.id.as_bytes()));
    for pair in items.windows(2) {
        if pair[0].id == pair[1].id {
            return Err(ProtocolError::InvalidField(format!(
                "catalog 条目 ID 重复：{}",
                pair[0].id
            )));
        }
    }
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let empty_shard = CatalogShard {
        v: CATALOG_SHARD_VERSION,
        library_id: library_id.to_string(),
        items: Vec::new(),
    };
    let empty_len = canonical_shard_json(&empty_shard).len();
    let mut out: Vec<(CatalogShard, CatalogShardRef)> = Vec::new();
    let mut current: Vec<CatalogItem> = Vec::new();
    let mut current_bytes = empty_len;
    for item in items {
        let item_len = serde_json::to_string(&item)
            .map_err(|error| ProtocolError::InvalidField(format!("catalog 条目序列化失败：{error}")))?
            .len();
        let comma = usize::from(!current.is_empty());
        let would_exceed = current.len() >= CATALOG_MAX_ITEMS_PER_SHARD
            || current_bytes + comma + item_len > CATALOG_SHARD_TARGET_BYTES;
        if !current.is_empty() && would_exceed {
            flush_shard(library_id, std::mem::take(&mut current), &mut out)?;
            current_bytes = empty_len;
        }
        current_bytes += usize::from(!current.is_empty()) + item_len;
        current.push(item);
    }
    if !current.is_empty() {
        flush_shard(library_id, current, &mut out)?;
    }
    if out.len() > CATALOG_MAX_SHARDS {
        return Err(ProtocolError::TooLarge {
            size: out.len() as u64,
            max: CATALOG_MAX_SHARDS as u64,
        });
    }
    Ok(out)
}

/// 只读扫描图库目录构建 catalog：字段取 `item.json` 真实值，按 ID 升序分片并生成 512px 预览。
///
/// 扫描分两段：先按排除规则（`.fullfold`/`.tuxia` 等不进入）遍历规范目录；随后单独只读扫描
/// 真实回收站布局 `<meta>/trash/<目录>/item.json`（`<meta>` 经 [`crate::meta_dir`] 解析，旧库为
/// `.tuxia`；仅直接子目录、不跟随符号链接、不越界）。回收站条目 `deleted` 恒为 `true`（即使
/// `deleted_at` 缺失），其余字段与正常条目一致；`item_count` 计入回收站条目，所有条目按 `id`
/// UTF-8 字节全局升序分片。去重规则（确定性）：规范目录条目优先——若同一 `id` 已出现在规范目录，
/// 跳过回收站副本（视为已恢复/残留副本）；回收站内部重复 `id` 按条目目录相对路径字节序保留首个。
///
/// 回收站预览仅允许从条目自身目录下 `files/...` 的相对路径解析（拒绝绝对路径、`..`、非法段、
/// 符号链接与目录外路径），源缺失/损坏降级为 `preview: null`。
///
/// 不写 Truth、不改索引；仅预览缓存可能写入 `.fullfold/cache/thumbs/`（派生层）。
/// 损坏/无法解码的 `item.json` 或预览源被跳过/降级为 `preview: null`，不影响其它条目；
/// 相同输入与相同 `generated_at_ms` 输出逐字节确定。
pub fn build_catalog(
    root: &Path,
    library_id: &str,
    generated_at_ms: i64,
) -> Result<BuiltCatalog, ProtocolError> {
    build_catalog_scoped(
        root,
        library_id,
        generated_at_ms,
        &SyncScope {
            images: true,
            clips: true,
            videos: true,
        },
    )
}

/// catalog 条目是否属于所选范围：图像/剪藏按选择过滤；视频目录仅含元数据与封面，
/// 与原快照口径一致（视频原文件由 `videos` 控制，目录条目始终可见）。
pub fn catalog_scope_includes(scope: &SyncScope, kind: CatalogItemKind) -> bool {
    match kind {
        CatalogItemKind::Image => scope.images,
        CatalogItemKind::Article => scope.clips,
        CatalogItemKind::Video => true,
    }
}

/// 按同步范围构建 catalog：未选分类条目在读取预览源/生成预览/分片前即跳过，
/// 不产生预览缓存与预览字节，也不进入 manifest/分片条目。
pub fn build_catalog_scoped(
    root: &Path,
    library_id: &str,
    generated_at_ms: i64,
    scope: &SyncScope,
) -> Result<BuiltCatalog, ProtocolError> {
    validate_library_id(library_id)?;
    ensure_safe_nonnegative("catalog.generated_at_ms", generated_at_ms)?;
    let scanned = scan_item_dirs(root)?;
    let mut previews: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut items: Vec<CatalogItem> = Vec::new();
    for (dir_rel, item) in scanned {
        if !catalog_kind_in_scope_for_item(&item, scope) {
            continue;
        }
        if !is_valid_catalog_id(&item.id) || !seen.insert(item.id.clone()) {
            continue;
        }
        items.push(catalog_item_from_disk(
            root,
            &dir_rel,
            &item,
            false,
            &mut previews,
        ));
    }
    for (dir_rel, item) in scan_trash_item_dirs(root) {
        if !catalog_kind_in_scope_for_item(&item, scope) {
            continue;
        }
        if !is_valid_catalog_id(&item.id) || !seen.insert(item.id.clone()) {
            continue;
        }
        items.push(catalog_item_from_disk(
            root,
            &dir_rel,
            &item,
            true,
            &mut previews,
        ));
    }
    let built = build_catalog_shards(library_id, items)?;
    let mut shards = Vec::with_capacity(built.len());
    let mut refs = Vec::with_capacity(built.len());
    let mut item_count = 0i64;
    for (shard, reference) in built {
        item_count += shard.items.len() as i64;
        shards.push(shard);
        refs.push(reference);
    }
    let manifest = CatalogManifest {
        v: CATALOG_VERSION,
        library_id: library_id.to_string(),
        item_count,
        generated_at_ms,
        shards: refs,
    };
    validate_catalog_manifest(&manifest, Some(library_id))?;
    Ok(BuiltCatalog {
        manifest,
        shards,
        previews,
    })
}

fn flush_shard(
    library_id: &str,
    items: Vec<CatalogItem>,
    out: &mut Vec<(CatalogShard, CatalogShardRef)>,
) -> Result<(), ProtocolError> {
    let shard = CatalogShard {
        v: CATALOG_SHARD_VERSION,
        library_id: library_id.to_string(),
        items,
    };
    let text = canonical_shard_json(&shard);
    let bytes_len = text.len();
    if bytes_len == 0 || bytes_len as i64 > CATALOG_SHARD_MAX_BYTES {
        return Err(ProtocolError::TooLarge {
            size: bytes_len as u64,
            max: CATALOG_SHARD_MAX_BYTES as u64,
        });
    }
    let reference = CatalogShardRef {
        sha256: sha256_hex(text.as_bytes()),
        bytes: bytes_len as i64,
    };
    out.push((shard, reference));
    Ok(())
}

fn scan_item_dirs(root: &Path) -> Result<Vec<(String, ItemJson)>, ProtocolError> {
    let mut entries: Vec<(String, ItemJson)> = Vec::new();
    let walker = WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                return false;
            };
            let rel = normalize_rel_path(&rel.to_string_lossy());
            !is_excluded_path(&rel)
        });
    for entry in walker {
        let entry = entry.map_err(|error| ProtocolError::Io(error.to_string()))?;
        if !entry.file_type().is_file() || entry.file_type().is_symlink() {
            continue;
        }
        if entry.file_name() != "item.json" {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = normalize_rel_path(&rel.to_string_lossy());
        let Some(dir_rel) = rel.strip_suffix("/item.json") else {
            continue;
        };
        if dir_rel.is_empty() {
            continue;
        }
        let Some(dir_path) = entry.path().parent() else {
            continue;
        };
        let Ok(item) = read_item_json(dir_path) else {
            continue;
        };
        entries.push((dir_rel.to_string(), item));
    }
    entries.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    Ok(entries)
}

/// 回收站目录名安全校验：仅接受单段普通目录名（无分隔符、无盘符/ADS 冒号、无穿越段）。
fn is_safe_trash_dir_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.contains('\0')
}

/// 只读扫描 `<meta>/trash/<目录>/item.json`（仅直接子目录、不跟随符号链接）。
///
/// `<meta>` 由 [`crate::meta_dir`] 解析（`.fullfold`，旧库回退 `.tuxia`）。结果按条目目录
/// 相对路径 UTF-8 字节升序排序，供上层确定性去重；缺失/不可读的回收站目录返回空列表。
fn scan_trash_item_dirs(root: &Path) -> Vec<(String, ItemJson)> {
    let meta_path = crate::meta_dir(root);
    let Ok(meta_info) = fs::symlink_metadata(&meta_path) else {
        return Vec::new();
    };
    if !meta_info.file_type().is_dir() || meta_info.file_type().is_symlink() {
        return Vec::new();
    }
    let Ok(meta_rel) = meta_path.strip_prefix(root) else {
        return Vec::new();
    };
    let meta_rel = normalize_rel_path(&meta_rel.to_string_lossy());
    if meta_rel != ".fullfold" && meta_rel != ".tuxia" {
        return Vec::new();
    }
    let trash_path = meta_path.join("trash");
    let Ok(trash_info) = fs::symlink_metadata(&trash_path) else {
        return Vec::new();
    };
    if !trash_info.file_type().is_dir() || trash_info.file_type().is_symlink() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&trash_path) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, String)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_safe_trash_dir_name(&name) {
            continue;
        }
        let Ok(info) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if info.file_type().is_symlink() || !info.file_type().is_dir() {
            continue;
        }
        dirs.push((format!("{meta_rel}/trash/{name}"), name));
    }
    dirs.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    let mut out = Vec::new();
    for (dir_rel, name) in dirs {
        let item_dir = trash_path.join(&name);
        let item_path = item_dir.join("item.json");
        let Ok(info) = fs::symlink_metadata(&item_path) else {
            continue;
        };
        if info.file_type().is_symlink() || !info.file_type().is_file() {
            continue;
        }
        if let Ok(item) = read_item_json(&item_dir) {
            out.push((dir_rel, item));
        }
    }
    out
}

/// 解析回收站条目自身的受控相对路径：仅允许 `files/...` 下的安全相对路径。
///
/// 拒绝绝对路径、Windows 盘符、任何空/`.`/`..`/含冒号或 NUL 的非法段，以及规范化后不在
/// `files/` 下的路径；不应用 `.fullfold` 排除（回收站本就位于 meta 目录内）。符号链接逃逸由
/// [`safe_trash_preview_source`] 在落盘访问时逐段拦截。
fn resolve_trash_item_relative(item_dir_rel: &str, raw: &str) -> Option<String> {
    let replaced = raw.trim().replace('\\', "/");
    if replaced.is_empty()
        || replaced.starts_with('/')
        || crate::util::has_windows_drive_prefix(&replaced)
    {
        return None;
    }
    for segment in replaced.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.contains(':')
            || segment.contains('\0')
        {
            return None;
        }
    }
    let normalized = normalize_rel_path(&replaced);
    let mut segments = normalized.split('/');
    if segments.next() != Some("files") {
        return None;
    }
    if segments.next().is_none() {
        return None;
    }
    if normalized
        .split('/')
        .any(|segment| segment == ".fullfold" || segment == ".tuxia")
    {
        return None;
    }
    let dir_rel = normalize_rel_path(item_dir_rel);
    if dir_rel.is_empty() {
        return None;
    }
    Some(format!("{dir_rel}/{normalized}"))
}

/// 逐段校验回收站预览源：任一路径分量不得是符号链接，最终分量必须是普通文件。
fn safe_trash_preview_source(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut current = root.to_path_buf();
    let mut is_file = false;
    for segment in rel.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        current.push(segment);
        let info = fs::symlink_metadata(&current).ok()?;
        if info.file_type().is_symlink() {
            return None;
        }
        is_file = info.file_type().is_file();
    }
    is_file.then_some(current)
}

fn catalog_kind_in_scope_for_item(item: &ItemJson, scope: &SyncScope) -> bool {
    let category = match item.kind {
        ItemKind::Image => ItemCategory::Image,
        ItemKind::Article => ItemCategory::Clip,
        ItemKind::Video => ItemCategory::Video,
    };
    let _ = item_category_from_json;
    match category {
        ItemCategory::Image => scope.images,
        ItemCategory::Clip => scope.clips,
        ItemCategory::Video => true,
    }
}

fn catalog_kind(kind: ItemKind) -> CatalogItemKind {
    match kind {
        ItemKind::Image => CatalogItemKind::Image,
        ItemKind::Article => CatalogItemKind::Article,
        ItemKind::Video => CatalogItemKind::Video,
    }
}

fn catalog_status(status: ItemStatus) -> CatalogItemStatus {
    match status {
        ItemStatus::Inbox => CatalogItemStatus::Inbox,
        ItemStatus::Filed => CatalogItemStatus::Filed,
        ItemStatus::Archived => CatalogItemStatus::Archived,
    }
}

fn parse_rfc3339_ms(value: &str) -> Option<i64> {
    rfc3339_to_ms(value).filter(|ms| (0..=CATALOG_MAX_SAFE_INTEGER).contains(ms))
}

fn sanitize_sha256(value: &str) -> Option<String> {
    let normalized = value.trim().to_ascii_lowercase();
    is_valid_sha256_hex(&normalized).then_some(normalized)
}

fn safe_u64_to_i64(value: u64) -> i64 {
    i64::try_from(value)
        .unwrap_or(CATALOG_MAX_SAFE_INTEGER)
        .min(CATALOG_MAX_SAFE_INTEGER)
}

fn catalog_labels(values: &[String], max_items: usize) -> Vec<String> {
    values
        .iter()
        .filter(|value| {
            !value.is_empty() && value.encode_utf16().count() <= CATALOG_MAX_LABEL_UNITS
        })
        .take(max_items)
        .cloned()
        .collect()
}

fn catalog_item_from_disk(
    root: &Path,
    dir_rel: &str,
    item: &ItemJson,
    in_trash: bool,
    previews: &mut BTreeMap<String, Vec<u8>>,
) -> CatalogItem {
    let kind = catalog_kind(item.kind);
    let added_at_ms = parse_rfc3339_ms(&item.added_at).unwrap_or(0);
    let updated_at_ms = item
        .updated_at
        .as_deref()
        .and_then(parse_rfc3339_ms)
        .unwrap_or(added_at_ms);
    let deleted = in_trash
        || item
            .deleted_at
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty());
    let sha256 = sanitize_sha256(&item.sha256);
    let content_sha256 = match kind {
        CatalogItemKind::Video => item
            .videos
            .iter()
            .filter_map(|video| video.content_sha256.as_deref())
            .find_map(sanitize_sha256)
            .or_else(|| sha256.clone()),
        _ => None,
    };
    let preview = match kind {
        CatalogItemKind::Article => None,
        CatalogItemKind::Image => {
            let mut candidates: Vec<String> = Vec::new();
            if let Some(render) = item.render.as_deref().map(str::trim) {
                if !render.is_empty() {
                    candidates.push(render.to_string());
                }
            }
            let ext = item.ext.trim().trim_start_matches('.').to_ascii_lowercase();
            candidates.push(if ext.is_empty() {
                "files/original".to_string()
            } else {
                format!("files/original.{ext}")
            });
            preview_for_sources(root, dir_rel, item, &candidates, in_trash, previews)
        }
        CatalogItemKind::Video => {
            let mut candidates: Vec<String> = Vec::new();
            for video in &item.videos {
                if let Some(poster) = video.poster.as_deref().map(str::trim) {
                    if !poster.is_empty() && !candidates.iter().any(|seen| seen == poster) {
                        candidates.push(poster.to_string());
                    }
                }
            }
            if let Some(cover) = item.cover.as_deref().map(str::trim) {
                if !cover.is_empty() && !candidates.iter().any(|seen| seen == cover) {
                    candidates.push(cover.to_string());
                }
            }
            preview_for_sources(root, dir_rel, item, &candidates, in_trash, previews)
        }
    };
    let bytes = match kind {
        CatalogItemKind::Video => item
            .videos
            .iter()
            .filter_map(|video| video.content_bytes)
            .map(safe_u64_to_i64)
            .find(|value| *value > 0)
            .unwrap_or_else(|| safe_u64_to_i64(item.bytes)),
        _ => safe_u64_to_i64(item.bytes),
    };
    CatalogItem {
        id: item.id.clone(),
        kind,
        title: item.title.clone(),
        folders: catalog_labels(&item.folders, CATALOG_MAX_FOLDERS),
        tags: catalog_labels(&item.tags, CATALOG_MAX_TAGS),
        status: catalog_status(item.status),
        deleted,
        added_at_ms,
        updated_at_ms,
        bytes,
        sha256,
        content_sha256,
        preview,
    }
}

fn preview_cache_key(item: &ItemJson, rel: &str) -> String {
    let identity = sanitize_sha256(&item.sha256).unwrap_or_else(|| item.id.clone());
    sha256_hex(format!("preview:{identity}:{rel}").as_bytes())
}

fn preview_for_sources(
    root: &Path,
    dir_rel: &str,
    item: &ItemJson,
    candidates: &[String],
    in_trash: bool,
    previews: &mut BTreeMap<String, Vec<u8>>,
) -> Option<CatalogPreview> {
    let mut tried: Vec<String> = Vec::new();
    for raw in candidates {
        let (rel, source) = if in_trash {
            let Some(rel) = resolve_trash_item_relative(dir_rel, raw) else {
                continue;
            };
            let Some(source) = safe_trash_preview_source(root, &rel) else {
                continue;
            };
            (rel, source)
        } else {
            let Some(rel) = resolve_item_relative(dir_rel, raw) else {
                continue;
            };
            let source = root.join(&rel);
            if !source.is_file() {
                continue;
            }
            (rel, source)
        };
        if tried.contains(&rel) {
            continue;
        }
        tried.push(rel.clone());
        let key = preview_cache_key(item, &rel);
        let mtime = mtime_ms(&source);
        let Ok(preview) = generate_preview(root, &source, &key, mtime) else {
            continue;
        };
        let Ok(bytes_len) = i64::try_from(preview.bytes_len) else {
            continue;
        };
        if bytes_len <= 0 || bytes_len > CATALOG_SHARD_MAX_BYTES {
            continue;
        }
        previews
            .entry(preview.sha256.clone())
            .or_insert(preview.bytes);
        return Some(CatalogPreview {
            sha256: preview.sha256,
            bytes: bytes_len,
            w: preview.w,
            h: preview.h,
            format: preview.format,
        });
    }
    None
}
