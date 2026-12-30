//! 批量导入执行层：多层文件夹递归导入与 Eagle 全量迁入。
//!
//! 统一走「流式复制 → 边读边算 SHA-256 → 内容去重 → 原子发布」：绝不整文件 `fs::read`
//! 媒体原件，原始文件只读打开，取消不整批回滚已成功项。

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use walkdir::WalkDir;

use super::*;
use crate::eagle_library::{EagleFolderNode, EagleLibrary};
use crate::folder_import::{
    EagleImportOptions, EagleScan, FolderImportOptions, FolderScan, MigrationPhase,
    MigrationProgress, MigrationReport, cloud_placeholder_reason, friendly_core_reason,
    friendly_io_reason, is_junk_name, is_known_unsupported_ext, is_supported_media_ext, push_issue,
    scan_folder, stream_copy_and_hash,
};

const MAX_SVG_BYTES: u64 = 64 * 1024 * 1024;

impl Fullfold {
    /// 只读预检本地文件夹：统计文件/体积/重复项预估与目标磁盘空间（不写盘）。
    pub fn scan_folder_import(
        &self,
        source_root: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<FolderScan> {
        let existing = self.db()?.active_sha256_set()?;
        scan_folder(source_root, &existing, &self.root, cancel, progress)
    }

    /// 只读预检 Eagle 图库：解析可见文件夹/素材元数据并流式估算重复项（绝不写 Eagle 库）。
    pub fn scan_eagle_import(
        &self,
        library_root: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<EagleScan> {
        let existing = self.db()?.active_sha256_set()?;
        crate::eagle_migration::scan_eagle_library(
            library_root,
            &existing,
            &self.root,
            cancel,
            progress,
        )
    }

    /// 多层文件夹导入：保留相对目录层级（幂等复用同名文件夹），内容 SHA-256 去重。
    pub fn import_folder_tree(
        &self,
        options: &FolderImportOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(MigrationProgress),
    ) -> Result<MigrationReport> {
        self.ensure_writable()?;
        let started = Instant::now();
        let mut report = MigrationReport {
            result_dir: self.root.clone(),
            ..Default::default()
        };
        let mut planner = FolderPlanner::new(ScopeFilter::Gallery, options.target_parent.clone());
        let mut tasks: Vec<FolderTask> = Vec::new();
        let mut walk_failed = 0usize;
        let root_meta = fs::symlink_metadata(&options.source_root).map_err(|_| {
            CoreError::NotFound("源文件夹不存在或不可访问".to_string())
        })?;
        if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
            return Err(CoreError::NotFound(
                "源路径不是普通文件夹（符号链接不受支持）".to_string(),
            ));
        }
        let walker = WalkDir::new(&options.source_root)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 {
                    return true;
                }
                !is_junk_name(&entry.file_name().to_string_lossy())
            });
        for entry in walker {
            if cancel.load(Ordering::Relaxed) {
                report.canceled = true;
                report.elapsed_ms = started.elapsed().as_millis() as u64;
                return Ok(report);
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    walk_failed += 1;
                    push_issue(
                        &mut report.issues,
                        "",
                        format!("无法访问目录或文件：{}", friendly_io_reason(&std::io::Error::other(error.to_string()))),
                    );
                    continue;
                }
            };
            let file_type = entry.file_type();
            if file_type.is_symlink() || !file_type.is_file() {
                continue;
            }
            let path = entry.path().to_path_buf();
            let filename = entry.file_name().to_string_lossy().to_string();
            let rel = path
                .strip_prefix(&options.source_root)
                .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| filename.clone());
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) => {
                    report.failed += 1;
                    push_issue(&mut report.issues, rel, friendly_io_reason(&error));
                    continue;
                }
            };
            if let Some(reason) = cloud_placeholder_reason(&path, &meta) {
                report.skipped_unsupported += 1;
                push_issue(&mut report.issues, rel, reason);
                continue;
            }
            let ext = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if is_known_unsupported_ext(&ext) {
                report.skipped_unsupported += 1;
                push_issue(&mut report.issues, rel, format!("格式不支持（.{ext}）"));
                continue;
            }
            if !is_supported_media_ext(&ext) {
                report.skipped_unsupported += 1;
                let reason = if ext.is_empty() {
                    "不支持的文件类型".to_string()
                } else {
                    format!("不支持的文件类型（.{ext}）")
                };
                push_issue(&mut report.issues, rel, reason);
                continue;
            }
            let folder_names = if options.preserve_folders {
                Path::new(&rel)
                    .parent()
                    .map(|parent| {
                        parent
                            .components()
                            .filter_map(|part| match part {
                                std::path::Component::Normal(part) => {
                                    Some(part.to_string_lossy().to_string())
                                }
                                _ => None,
                            })
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            tasks.push(FolderTask {
                source: path,
                filename,
                rel,
                folder_names,
            });
        }
        report.failed += walk_failed;
        let total = tasks.len();
        for (index, task) in tasks.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                report.canceled = true;
                break;
            }
            let incoming = IncomingMedia {
                source: task.source,
                filename: task.filename,
                title_if_any: None,
                tags: Vec::new(),
                note: None,
                source_url: None,
                rating: 0,
                folder_target: FolderTarget::Names(task.folder_names),
                skip_duplicates: options.skip_duplicates,
                video_width: 0,
                video_height: 0,
                duration_ms: 0,
            };
            match self.import_streaming(incoming, &mut planner, cancel) {
                Ok(StreamOutcome::Imported(id)) => {
                    report.imported += 1;
                    report.imported_ids.push(id);
                }
                Ok(StreamOutcome::Duplicate) => report.skipped_duplicates += 1,
                Ok(StreamOutcome::Canceled) => {
                    report.canceled = true;
                }
                Err(error) => match &error {
                    CoreError::Unsupported(message) if is_gentle_skip(message) => {
                        report.skipped_unsupported += 1;
                        push_issue(&mut report.issues, task.rel.clone(), message.clone());
                    }
                    _ => {
                        report.failed += 1;
                        push_issue(&mut report.issues, task.rel.clone(), friendly_core_reason(&error));
                    }
                },
            }
            progress(MigrationProgress {
                phase: MigrationPhase::Copying,
                done: index + 1,
                total,
                current: task.rel,
                imported: report.imported,
                skipped_duplicates: report.skipped_duplicates,
                failed: report.failed + report.skipped_unsupported,
                canceling: cancel.load(Ordering::Relaxed),
            });
            if report.canceled {
                break;
            }
        }
        report.folders_created = planner.created;
        if !report.canceled {
            progress(MigrationProgress {
                phase: MigrationPhase::Done,
                done: report.imported + report.skipped_duplicates + report.failed + report.skipped_unsupported,
                total: total,
                current: String::new(),
                imported: report.imported,
                skipped_duplicates: report.skipped_duplicates,
                failed: report.failed + report.skipped_unsupported,
                canceling: false,
            });
        }
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(report)
    }

    /// Eagle 一键全量迁入：原件流式复制 + 标签/备注/来源链接/评分/文件夹树保留，原库只读。
    pub fn import_eagle_library(
        &self,
        options: &EagleImportOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(MigrationProgress),
    ) -> Result<MigrationReport> {
        self.ensure_writable()?;
        let started = Instant::now();
        let mut report = MigrationReport {
            result_dir: self.root.clone(),
            ..Default::default()
        };
        let library = EagleLibrary::open(&options.library_root)?;
        let mut load_progress = |p: &crate::eagle_library::EagleLoadProgress| {
            let keep_going = !cancel.load(Ordering::Relaxed);
            if keep_going {
                progress(MigrationProgress {
                    phase: MigrationPhase::Scanning,
                    done: p.scanned,
                    total: 0,
                    current: String::new(),
                    imported: 0,
                    skipped_duplicates: 0,
                    failed: 0,
                    canceling: false,
                });
            }
            keep_going
        };
        let catalog = match library.load_catalog_with_progress(&mut load_progress) {
            Ok(catalog) => catalog,
            Err(CoreError::Canceled) => {
                report.canceled = true;
                report.elapsed_ms = started.elapsed().as_millis() as u64;
                return Ok(report);
            }
            Err(error) => return Err(error),
        };
        let stats = catalog.stats();
        report.skipped_deleted = stats.skipped_deleted;
        if !options.skip_deleted && stats.skipped_deleted > 0 {
            // 当前目录模型只暴露可见素材；如需包含回收站需单独扩展读取，这里保持默认跳过。
            report.skipped_deleted = stats.skipped_deleted;
        }
        if stats.skipped_unsupported > 0 {
            report.skipped_unsupported += stats.skipped_unsupported;
        }
        let root_name = options
            .root_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| catalog.info().name.clone());
        let mut planner = FolderPlanner::new(ScopeFilter::Gallery, options.target_parent.clone());
        let root_folder = planner
            .resolve(self, &[root_name.clone()])?
            .ok_or_else(|| CoreError::Unsupported("Eagle 根文件夹名为空".to_string()))?;
        let mut folder_map: HashMap<String, FolderId> = HashMap::new();
        let mut path_names = vec![root_name];
        map_eagle_folders(
            self,
            &mut planner,
            catalog.folders(),
            &mut path_names,
            &mut folder_map,
        )?;
        let assets = catalog.assets();
        let total = assets.len();
        for (index, asset) in assets.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                report.canceled = true;
                break;
            }
            let name = asset
                .folder_paths
                .first()
                .cloned()
                .unwrap_or_else(|| asset.name.clone());
            let Some(source) = asset.original_path.clone() else {
                report.skipped_unsupported += 1;
                push_issue(&mut report.issues, asset.name.clone(), "原图缺失或未下载");
                progress(MigrationProgress {
                    phase: MigrationPhase::Copying,
                    done: index + 1,
                    total,
                    current: name,
                    imported: report.imported,
                    skipped_duplicates: report.skipped_duplicates,
                    failed: report.failed + report.skipped_unsupported,
                    canceling: false,
                });
                continue;
            };
            let mut mapped_folders: Vec<FolderId> = Vec::new();
            for folder_id in &asset.folder_ids {
                if let Some(id) = folder_map.get(folder_id) {
                    if !mapped_folders.contains(id) {
                        mapped_folders.push(id.clone());
                    }
                }
            }
            if mapped_folders.is_empty() {
                mapped_folders.push(root_folder.clone());
            }
            let incoming = IncomingMedia {
                source,
                filename: asset.original_filename.clone(),
                title_if_any: Some(asset.name.clone()).filter(|title| !title.trim().is_empty()),
                tags: asset.tags.clone(),
                note: Some(asset.annotation.clone()).filter(|note| !note.trim().is_empty()),
                source_url: asset.url.clone(),
                rating: asset.star.min(5),
                folder_target: FolderTarget::Ids(mapped_folders),
                skip_duplicates: options.skip_duplicates,
                video_width: asset.width,
                video_height: asset.height,
                duration_ms: 0,
            };
            match self.import_streaming(incoming, &mut planner, cancel) {
                Ok(StreamOutcome::Imported(id)) => {
                    report.imported += 1;
                    report.imported_ids.push(id);
                }
                Ok(StreamOutcome::Duplicate) => report.skipped_duplicates += 1,
                Ok(StreamOutcome::Canceled) => report.canceled = true,
                Err(error) => match &error {
                    CoreError::Unsupported(message) if is_gentle_skip(message) => {
                        report.skipped_unsupported += 1;
                        push_issue(&mut report.issues, asset.name.clone(), message.clone());
                    }
                    _ => {
                        report.failed += 1;
                        push_issue(
                            &mut report.issues,
                            asset.name.clone(),
                            friendly_core_reason(&error),
                        );
                    }
                },
            }
            progress(MigrationProgress {
                phase: MigrationPhase::Copying,
                done: index + 1,
                total,
                current: name,
                imported: report.imported,
                skipped_duplicates: report.skipped_duplicates,
                failed: report.failed + report.skipped_unsupported,
                canceling: cancel.load(Ordering::Relaxed),
            });
            if report.canceled {
                break;
            }
        }
        report.folders_created = planner.created;
        if !report.canceled {
            progress(MigrationProgress {
                phase: MigrationPhase::Done,
                done: total,
                total,
                current: String::new(),
                imported: report.imported,
                skipped_duplicates: report.skipped_duplicates,
                failed: report.failed + report.skipped_unsupported,
                canceling: false,
            });
        }
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(report)
    }
}

fn is_gentle_skip(message: &str) -> bool {
    message.contains("云端占位")
        || message.contains("格式不支持")
        || message.contains("暂不支持")
        || message.contains("不支持的文件类型")
        || message.contains("文件为空")
}

/// 递归把 Eagle 可见文件夹树映射到 Fullfold 嵌套文件夹（挂在 Eagle 根目录下）。
fn map_eagle_folders(
    backend: &Fullfold,
    planner: &mut FolderPlanner,
    nodes: &[EagleFolderNode],
    path_names: &mut Vec<String>,
    map: &mut HashMap<String, FolderId>,
) -> Result<()> {
    for node in nodes {
        path_names.push(node.name.clone());
        if let Some(id) = planner.resolve(backend, path_names)? {
            map.insert(node.id.clone(), id);
        }
        map_eagle_folders(backend, planner, &node.children, path_names, map)?;
        path_names.pop();
    }
    Ok(())
}

struct FolderTask {
    source: PathBuf,
    filename: String,
    rel: String,
    folder_names: Vec<String>,
}

/// 批量导入期间按路径幂等解析/创建文件夹（同名兄弟复用，不重复建）。
struct FolderPlanner {
    scope: ScopeFilter,
    base_parent: Option<FolderId>,
    cache: HashMap<(Option<FolderId>, String), FolderId>,
    created: usize,
}

impl FolderPlanner {
    fn new(scope: ScopeFilter, base_parent: Option<FolderId>) -> Self {
        Self {
            scope,
            base_parent,
            cache: HashMap::new(),
            created: 0,
        }
    }

    fn resolve(&mut self, backend: &Fullfold, names: &[String]) -> Result<Option<FolderId>> {
        let mut parent = self.base_parent.clone();
        for raw in names {
            let name = normalize_folder_segment(raw);
            if name.is_empty() {
                continue;
            }
            let key = (parent.clone(), name.clone());
            let id = if let Some(found) = self.cache.get(&key) {
                found.clone()
            } else {
                let existing = {
                    let lib = backend.lib()?;
                    lib.folders
                        .iter()
                        .filter(|folder| {
                            folder.deleted_at.is_none()
                                && folder.scope == self.scope
                                && folder.parent == parent
                                && folder.name == name
                        })
                        .map(|folder| folder.id.clone())
                        .next()
                };
                match existing {
                    Some(id) => id,
                    None => {
                        let folder = backend.create_folder_in(&name, parent.as_ref(), self.scope)?;
                        self.created += 1;
                        folder.id
                    }
                }
            };
            self.cache.insert(key, id.clone());
            parent = Some(id);
        }
        Ok(parent)
    }
}

fn normalize_folder_segment(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed.chars().take(128).collect::<String>().trim().to_string()
}

enum FolderTarget {
    Names(Vec<String>),
    Ids(Vec<FolderId>),
}

struct IncomingMedia {
    source: PathBuf,
    filename: String,
    title_if_any: Option<String>,
    tags: Vec<String>,
    note: Option<String>,
    source_url: Option<String>,
    rating: u8,
    folder_target: FolderTarget,
    skip_duplicates: bool,
    video_width: u32,
    video_height: u32,
    duration_ms: u64,
}

enum StreamOutcome {
    Imported(ItemId),
    Duplicate,
    Canceled,
}

struct DecodedImage {
    ext: &'static str,
    width: u32,
    height: u32,
    palette: Vec<String>,
    render_png: Option<Vec<u8>>,
}

impl Fullfold {
    fn resolve_folder_target(
        &self,
        target: &FolderTarget,
        planner: &mut FolderPlanner,
    ) -> Result<Vec<FolderId>> {
        match target {
            FolderTarget::Ids(ids) => Ok(ids.clone()),
            FolderTarget::Names(names) => Ok(planner
                .resolve(self, names)?
                .into_iter()
                .collect::<Vec<FolderId>>()),
        }
    }

    fn merge_duplicate_metadata(
        &self,
        existing_id: &str,
        incoming: &IncomingMedia,
        folders: &[FolderId],
    ) -> Result<()> {
        if incoming.skip_duplicates {
            return Ok(());
        }
        let located = self.locate(existing_id)?;
        if located.trashed {
            return Ok(());
        }
        let mut item = read_item_json(&located.dir)?;
        let mut changed = false;
        for folder in folders {
            if !item.folders.contains(folder) {
                item.folders.push(folder.clone());
                changed = true;
            }
        }
        for tag in normalize_tags(&incoming.tags) {
            if !item.tags.contains(&tag) {
                item.tags.push(tag);
                changed = true;
            }
        }
        if item.note.trim().is_empty() {
            if let Some(note) = &incoming.note {
                if !note.trim().is_empty() {
                    item.note = note.clone();
                    changed = true;
                }
            }
        }
        if item.source_url.is_none() {
            if let Some(url) = &incoming.source_url {
                item.source_url = Some(url.clone());
                changed = true;
            }
        }
        if item.rating == 0 && incoming.rating > 0 {
            item.rating = incoming.rating.min(5);
            changed = true;
        }
        if changed {
            let was_dirty = self.mark_dirty()?;
            write_item_json(&located.dir, &item)?;
            self.db()?.update_fields(&item, false)?;
            self.finish_mutation(was_dirty)?;
        }
        Ok(())
    }

    fn import_streaming(
        &self,
        incoming: IncomingMedia,
        planner: &mut FolderPlanner,
        cancel: &AtomicBool,
    ) -> Result<StreamOutcome> {
        if cancel.load(Ordering::Relaxed) {
            return Ok(StreamOutcome::Canceled);
        }
        let source = incoming.source.clone();
        let filename = incoming.filename.clone();
        let ext_raw = Path::new(&filename)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if is_known_unsupported_ext(&ext_raw) {
            return Err(CoreError::Unsupported(format!("格式不支持（.{ext_raw}）")));
        }
        let source_meta = fs::symlink_metadata(&source)?;
        if source_meta.file_type().is_symlink() || !source_meta.file_type().is_file() {
            return Err(CoreError::Unsupported("不是普通文件".to_string()));
        }
        if let Some(reason) = cloud_placeholder_reason(&source, &source_meta) {
            return Err(CoreError::Unsupported(reason.to_string()));
        }
        if source_meta.len() == 0 {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }
        let source_mtime = mtime_ms(&source);
        let added_at = now_ms();
        let id = new_id("cap");
        let staged = StagedItem::new(&self.meta_dir, &id, "migration-import")?;
        let staging = staged.payload().to_path_buf();
        fs::create_dir_all(staging.join("files"))?;
        let temp_copy = staging.join("files").join("incoming.part");
        let (bytes, sha256) = match stream_copy_and_hash(&source, &temp_copy, cancel) {
            Ok(value) => value,
            Err(CoreError::Canceled) => return Ok(StreamOutcome::Canceled),
            Err(error) => return Err(error),
        };
        if bytes == 0 {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }
        // 先做一次无锁重复探测：重复项无需解码，也不必创建文件夹。
        let existing_before = { self.db()?.find_by_sha(&sha256)? };
        if let Some(existing) = existing_before {
            // 文件夹解析可能创建目录并获取写锁；必须在获取本次条目写锁之前完成。
            let folders = if incoming.skip_duplicates {
                Vec::new()
            } else {
                self.resolve_folder_target(&incoming.folder_target, planner)?
            };
            let _guard = self.write_guard()?;
            self.merge_duplicate_metadata(&existing, &incoming, &folders)?;
            return Ok(StreamOutcome::Duplicate);
        }
        let is_video = crate::quiet_gallery::is_video_ext(&ext_raw);
        let final_ext: String;
        let mut width = incoming.video_width;
        let mut height = incoming.video_height;
        let mut palette_colors: Vec<String> = Vec::new();
        let mut render_png: Option<Vec<u8>> = None;
        if is_video {
            final_ext = ext_raw.clone();
            let target = staging.join("files").join(format!("original.{final_ext}"));
            fs::rename(&temp_copy, &target)?;
            set_mtime(&target, source_mtime);
        } else {
            if !is_supported_media_ext(&ext_raw) {
                return Err(CoreError::Unsupported(format!("不支持的文件类型（.{ext_raw}）")));
            }
            let decoded = decode_staged_image(&temp_copy, &ext_raw)?;
            final_ext = decoded.ext.to_string();
            width = decoded.width;
            height = decoded.height;
            palette_colors = decoded.palette;
            render_png = decoded.render_png;
            let target = staging.join("files").join(format!("original.{final_ext}"));
            fs::rename(&temp_copy, &target)?;
            set_mtime(&target, source_mtime);
            if let Some(png) = &render_png {
                atomic_write(&staging.join("files").join("render.png"), png)?;
            }
        }
        // 文件夹创建走独立写事务，必须在持有本次条目写锁之前完成。
        let folders = self.resolve_folder_target(&incoming.folder_target, planner)?;
        let title = incoming
            .title_if_any
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| title_from(&filename, "未命名"));
        let note = incoming.note.clone().unwrap_or_default();
        let tags = normalize_tags(&incoming.tags);
        let rating = incoming.rating.min(5);
        let source_path = Some(source.display().to_string());
        let final_dir = item_dir(&self.root, added_at, &id);
        let guard = self.write_guard()?;
        let existing_after = { self.db()?.find_by_sha(&sha256)? };
        if let Some(existing) = existing_after {
            self.merge_duplicate_metadata(&existing, &incoming, &folders)?;
            drop(guard);
            return Ok(StreamOutcome::Duplicate);
        }
        let item = if is_video {
            let video_rel = format!("files/original.{final_ext}");
            let cover: Option<String> = None;
            ItemJson {
                schema_version: crate::model::VIDEO_ITEM_SCHEMA_VERSION,
                id: id.clone(),
                title,
                note,
                tags,
                folders,
                favorite: false,
                kind: ItemKind::Video,
                status: ItemStatus::Inbox,
                added_at: ms_to_rfc3339(added_at),
                original_filename: filename,
                ext: final_ext.clone(),
                bytes,
                width,
                height,
                sha256: sha256.clone(),
                palette: palette_colors,
                palette_version: palette::VERSION,
                source_path,
                source_url: incoming.source_url.clone(),
                source_open_url: None,
                author: None,
                published_at: None,
                excerpt: None,
                reading_min: 0,
                duration_ms: incoming.duration_ms,
                platform: None,
                media_url: None,
                expected_bytes: None,
                video_file: Some(video_rel.clone()),
                videos: vec![ItemVideo {
                    id: "v0".to_string(),
                    source_key: None,
                    page_url: String::new(),
                    media_url: None,
                    platform: String::new(),
                    poster: cover.clone(),
                    file: Some(video_rel.clone()),
                    duration_ms: incoming.duration_ms,
                    width,
                    height,
                    bytes,
                    content_sha256: Some(sha256.clone()),
                    content_bytes: Some(bytes),
                    expected_bytes: None,
                    is_gif: false,
                }],
                cover,
                cover_derived: false,
                inline_images: Vec::new(),
                image_widths: std::collections::BTreeMap::new(),
                site_icon: None,
                author_avatar: None,
                render: None,
                read: true,
                read_progress: 0.0,
                highlights: Vec::new(),
                image_notes: Vec::new(),
                video_notes: Vec::new(),
                failed_images: Vec::new(),
                failed_images_dismissed: false,
                deleted_at: None,
                exif: None,
                quiet_doc: None,
                rating,
                sources: Vec::new(),
                template: None,
                is_live_photo: false,
                live_photo_video: None,
                updated_at: None,
                rev: 0,
                chat: None,
                extra: Default::default(),
            }
        } else {
            ItemJson {
                schema_version: crate::model::ITEM_SCHEMA_VERSION,
                id: id.clone(),
                title,
                note,
                tags,
                folders,
                favorite: false,
                kind: ItemKind::Image,
                status: ItemStatus::Inbox,
                added_at: ms_to_rfc3339(added_at),
                original_filename: filename,
                ext: final_ext.clone(),
                bytes,
                width,
                height,
                sha256: sha256.clone(),
                palette: palette_colors,
                palette_version: palette::VERSION,
                source_path,
                source_url: incoming.source_url.clone(),
                source_open_url: None,
                author: None,
                published_at: None,
                excerpt: None,
                reading_min: 0,
                duration_ms: 0,
                platform: None,
                media_url: None,
                expected_bytes: None,
                video_file: None,
                videos: Vec::new(),
                cover: None,
                cover_derived: false,
                inline_images: Vec::new(),
                image_widths: std::collections::BTreeMap::new(),
                site_icon: None,
                author_avatar: None,
                render: render_png.as_ref().map(|_| "files/render.png".to_string()),
                read: true,
                read_progress: 0.0,
                highlights: Vec::new(),
                image_notes: Vec::new(),
                video_notes: Vec::new(),
                failed_images: Vec::new(),
                failed_images_dismissed: false,
                deleted_at: None,
                exif: None,
                quiet_doc: None,
                rating,
                sources: Vec::new(),
                template: None,
                is_live_photo: false,
                live_photo_video: None,
                updated_at: None,
                rev: 0,
                chat: None,
                extra: Default::default(),
            }
        };
        let was_dirty = self.mark_dirty()?;
        let mut moved = false;
        let result = (|| -> Result<()> {
            let mut item = item;
            crate::model::scrub_public_item_fields(&mut item);
            write_item_json(&staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            staged.publish(&final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.finish_mutation(was_dirty)?;
                drop(guard);
                Ok(StreamOutcome::Imported(id))
            }
            Err(error) => {
                if moved {
                    let _ = fs::remove_dir_all(&final_dir);
                }
                let _ = self.finish_mutation(was_dirty);
                drop(guard);
                Err(error)
            }
        }
    }
}

fn read_file_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.len() > max_bytes {
        return Err(CoreError::Unsupported("文件过大，无法处理".to_string()));
    }
    let file = File::open(path)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(CoreError::Unsupported("文件过大，无法处理".to_string()));
    }
    Ok(bytes)
}

fn decode_staged_image(path: &Path, ext: &str) -> Result<DecodedImage> {
    let mut header = vec![0u8; 64 * 1024];
    let mut file = File::open(path)?;
    let mut filled = 0usize;
    while filled < header.len() {
        let read = file.read(&mut header[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    header.truncate(filled);
    if render::is_modern_unsupported(&header, ext) {
        return Err(CoreError::Unsupported(render::MODERN_UNSUPPORTED_MESSAGE.to_string()));
    }
    let looks_svg = ext.eq_ignore_ascii_case("svg")
        || (image::guess_format(&header).is_err() && render::looks_like_svg(&header));
    if looks_svg {
        let bytes = read_file_capped(path, MAX_SVG_BYTES)?;
        let raster = render::rasterize_svg(&bytes)
            .map_err(|_| CoreError::Corrupt("图片解码失败".to_string()))?;
        return Ok(DecodedImage {
            ext: "svg",
            width: raster.width,
            height: raster.height,
            palette: raster.palette,
            render_png: Some(raster.png),
        });
    }
    let format = image::guess_format(&header)
        .map_err(|_| CoreError::Corrupt("图片解码失败".to_string()))?;
    let final_ext = format_ext(format)
        .ok_or_else(|| CoreError::Unsupported(format!("暂不支持 {format:?} 格式")))?;
    let reader = image::ImageReader::open(path)?
        .with_guessed_format()
        .map_err(|_| CoreError::Corrupt("图片解码失败".to_string()))?;
    let decoded = reader
        .decode()
        .map_err(|_| CoreError::Corrupt("图片解码失败".to_string()))?;
    let orientation = meta::orientation(path);
    let image = meta::apply_orientation(decoded, orientation);
    let width = image.width();
    let height = image.height();
    let palette = palette::extract(&image);
    let render_png = if render::needs_render(final_ext) {
        Some(render::render_image(&image)?.png)
    } else {
        None
    };
    Ok(DecodedImage {
        ext: final_ext,
        width,
        height,
        palette,
        render_png,
    })
}
