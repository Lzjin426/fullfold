//! 本机图库快照（Truth 文件集合、脱敏条目与库元数据）与落盘应用。
//!
//! 快照只收录 `sync_manifest::is_excluded_path` 之外的 Truth 文件：`item.json` 会被
//! 脱敏为共享文档（剥离设备本地与派生字段），`library.json` 被规范化成虚拟路径
//! `meta/library.json`，墓碑列表规范化为 `meta/tombstones.json`。视频原文件默认
//! 不进入快照（由 `sync_scope.videos` 开关控制），但会记录进 `excluded_video_paths` 供
//! 落盘阶段保护，绝不误删本机视频。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::sync::progress::SkippedOversize;
use crate::sync::protocol::{
    chunk_plan, scan_file, sha256_hex, ProtocolError, Tree, TreeEntry, MAX_FILE_BYTES,
    OBJECT_VERSION,
};
use crate::sync::scope::{find_owner_dir, item_category_from_json, ItemCategory, SyncScope};
use crate::sync::state::SyncError;
use crate::sync_manifest::{is_excluded_path, normalize_rel_path, sha256_file_streaming};
use crate::util::{atomic_write, rfc3339_to_ms};

/// 共享库元数据在树中的虚拟路径。
pub const LIBRARY_META_PATH: &str = "meta/library.json";
/// 删除墓碑在树中的虚拟路径。
pub const TOMBSTONES_META_PATH: &str = "meta/tombstones.json";

/// 快照选项。
#[derive(Debug, Clone)]
pub struct SnapshotOptions {
    /// 同步范围选择（图像/剪藏/视频）；默认图像开、剪藏开、视频关。
    pub scope: SyncScope,
    /// 已知删除墓碑，写入 `meta/tombstones.json`。
    pub tombstones: Vec<ItemTombstone>,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self {
            scope: SyncScope::default(),
            tombstones: Vec::new(),
        }
    }
}

/// 条目字段中必须从共享文档剥离的顶层设备本地 / 派生字段。
pub const DEVICE_LOCAL_ITEM_FIELDS: &[&str] = &[
    "source_path",
    "quiet_doc",
    "video_file",
    "palette",
    "palette_version",
];

/// 一个被同步的条目（项目 `item.json` 脱敏后的共享文档）。
#[derive(Debug, Clone, PartialEq)]
pub struct SharedItem {
    /// 条目稳定 ID（`cap_...`）。
    pub id: String,
    /// `item.json` 相对库根的路径（`YYYY/YYYY-MM/<id>/item.json`）。
    pub path: String,
    /// `updated_at` 解析出的 Unix 毫秒（缺失为 0）。
    pub updated_at_ms: i64,
    /// 条目修订号（缺失为 0）。
    pub rev: u64,
    /// `deleted_at` 非空时为真。
    pub deleted: bool,
    /// 脱敏后的共享 JSON。
    pub json: serde_json::Value,
    /// `json_bytes` 的 SHA-256（小写十六进制）。
    pub json_sha: String,
    /// 规范紧凑 JSON 字节。
    pub json_bytes: Vec<u8>,
}

/// 共享库元数据（虚拟路径 `meta/library.json`）。
///
/// `json` 是外层包装 `{"v":1,"library":{...}}`，内层已移除本机专属的 `revision`
/// 与 `pending_folder_cleanup`，保留 `schema_version`、`id`、`name`、`folders`、
/// `clip_tags`、`gallery_tags`、`tag_styles` 及未知字段。
#[derive(Debug, Clone, PartialEq)]
pub struct SharedLibrary {
    /// 规范全文（外层包装 `{"v":1,"library":{...}}`）。
    pub json: serde_json::Value,
    /// `bytes` 的 SHA-256。
    pub sha: String,
    /// 规范紧凑 JSON 字节。
    pub bytes: Vec<u8>,
}

/// 条目删除墓碑。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemTombstone {
    /// 被删除条目的 ID。
    pub id: String,
    /// 永久删除时间（Unix 毫秒）。
    pub purged_at_ms: i64,
    /// 发起删除的设备 ID。
    #[serde(default)]
    pub device: String,
    /// 已见到该墓碑的设备 ID 列表（规范化为排序去重）。
    #[serde(default)]
    pub seen_by: Vec<String>,
    /// 可选分类（向后兼容旧墓碑；缺省时按 fail-safe 规则处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::sync::scope::ItemCategory>,
}

fn canonical_seen_by(seen_by: &[String]) -> Vec<String> {
    let set: BTreeSet<String> = seen_by
        .iter()
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .collect();
    set.into_iter().collect()
}

/// 规范化墓碑映射：同 ID 合并取最大 `purged_at_ms`、`seen_by` 并集并排序去重。
pub fn canonicalize_tombstones(
    tombstones: impl IntoIterator<Item = ItemTombstone>,
) -> BTreeMap<String, ItemTombstone> {
    let mut out: BTreeMap<String, ItemTombstone> = BTreeMap::new();
    for tombstone in tombstones {
        if tombstone.id.trim().is_empty() {
            continue;
        }
        match out.get_mut(&tombstone.id) {
            Some(existing) => {
                if tombstone.purged_at_ms > existing.purged_at_ms {
                    existing.purged_at_ms = tombstone.purged_at_ms;
                    if !tombstone.device.trim().is_empty() {
                        existing.device = tombstone.device.clone();
                    }
                } else if existing.device.trim().is_empty() && !tombstone.device.trim().is_empty()
                {
                    existing.device = tombstone.device.clone();
                }
                if existing.kind.is_none() {
                    existing.kind = tombstone.kind;
                }
                existing.seen_by.extend(tombstone.seen_by);
                existing.seen_by = canonical_seen_by(&existing.seen_by);
            }
            None => {
                let mut entry = tombstone;
                entry.seen_by = canonical_seen_by(&entry.seen_by);
                out.insert(entry.id.clone(), entry);
            }
        }
    }
    out
}

/// 生成 `meta/tombstones.json` 的规范字节（`{"v":1,"items":[...]}`，按 id 排序）。
pub fn tombstones_doc_bytes(
    tombstones: &BTreeMap<String, ItemTombstone>,
) -> Result<Vec<u8>, SyncError> {
    #[derive(Serialize)]
    struct TombstonesDoc<'a> {
        v: u32,
        items: Vec<&'a ItemTombstone>,
    }
    let doc = TombstonesDoc {
        v: OBJECT_VERSION,
        items: tombstones.values().collect(),
    };
    Ok(serde_json::to_vec(&doc)?)
}

/// 本机图库快照：同一目录重复构建得到字节级一致的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// 非条目、非虚拟元数据的 Truth 资产（相对库根路径 → 树条目）。
    pub assets: BTreeMap<String, TreeEntry>,
    /// 按条目 ID 索引的共享条目。
    pub items: BTreeMap<String, SharedItem>,
    /// 共享库元数据。
    pub library: SharedLibrary,
    /// 按条目 ID 索引的删除墓碑。
    pub tombstones: BTreeMap<String, ItemTombstone>,
    /// 组合后的树对象。
    pub tree: Tree,
    /// 树对象的 SHA-256。
    pub tree_sha: String,
    /// 因视频开关关闭而被排除的视频原文件路径（相对库根）。
    pub excluded_video_paths: BTreeSet<String>,
    /// 因分类未选而被排除的条目 ID（未选 ≠ 删除）。
    pub excluded_item_ids: BTreeSet<String>,
    /// 因分类未选而被排除的条目目录（相对库根）。
    pub excluded_item_dirs: BTreeSet<String>,
    /// 因分类未选而被排除的资产路径（本地保护，绝不误删）。
    pub excluded_scope_paths: BTreeSet<String>,
    /// 条目正文 `*/files/content.md` 的原始字节（供三方正文合并读取与上传新正文）。
    ///
    /// 只收录 `files/content.md` 路径，避免把整库大文件读入内存；与 `assets` 中同
    /// 路径的条目保持 SHA-256 一致。
    pub content_files: BTreeMap<String, Vec<u8>>,
    /// 超过单文件上限（1 GiB）而跳过同步的文件（原路径 + 大小，本地原件保留）。
    pub skipped_oversize: Vec<SkippedOversize>,
}

impl Snapshot {
    /// 扫描图库生成快照（只读，不写任何文件）。
    pub fn from_library(root: &Path, options: &SnapshotOptions) -> Result<Self, SyncError> {
        Self::from_library_with_progress(root, options, &mut |_, _, _| Ok(()))
    }

    /// 带扫描进度回调的快照构建；回调返回错误（如暂停）时立即中止扫描。
    ///
    /// 单个文件超过 1 GiB 时不再中断整库：记录进 `skipped_oversize` 后继续扫描其余文件。
    pub fn from_library_with_progress(
        root: &Path,
        options: &SnapshotOptions,
        on_scan: &mut dyn FnMut(usize, usize, u64) -> Result<(), SyncError>,
    ) -> Result<Self, SyncError> {
        let mut assets: BTreeMap<String, TreeEntry> = BTreeMap::new();
        let mut items: BTreeMap<String, SharedItem> = BTreeMap::new();
        let mut content_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut video_paths: BTreeSet<String> = BTreeSet::new();
        let mut item_dirs: BTreeMap<String, ItemCategory> = BTreeMap::new();
        let mut excluded_item_ids: BTreeSet<String> = BTreeSet::new();
        let mut excluded_item_dirs: BTreeSet<String> = BTreeSet::new();
        let mut excluded_scope_paths: BTreeSet<String> = BTreeSet::new();
        let mut skipped_oversize: Vec<SkippedOversize> = Vec::new();
        let mut items_scanned = 0usize;
        let mut files_scanned = 0usize;
        let mut bytes_scanned = 0u64;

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
        let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
        for entry in walker {
            let entry = entry.map_err(|error| SyncError::Io(error.to_string()))?;
            let file_type = entry.file_type();
            if !file_type.is_file() || file_type.is_symlink() {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                continue;
            };
            let rel = normalize_rel_path(&rel.to_string_lossy());
            if rel.is_empty() || is_excluded_path(&rel) {
                continue;
            }
            files.push((rel, entry.path().to_path_buf()));
        }

        // 先处理条目 item.json，收集视频原文件排除路径。
        let mut asset_files: Vec<(String, std::path::PathBuf)> = Vec::new();
        for (rel, path) in files {
            if rel == LIBRARY_META_PATH || rel == TOMBSTONES_META_PATH {
                continue;
            }
            if path.file_name().and_then(|name| name.to_str()) == Some("item.json") {
                let Some(dir_rel) = rel.strip_suffix("/item.json") else {
                    continue;
                };
                if dir_rel.is_empty() {
                    continue;
                }
                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                    continue;
                };
                let Some(id) = raw.get("id").and_then(|value| value.as_str()) else {
                    continue;
                };
                if id.trim().is_empty() {
                    continue;
                }
                let shared = sanitize_item_json(&raw);
                let updated_at_ms = shared
                    .get("updated_at")
                    .and_then(|value| value.as_str())
                    .and_then(rfc3339_to_ms)
                    .unwrap_or(0);
                let rev = shared
                    .get("rev")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0);
                let deleted = shared
                    .get("deleted_at")
                    .and_then(|value| value.as_str())
                    .is_some_and(|value| !value.trim().is_empty());
                let json_bytes = serde_json::to_vec(&shared)?;
                let json_sha = sha256_hex(&json_bytes);
                let category = item_category_from_json(&raw);
                item_dirs.insert(dir_rel.to_string(), category);
                let unselected = match category {
                    ItemCategory::Image => !options.scope.images,
                    ItemCategory::Clip => !options.scope.clips,
                    ItemCategory::Video => false,
                };
                // 视频原文件引用：条目顶层 video_file 与 videos[].file。
                if let Some(file) = raw.get("video_file").and_then(|v| v.as_str()) {
                    if let Some(video_rel) = resolve_item_relative(dir_rel, file) {
                        video_paths.insert(video_rel);
                    }
                }
                if let Some(videos) = raw.get("videos").and_then(|v| v.as_array()) {
                    for video in videos {
                        if let Some(file) = video.get("file").and_then(|v| v.as_str()) {
                            if let Some(video_rel) = resolve_item_relative(dir_rel, file) {
                                video_paths.insert(video_rel);
                            }
                        }
                    }
                }
                if unselected {
                    excluded_item_ids.insert(id.to_string());
                    excluded_item_dirs.insert(dir_rel.to_string());
                    continue;
                }
                items.insert(
                    id.to_string(),
                    SharedItem {
                        id: id.to_string(),
                        path: rel,
                        updated_at_ms,
                        rev,
                        deleted,
                        json: shared,
                        json_sha,
                        json_bytes,
                    },
                );
                items_scanned += 1;
                on_scan(items_scanned, files_scanned, bytes_scanned)?;
                continue;
            }
            asset_files.push((rel, path));
        }

        let mut excluded_video_paths: BTreeSet<String> = BTreeSet::new();
        if !options.scope.videos {
            for video in &video_paths {
                if !is_excluded_path(video) {
                    excluded_video_paths.insert(video.clone());
                }
            }
        }
        let dir_set: BTreeSet<&str> = item_dirs.keys().map(String::as_str).collect();
        for (rel, path) in asset_files {
            if let Some(owner) = find_owner_dir(&rel, &dir_set) {
                if excluded_item_dirs.contains(owner) {
                    excluded_scope_paths.insert(rel);
                    continue;
                }
            }
            if !options.scope.videos && excluded_video_paths.contains(&rel) {
                excluded_scope_paths.insert(rel);
                continue;
            }
            let meta_size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
            // 超过单文件上限：记录后跳过，绝不中断其余条目扫描/上传。
            if meta_size > MAX_FILE_BYTES {
                skipped_oversize.push(SkippedOversize {
                    path: rel,
                    size: meta_size,
                });
                files_scanned += 1;
                bytes_scanned = bytes_scanned.saturating_add(meta_size);
                on_scan(items_scanned, files_scanned, bytes_scanned)?;
                continue;
            }
            // 正文 content.md 额外保留原始字节供三方合并。
            if rel.ends_with("/files/content.md") {
                let bytes = fs::read(&path)?;
                let sha = sha256_hex(&bytes);
                let size = bytes.len() as u64;
                let scan = match scan_file(&path) {
                    Ok(scan) => scan,
                    Err(ProtocolError::TooLarge { size, .. }) => {
                        skipped_oversize.push(SkippedOversize {
                            path: rel.clone(),
                            size,
                        });
                        files_scanned += 1;
                        bytes_scanned = bytes_scanned.saturating_add(size);
                        on_scan(items_scanned, files_scanned, bytes_scanned)?;
                        continue;
                    }
                    Err(error) => return Err(map_scan_error(&rel, error)),
                };
                let entry = if scan.sha256 == sha && scan.size == size {
                    TreeEntry {
                        path: rel.clone(),
                        sha,
                        size,
                        chunked: scan.plan.chunked,
                    }
                } else {
                    let plan = chunk_plan(size).map_err(|error| map_scan_error(&rel, error))?;
                    TreeEntry {
                        path: rel.clone(),
                        sha,
                        size,
                        chunked: plan.chunked,
                    }
                };
                content_files.insert(rel.clone(), bytes);
                assets.insert(rel.clone(), entry);
                files_scanned += 1;
                bytes_scanned = bytes_scanned.saturating_add(size);
                on_scan(items_scanned, files_scanned, bytes_scanned)?;
                continue;
            }
            let scan = match scan_file(&path) {
                Ok(scan) => scan,
                Err(ProtocolError::TooLarge { size, .. }) => {
                    skipped_oversize.push(SkippedOversize {
                        path: rel,
                        size,
                    });
                    files_scanned += 1;
                    bytes_scanned = bytes_scanned.saturating_add(size);
                    on_scan(items_scanned, files_scanned, bytes_scanned)?;
                    continue;
                }
                Err(error) => return Err(map_scan_error(&rel, error)),
            };
            assets.insert(
                rel.clone(),
                TreeEntry {
                    path: rel,
                    sha: scan.sha256,
                    size: scan.size,
                    chunked: scan.plan.chunked,
                },
            );
            files_scanned += 1;
            bytes_scanned = bytes_scanned.saturating_add(scan.size);
            on_scan(items_scanned, files_scanned, bytes_scanned)?;
        }

        let library = read_shared_library(root)?;
        // 未选分类/未知分类墓碑不进入快照与上传树（状态层由 finish_success 保留）。
        let tombstones = canonicalize_tombstones(
            options
                .tombstones
                .iter()
                .filter(|tombstone| {
                    !crate::sync::scope::tombstone_is_unselected_or_unsafe(
                        tombstone,
                        &options.scope,
                    )
                })
                .cloned(),
        );
        let mut snapshot = Self {
            assets,
            items,
            library,
            tombstones,
            tree: Tree::new(Vec::new())?,
            tree_sha: String::new(),
            excluded_video_paths,
            excluded_item_ids,
            excluded_item_dirs,
            excluded_scope_paths,
            content_files,
            skipped_oversize,
        };
        snapshot.rebuild_tree()?;
        Ok(snapshot)
    }

    /// 按 `assets` + `items` + `meta/library.json` + `meta/tombstones.json` 计算规范树。
    ///
    /// 只读借用当前快照，不克隆条目/资产；供完整性校验在不复制整库的前提下比对树哈希。
    pub(crate) fn compose_tree(&self) -> Result<Tree, SyncError> {
        let mut entries: Vec<TreeEntry> = self.assets.values().cloned().collect();
        for item in self.items.values() {
            entries.push(TreeEntry {
                path: item.path.clone(),
                sha: item.json_sha.clone(),
                size: item.json_bytes.len() as u64,
                chunked: false,
            });
        }
        entries.push(TreeEntry {
            path: LIBRARY_META_PATH.to_string(),
            sha: self.library.sha.clone(),
            size: self.library.bytes.len() as u64,
            chunked: false,
        });
        let tombstone_bytes = tombstones_doc_bytes(&self.tombstones)?;
        entries.push(TreeEntry {
            path: TOMBSTONES_META_PATH.to_string(),
            sha: sha256_hex(&tombstone_bytes),
            size: tombstone_bytes.len() as u64,
            chunked: false,
        });
        Tree::new(entries).map_err(SyncError::from)
    }

    /// 按 `assets` + `items` + `meta/library.json` + `meta/tombstones.json` 重建树。
    pub fn rebuild_tree(&mut self) -> Result<(), SyncError> {
        let tree = self.compose_tree()?;
        self.tree_sha = tree.sha();
        self.tree = tree;
        Ok(())
    }

    /// 取虚拟文件 `meta/tombstones.json` 的规范字节。
    pub fn tombstones_bytes(&self) -> Result<Vec<u8>, SyncError> {
        tombstones_doc_bytes(&self.tombstones)
    }

    /// 取共享库元数据的内层对象（`{"v":1,"library":{...}}` 中的 `library`）。
    pub fn library_inner(&self) -> Result<&serde_json::Map<String, serde_json::Value>, SyncError> {
        self.library
            .json
            .get("library")
            .and_then(|value| value.as_object())
            .ok_or_else(|| SyncError::Invalid("共享库元数据缺少 library 对象".to_string()))
    }
}

fn map_scan_error(rel: &str, error: ProtocolError) -> SyncError {
    match error {
        ProtocolError::TooLarge { size, .. } => SyncError::TooLarge {
            path: rel.to_string(),
            size,
        },
        other => SyncError::Protocol(other),
    }
}

/// 把条目相对路径（如 `files/videos/v1.mp4`）解析为相对库根路径；越界/绝对路径返回 `None`。
pub fn resolve_item_relative(item_dir_rel: &str, raw: &str) -> Option<String> {
    let replaced = raw.trim().replace('\\', "/");
    if replaced.is_empty()
        || replaced.starts_with('/')
        || crate::util::has_windows_drive_prefix(&replaced)
    {
        return None;
    }
    for segment in replaced.split('/') {
        if segment == ".." {
            return None;
        }
    }
    let normalized = normalize_rel_path(&replaced);
    if normalized.is_empty() {
        return None;
    }
    let full = format!(
        "{}/{}",
        normalize_rel_path(item_dir_rel),
        normalized
    );
    (!is_excluded_path(&full)).then_some(full)
}

/// 剥离条目的设备本地与派生字段，保留全部其余字段。
pub fn sanitize_item_json(raw: &serde_json::Value) -> serde_json::Value {
    let Some(source) = raw.as_object() else {
        return raw.clone();
    };
    let mut out = source.clone();
    for field in DEVICE_LOCAL_ITEM_FIELDS {
        out.remove(*field);
    }
    if let Some(serde_json::Value::Array(videos)) = out.get_mut("videos") {
        for video in videos {
            if let Some(object) = video.as_object_mut() {
                object.remove("file");
            }
        }
    }
    serde_json::Value::Object(out)
}

/// 共享库元数据的规范字段顺序（`merge_library` 输出与本地快照必须逐字节一致）。
pub(crate) const CANONICAL_LIBRARY_FIELDS: [&str; 7] = [
    "schema_version",
    "id",
    "name",
    "folders",
    "clip_tags",
    "gallery_tags",
    "tag_styles",
];
/// 仅存于本机 `library.json`、永不进入共享库文档的字段。
pub(crate) const LOCAL_LIBRARY_FIELDS: [&str; 2] = ["revision", "pending_folder_cleanup"];

fn canonical_library_folders(value: Option<&serde_json::Value>) -> Vec<serde_json::Value> {
    let Some(items) = value.and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if seen.insert(crate::sync::merge::element_key(item)) {
            out.push(item.clone());
        }
    }
    out
}

fn canonical_library_tags(value: Option<&serde_json::Value>) -> Vec<serde_json::Value> {
    let Some(items) = value.and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let tags: BTreeSet<String> = items
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect();
    tags.into_iter().map(serde_json::Value::String).collect()
}

fn canonical_library_tag_styles(
    value: Option<&serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    let Some(object) = value.and_then(serde_json::Value::as_object) else {
        return serde_json::Map::new();
    };
    let keys: BTreeSet<&String> = object.keys().collect();
    let mut out = serde_json::Map::new();
    for key in keys {
        out.insert(key.clone(), object[key].clone());
    }
    out
}

/// 按固定规范顺序重建共享库 `library` 对象，保证本地快照与合并输出逐字节一致：
/// `schema_version` → `id` → `name` → `folders` → `clip_tags` → `gallery_tags` →
/// `tag_styles` → 未知 extra（按字典序）。`folders` 按元素键去重保序；标签集合去重
/// 升序；`tag_styles` 键升序；本机专属字段永不进入共享文档。即使启用
/// `serde_json/preserve_order` 也不会随输入键序漂移。
pub(crate) fn canonicalize_shared_library(
    raw: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut inner = serde_json::Map::new();
    inner.insert(
        "schema_version".to_string(),
        raw.get("schema_version")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::from(1)),
    );
    if let Some(id) = raw.get("id") {
        inner.insert("id".to_string(), id.clone());
    }
    if let Some(name) = raw.get("name") {
        inner.insert("name".to_string(), name.clone());
    }
    inner.insert(
        "folders".to_string(),
        serde_json::Value::Array(canonical_library_folders(raw.get("folders"))),
    );
    inner.insert(
        "clip_tags".to_string(),
        serde_json::Value::Array(canonical_library_tags(raw.get("clip_tags"))),
    );
    inner.insert(
        "gallery_tags".to_string(),
        serde_json::Value::Array(canonical_library_tags(raw.get("gallery_tags"))),
    );
    inner.insert(
        "tag_styles".to_string(),
        serde_json::Value::Object(canonical_library_tag_styles(raw.get("tag_styles"))),
    );
    let extra_keys: BTreeSet<&String> = raw
        .keys()
        .filter(|key| {
            !CANONICAL_LIBRARY_FIELDS.contains(&key.as_str())
                && !LOCAL_LIBRARY_FIELDS.contains(&key.as_str())
        })
        .collect();
    for key in extra_keys {
        inner.insert(key.clone(), raw[key].clone());
    }
    inner
}

/// 从原始 `library.json` 生成共享库文档（移除 `revision` 与 `pending_folder_cleanup`）。
fn read_shared_library(root: &Path) -> Result<SharedLibrary, SyncError> {
    let path = crate::meta_dir(root).join("library.json");
    let bytes = fs::read(&path).map_err(|_| {
        SyncError::Core("图库缺少 library.json，无法生成同步快照".to_string())
    })?;
    let raw: serde_json::Value = serde_json::from_slice(&bytes)?;
    let Some(object) = raw.as_object() else {
        return Err(SyncError::Invalid("library.json 不是 JSON 对象".to_string()));
    };
    if let Some(version) = object.get("schema_version").and_then(|v| v.as_u64()) {
        if version > 1 {
            return Err(SyncError::Core(format!(
                "library.json 的 schema_version={version} 高于当前支持的 1"
            )));
        }
    }
    let id = object
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| SyncError::Invalid("library.json 缺少 id".to_string()))?;
    let name = object
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| SyncError::Invalid("library.json 缺少 name".to_string()))?;
    // 规范化输入后按统一 canonical 顺序重建：未知 extra 与 tag_styles 位置必须与
    // `merge_library` 逐字节一致（启用 `serde_json/preserve_order` 时尤其关键）。
    let mut raw = serde_json::Map::new();
    for (key, value) in object {
        if LOCAL_LIBRARY_FIELDS.contains(&key.as_str()) {
            continue;
        }
        raw.insert(key.clone(), value.clone());
    }
    raw.insert(
        "schema_version".to_string(),
        serde_json::Value::from(
            object
                .get("schema_version")
                .and_then(|v| v.as_u64())
                .unwrap_or(1),
        ),
    );
    raw.insert("id".to_string(), serde_json::Value::String(id.to_string()));
    raw.insert(
        "name".to_string(),
        serde_json::Value::String(name.to_string()),
    );
    let inner = canonicalize_shared_library(&raw);
    let doc = serde_json::json!({
        "v": OBJECT_VERSION,
        "library": serde_json::Value::Object(inner),
    });
    let bytes = serde_json::to_vec(&doc)?;
    let sha = sha256_hex(&bytes);
    Ok(SharedLibrary {
        json: doc,
        sha,
        bytes,
    })
}

/// 落盘应用报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// 实际写入的资产文件数。
    pub written_assets: usize,
    /// 实际删除的本地资产文件数。
    pub deleted_assets: usize,
    /// 实际写入的 `item.json` 数。
    pub written_items: usize,
    /// 实际删除的本地条目目录数。
    pub removed_items: usize,
    /// 共享库元数据是否写回更新。
    pub library_updated: bool,
}

fn validate_rel_for_fs(rel: &str) -> Result<(), SyncError> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || crate::util::has_windows_drive_prefix(rel)
    {
        return Err(SyncError::Invalid(format!("非法相对路径：{rel}")));
    }
    for segment in rel.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(SyncError::Invalid(format!("非法相对路径：{rel}")));
        }
    }
    if is_excluded_path(rel) {
        return Err(SyncError::Invalid(format!("路径受保护不可写：{rel}")));
    }
    Ok(())
}

fn item_dir_rel(item: &SharedItem) -> Result<String, SyncError> {
    let dir = item
        .path
        .strip_suffix("/item.json")
        .ok_or_else(|| SyncError::Invalid(format!("条目路径非法：{}", item.path)))?;
    if dir.is_empty() {
        return Err(SyncError::Invalid(format!("条目路径非法：{}", item.path)));
    }
    validate_rel_for_fs(dir)?;
    Ok(dir.to_string())
}

fn file_matches_entry(path: &Path, entry: &TreeEntry) -> Result<bool, SyncError> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    if !meta.is_file() || meta.len() != entry.size {
        return Ok(false);
    }
    let (_, sha) =
        sha256_file_streaming(path, 0).map_err(|error| SyncError::Io(error.to_string()))?;
    Ok(sha == entry.sha)
}

fn prune_empty_parents(root: &Path, mut dir: PathBuf) {
    while dir != root && dir.starts_with(root) {
        if fs::remove_dir(&dir).is_err() {
            break;
        }
        let Some(parent) = dir.parent() else {
            break;
        };
        dir = parent.to_path_buf();
    }
}

fn preserve_device_local_fields(
    target: &mut serde_json::Value,
    local: Option<&serde_json::Value>,
) {
    let Some(local_obj) = local.and_then(|v| v.as_object()) else {
        return;
    };
    let Some(target_obj) = target.as_object_mut() else {
        return;
    };
    for field in DEVICE_LOCAL_ITEM_FIELDS {
        if let Some(value) = local_obj.get(*field) {
            if !value.is_null() {
                target_obj.insert((*field).to_string(), value.clone());
            }
        }
    }
    // 视频本地文件槽位按视频 ID 保留。
    let local_files: BTreeMap<String, String> = local_obj
        .get("videos")
        .and_then(|v| v.as_array())
        .map(|videos| {
            videos
                .iter()
                .filter_map(|video| {
                    let id = video.get("id")?.as_str()?;
                    let file = video.get("file")?.as_str()?;
                    (!file.trim().is_empty()).then(|| (id.to_string(), file.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    if local_files.is_empty() {
        return;
    }
    if let Some(serde_json::Value::Array(videos)) = target_obj.get_mut("videos") {
        for video in videos {
            let Some(object) = video.as_object_mut() else {
                continue;
            };
            let Some(id) = object.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            if let Some(file) = local_files.get(id) {
                object.insert("file".to_string(), serde_json::Value::String(file.clone()));
            }
        }
    }
}

fn read_json_file(path: &Path) -> Option<serde_json::Value> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn apply_shared_library(
    root: &Path,
    target: &SharedLibrary,
) -> Result<bool, SyncError> {
    let meta = crate::meta_dir(root);
    let path = meta.join("library.json");
    if !path.is_file() {
        return Err(SyncError::Core(
            "图库缺少 library.json，无法应用库元数据".to_string(),
        ));
    }
    let inner = target
        .json
        .get("library")
        .and_then(|v| v.as_object())
        .ok_or_else(|| SyncError::Invalid("目标库元数据缺少 library 对象".to_string()))?;
    let folders: Vec<crate::model::FolderRecord> = serde_json::from_value(
        inner
            .get("folders")
            .cloned()
            .unwrap_or(serde_json::Value::Array(Vec::new())),
    )?;
    let clip_tags: Vec<String> = serde_json::from_value(
        inner
            .get("clip_tags")
            .cloned()
            .unwrap_or(serde_json::Value::Array(Vec::new())),
    )?;
    let gallery_tags: Vec<String> = serde_json::from_value(
        inner
            .get("gallery_tags")
            .cloned()
            .unwrap_or(serde_json::Value::Array(Vec::new())),
    )?;
    let tag_styles_raw: BTreeMap<String, crate::icon_style::TagStyleRecord> = serde_json::from_value(
        inner
            .get("tag_styles")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new())),
    )?;
    let tag_styles = crate::icon_style::migrate_tag_styles(&tag_styles_raw);
    let name: String = serde_json::from_value(
        inner
            .get("name")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::String(String::new())),
    )?;
    // 共享文档中的未知字段（未来版本字段）并入本地 extra；本机专属字段绝不写入。
    const KNOWN_SHARED_KEYS: &[&str] = &[
        "schema_version",
        "id",
        "name",
        "folders",
        "clip_tags",
        "gallery_tags",
        "tag_styles",
    ];
    let target_extra: serde_json::Map<String, serde_json::Value> = inner
        .iter()
        .filter(|(key, _)| {
            !KNOWN_SHARED_KEYS.contains(&key.as_str())
                && key.as_str() != "revision"
                && key.as_str() != "pending_folder_cleanup"
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();

    let txn = crate::library_txn::LibraryTxn::begin(&path)?;
    let mut seen = crate::model::read_library(&path)?;
    let mut merged_extra = seen.extra.clone();
    for (key, value) in &target_extra {
        merged_extra.insert(key.clone(), value.clone());
    }
    let changed = seen.name != name
        || seen.folders != folders
        || seen.clip_tags != clip_tags
        || seen.gallery_tags != gallery_tags
        || seen.tag_styles != tag_styles
        || seen.extra != merged_extra;
    if !changed {
        return Ok(false);
    }
    txn.update(&mut seen, |_, next| {
        next.name = name.clone();
        next.folders = folders.clone();
        next.clip_tags = clip_tags.clone();
        next.gallery_tags = gallery_tags.clone();
        next.tag_styles = tag_styles.clone();
        next.extra = merged_extra.clone();
        Ok(())
    })?;
    Ok(true)
}

fn move_path_entry(src: &Path, dst: &Path) -> Result<(), SyncError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if src.is_dir() {
        crate::util::move_dir(src, dst)?;
        return Ok(());
    }
    if fs::rename(src, dst).is_err() {
        fs::copy(src, dst)?;
        fs::remove_file(src)?;
    }
    Ok(())
}

/// 把已存在的旧条目目录内容并入已存在的目标目录（不覆盖目标已有文件，跳过顶层 item.json）。
fn merge_dir_into(src: &Path, dst: &Path, skip_root_item_json: bool) -> Result<(), SyncError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip_root_item_json && name == "item.json" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let is_dir = entry.file_type()?.is_dir();
        if is_dir {
            if !to.exists() {
                move_path_entry(&from, &to)?;
            } else if to.is_dir() {
                merge_dir_into(&from, &to, false)?;
            }
            // 目标同名非目录：保留目标，旧目录残留稍后随旧根目录清理。
        } else if !to.exists() {
            move_path_entry(&from, &to)?;
        }
    }
    Ok(())
}

fn remap_live_path(path: &str, remapped: &[(String, String)]) -> String {
    for (old, new) in remapped {
        if path == old {
            return new.clone();
        }
        if let Some(rest) = path.strip_prefix(old).and_then(|rest| rest.strip_prefix('/')) {
            return format!("{new}/{rest}");
        }
    }
    path.to_string()
}

/// 把目标快照落盘到本地图库。
///
/// - 资产：本地缺失或 SHA 不同的路径调用 `fetch(entry, &dest_path)`；`target` 中
///   不存在但 `local.assets` 中存在的路径删除本地文件；`local.excluded_video_paths`
///   与 `target.excluded_video_paths` 内的路径、`.fullfold/` 与未在 `local.assets`
///   中的本机文件永不被删除。
/// - 条目：按稳定 ID 匹配本地目录；路径变化时在资产写入之前先迁移旧目录（目标目录
///   已存在时把旧目录内容并入并清理旧目录），用目标共享字段替换并保留本地设备本地
///   字段（`source_path`、`quiet_doc`、`video_file`、`palette`、`palette_version`、
///   `videos[].file`），原子写回且不触发 touch；本地有而目标没有的条目先核对
///   `item.json.id` 匹配再删除整个条目目录。
/// - 库元数据：与磁盘 `library.json` 共享字段不同时经 `LibraryTxn` 写回；目标共享
///   文档中的未知字段并入 `extra`，保留 `pending_folder_cleanup` 与 `revision` 递增规则。
/// - 幂等：同一 `target` 重复应用不产生额外变化。
pub fn apply_to_library(
    root: &Path,
    target: &Snapshot,
    local: &Snapshot,
    fetch: &mut dyn FnMut(&TreeEntry, &Path) -> Result<(), SyncError>,
) -> Result<ApplyReport, SyncError> {
    fs::create_dir_all(root)?;
    let mut report = ApplyReport::default();

    // ---------------- 条目目录迁移与条目写入（必须先于资产写入） ----------------
    // 资产写循环会提前创建目标目录；若条目路径变化，必须先把旧目录迁到目标路径并读取
    // 本地 item.json，否则目标目录先被资产创建会导致 rename 永不执行、设备本地字段丢失
    // 与旧目录资产误删。
    let local_dirs: BTreeMap<String, String> = local
        .items
        .values()
        .filter_map(|item| item_dir_rel(item).ok().map(|dir| (item.id.clone(), dir)))
        .collect();
    let mut remapped_dirs: Vec<(String, String)> = Vec::new();
    for (id, target_item) in &target.items {
        let target_dir_rel = item_dir_rel(target_item)?;
        let target_dir = root.join(&target_dir_rel);
        let mut local_value: Option<serde_json::Value> = None;
        if let Some(local_dir_rel) = local_dirs.get(id) {
            if local_dir_rel != &target_dir_rel {
                let old_dir = root.join(local_dir_rel);
                if old_dir.is_dir() {
                    local_value = read_json_file(&old_dir.join("item.json"));
                    if !target_dir.exists() {
                        move_path_entry(&old_dir, &target_dir)?;
                    } else {
                        merge_dir_into(&old_dir, &target_dir, true)?;
                        fs::remove_dir_all(&old_dir)?;
                        if let Some(parent) = old_dir.parent() {
                            prune_empty_parents(root, parent.to_path_buf());
                        }
                    }
                    remapped_dirs.push((local_dir_rel.clone(), target_dir_rel.clone()));
                } else if target_dir.is_dir() {
                    local_value = read_json_file(&target_dir.join("item.json"));
                }
            } else if target_dir.is_dir() {
                local_value = read_json_file(&target_dir.join("item.json"));
            }
        } else if target_dir.is_dir() {
            local_value = read_json_file(&target_dir.join("item.json"));
        }
        let mut merged = target_item.json.clone();
        preserve_device_local_fields(&mut merged, local_value.as_ref());
        let bytes = serde_json::to_vec(&merged)?;
        let item_path = target_dir.join("item.json");
        let existing = fs::read(&item_path).ok();
        if existing.as_deref() != Some(bytes.as_slice()) {
            fs::create_dir_all(&target_dir)?;
            atomic_write(&item_path, &bytes)?;
            report.written_items += 1;
        }
    }

    // ---------------- 资产写入 ----------------
    for (path, entry) in &target.assets {
        validate_rel_for_fs(path)?;
        let dest = root.join(path);
        let unchanged_local = local.assets.get(path).is_some_and(|local_entry| {
            local_entry.sha == entry.sha
                && local_entry.size == entry.size
                && local_entry.chunked == entry.chunked
        });
        if unchanged_local && dest.is_file() {
            continue;
        }
        if file_matches_entry(&dest, entry)? {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fetch(entry, &dest)?;
        if !dest.is_file() {
            return Err(SyncError::Io(format!(
                "资产下载未落盘：{}",
                entry.path
            )));
        }
        report.written_assets += 1;
    }

    // ---------------- 资产删除 ----------------
    for path in local.assets.keys() {
        let live_path = remap_live_path(path, &remapped_dirs);
        if target.assets.contains_key(path) || target.assets.contains_key(&live_path) {
            continue;
        }
        if local.excluded_video_paths.contains(path)
            || target.excluded_video_paths.contains(path)
            || local.excluded_video_paths.contains(&live_path)
            || target.excluded_video_paths.contains(&live_path)
            || local.excluded_scope_paths.contains(path)
            || target.excluded_scope_paths.contains(path)
            || local.excluded_scope_paths.contains(&live_path)
            || target.excluded_scope_paths.contains(&live_path)
        {
            continue;
        }
        if is_excluded_path(path) || is_excluded_path(&live_path) {
            continue;
        }
        validate_rel_for_fs(&live_path)?;
        let dest = root.join(&live_path);
        if dest.is_file() {
            fs::remove_file(&dest)?;
            report.deleted_assets += 1;
            if let Some(parent) = dest.parent() {
                prune_empty_parents(root, parent.to_path_buf());
            }
        }
    }

    // ---------------- 条目删除 ----------------
    for (id, local_item) in &local.items {
        if target.items.contains_key(id) {
            continue;
        }
        let dir_rel = item_dir_rel(local_item)?;
        let dir = root.join(&dir_rel);
        if !dir.is_dir() {
            continue;
        }
        // 先确认磁盘上的 item.json.id 确实匹配，绝不删错目录。
        let Some(value) = read_json_file(&dir.join("item.json")) else {
            continue;
        };
        if value.get("id").and_then(|v| v.as_str()) != Some(id.as_str()) {
            continue;
        }
        fs::remove_dir_all(&dir)?;
        report.removed_items += 1;
        if let Some(parent) = dir.parent() {
            prune_empty_parents(root, parent.to_path_buf());
        }
    }

    // ---------------- 库元数据 ----------------
    report.library_updated = apply_shared_library(root, &target.library)?;

    Ok(report)
}
