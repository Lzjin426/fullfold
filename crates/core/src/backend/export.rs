//! 整库无锁定导出执行层：临时目录组装 → manifest / checksums → 原子改名落盘。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::Serialize;
use walkdir::WalkDir;

use super::*;
use crate::api::{Highlight, ImageNote, VideoNote};
use crate::folder_import::{
    MigrationIssue, MigrationPhase, MigrationProgress, ScanFolderLine, available_disk_space,
    friendly_io_reason, is_junk_name, push_issue,
};
use crate::library_export::{
    EXPORT_MARKDOWN_DIR, EXPORT_README_NAME, ExportScan, LibraryExportOptions,
    LibraryExportReport, MarkdownLinks, export_item_rel_dir, export_readme,
    render_markdown_document, sanitize_path_segment, short_id8, valid_export_item_id,
};
use crate::model::{FolderRecord, ItemJson, LibraryJson};
use crate::sync_manifest::{self, CHECKSUMS_FILE_NAME, MANIFEST_FILE_NAME, PathClass, SyncEntry};
use crate::util::{hex_lower, rfc3339_to_ms};

#[derive(Serialize)]
struct ExportGenerator {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct ExportLibraryInfo {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct ExportOptionsEcho {
    markdown: bool,
    redact_local_paths: bool,
    zip: bool,
}

#[derive(Serialize)]
struct ExportStats {
    items: usize,
    images: usize,
    articles: usize,
    videos: usize,
    folders: usize,
    tags: usize,
    files: usize,
    bytes: u64,
    markdown_files: usize,
}

#[derive(Serialize)]
struct ExportFolder {
    id: String,
    name: String,
    parent: Option<String>,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<crate::icon_style::IconSpec>,
}

#[derive(Serialize)]
struct ManifestItem {
    id: String,
    kind: &'static str,
    title: String,
    added_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_at: Option<String>,
    rev: u64,
    original_filename: String,
    ext: String,
    bytes: u64,
    width: u32,
    height: u32,
    sha256: String,
    tags: Vec<String>,
    folder_ids: Vec<String>,
    folder_paths: Vec<String>,
    rating: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exif: Option<crate::model::ItemExif>,
    #[serde(skip_serializing_if = "Option::is_none")]
    excerpt: Option<String>,
    note: String,
    highlights: Vec<Highlight>,
    image_notes: Vec<ImageNote>,
    video_notes: Vec<VideoNote>,
    is_live_photo: bool,
    duration_ms: u64,
    library_dir: String,
    item_json: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    markdown_path: Option<String>,
    files: Vec<String>,
}

#[derive(Serialize)]
struct ExportManifest {
    schema: &'static str,
    export_complete: bool,
    exported_at: String,
    generator: ExportGenerator,
    library: ExportLibraryInfo,
    options: ExportOptionsEcho,
    stats: ExportStats,
    folders: Vec<ExportFolder>,
    tags: Vec<String>,
    tag_styles: BTreeMap<String, serde_json::Value>,
    items: Vec<ManifestItem>,
    files: Vec<SyncEntry>,
    warnings: Vec<String>,
}

struct ExportItem {
    json: ItemJson,
    dir: PathBuf,
    added_at_ms: i64,
}

impl Fullfold {
    fn export_items(&self) -> Result<(LibraryJson, Vec<ExportItem>, Vec<String>)> {
        let library = read_library(&self.library_path)?;
        let scanned = index::scan(&self.root);
        let mut warnings = Vec::new();
        if scanned.failed > 0 {
            warnings.push(format!("有 {} 个条目读取失败，未包含在导出包中", scanned.failed));
        }
        let mut items = Vec::with_capacity(scanned.items.len());
        for scanned_item in scanned.items {
            if scanned_item.trashed || scanned_item.item.deleted_at.is_some() {
                continue;
            }
            let dir_name = scanned_item
                .dir
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if !valid_export_item_id(&scanned_item.item.id) || dir_name != scanned_item.item.id {
                warnings.push(format!(
                    "条目 {} 的 ID 非法或与目录不一致，已跳过",
                    scanned_item.item.id
                ));
                continue;
            }
            let Some(added_at_ms) = rfc3339_to_ms(&scanned_item.item.added_at) else {
                warnings.push(format!("条目 {} 的 added_at 无效，已跳过", scanned_item.item.id));
                continue;
            };
            let dir = scanned_item.dir;
            if !dir.is_dir() {
                warnings.push(format!("条目 {} 的目录缺失，已跳过", scanned_item.item.id));
                continue;
            }
            items.push(ExportItem {
                json: scanned_item.item,
                dir,
                added_at_ms,
            });
        }
        items.sort_by(|a, b| {
            a.added_at_ms
                .cmp(&b.added_at_ms)
                .then_with(|| a.json.id.cmp(&b.json.id))
        });
        Ok((library, items, warnings))
    }

    /// 只读预检整库导出：活跃条目数、预计文件数/体积与目标磁盘空间。
    pub fn scan_library_export(&self, dest: &Path, markdown: bool) -> Result<ExportScan> {
        let (library, items, warnings) = self.export_items()?;
        let mut issues: Vec<MigrationIssue> = warnings
            .into_iter()
            .map(|reason| MigrationIssue {
                name: String::new(),
                reason,
            })
            .collect();
        let mut per_folder: BTreeMap<String, usize> = BTreeMap::new();
        for item in &items {
            let segments = primary_folder_segments(&library, &item.json);
            let key = if segments.is_empty() {
                String::new()
            } else {
                segments.join(" / ")
            };
            *per_folder.entry(key).or_insert(0) += 1;
        }
        let (total_files, total_bytes, required_bytes) =
            estimate_export_requirement(&items, markdown);
        let mut folders: Vec<ScanFolderLine> = per_folder
            .into_iter()
            .map(|(name, count)| ScanFolderLine { name, count })
            .collect();
        if folders.is_empty() {
            folders.push(ScanFolderLine {
                name: String::new(),
                count: 0,
            });
        }
        let free_bytes = available_disk_space(dest);
        let insufficient_space = export_space_shortfall(required_bytes, free_bytes).is_some();
        if let Some(reason) = target_conflict_reason(dest) {
            push_issue(&mut issues, "", reason);
        }
        Ok(ExportScan {
            folders,
            items: items.len(),
            total_files,
            total_bytes,
            issues,
            free_bytes,
            required_bytes,
            insufficient_space,
        })
    }

    /// 整库无锁定导出：输出 `library/`、`markdown/`、`manifest.json`、`checksums.sha256`、`README.md`。
    pub fn export_library(
        &self,
        dest: &Path,
        options: &LibraryExportOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(MigrationProgress),
    ) -> Result<LibraryExportReport> {
        let started = Instant::now();
        let mut issues: Vec<MigrationIssue> = Vec::new();
        if let Some(reason) = target_conflict_reason(dest) {
            return Err(CoreError::Unsupported(reason));
        }
        let (library, items, warnings) = self.export_items()?;
        for warning in warnings {
            push_issue(&mut issues, "", warning);
        }
        // 写入临时目录前再次校验磁盘空间，避免 UI 预检被绕过时落盘到一半才失败。
        let (_, _, required_bytes) = estimate_export_requirement(&items, options.markdown);
        ensure_export_disk_space(required_bytes, available_disk_space(dest))?;
        let (final_dir, temp_dir, replace_empty_dir) = prepare_export_paths(dest)?;
        let cleanup_temp = |dir: &Path| {
            let _ = fs::remove_dir_all(dir);
        };
        let total_items = items.len();
        let fail = |temp: &Path, error: CoreError| -> CoreError {
            cleanup_temp(temp);
            error
        };
        // ---------- 1. 原始无损层 + item.json（脱敏） ----------
        let mut manifest_items: Vec<ManifestItem> = Vec::with_capacity(total_items);
        let mut markdown_files = 0usize;
        for (index, item) in items.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                cleanup_temp(&temp_dir);
                return Ok(canceled_export_report(final_dir, started, issues));
            }
            progress(MigrationProgress {
                phase: MigrationPhase::Copying,
                done: index,
                total: total_items,
                current: item.json.title.clone(),
                imported: index,
                skipped_duplicates: 0,
                failed: 0,
                canceling: false,
            });
            let item_rel_dir = export_item_rel_dir(item.added_at_ms, &item.json.id);
            let export_dir = temp_dir.join(&item_rel_dir);
            if let Err(error) = fs::create_dir_all(&export_dir) {
                return Err(fail(&temp_dir, error.into()));
            }
            let mut file_rels: Vec<String> = Vec::new();
            match copy_item_tree(&item.dir, &export_dir, cancel, &mut file_rels) {
                Ok(()) => {}
                Err(CoreError::Canceled) => {
                    cleanup_temp(&temp_dir);
                    return Ok(canceled_export_report(final_dir, started, issues));
                }
                Err(error) => return Err(fail(&temp_dir, error)),
            }
            // 统一公开投影：导出 item.json 与 manifest.json 必须共享同一份脱敏副本；
            // 清空私有 source_open_url 并递归清洗全部公开/嵌套字段，绝不修改库内原记录。
            let mut sanitized = crate::model::public_item_projection(&item.json);
            if options.redact_local_paths {
                sanitized.source_path = None;
                sanitized.quiet_doc = None;
            }
            let mut bytes = serde_json::to_vec_pretty(&sanitized)
                .map_err(|error| fail(&temp_dir, CoreError::Corrupt(format!("item.json 序列化失败：{error}"))))?;
            bytes.push(b'\n');
            let item_json_rel = format!("{item_rel_dir}/item.json");
            if let Err(error) = atomic_write(&temp_dir.join(&item_json_rel), &bytes) {
                return Err(fail(&temp_dir, error));
            }
            file_rels.push(item_json_rel.clone());
            file_rels.sort();
            file_rels.dedup();
            let folder_paths: Vec<String> = sanitized
                .folders
                .iter()
                .filter_map(|id| folder_display_path(&library, id))
                .collect();
            let markdown_rel = if options.markdown {
                let body = if sanitized.kind == ItemKind::Article {
                    match fs::read_to_string(item.dir.join("files").join("content.md")) {
                        Ok(text) => Some(text),
                        Err(error) => {
                            push_issue(
                                &mut issues,
                                format!("{}#{}", item_rel_dir, sanitized.id),
                                format!("正文读取失败：{}", friendly_io_reason(&error)),
                            );
                            None
                        }
                    }
                } else {
                    None
                };
                let links = markdown_links(item);
                let (md_rel, md_dir_rel) = build_markdown_path(&library, &sanitized);
                let document =
                    render_markdown_document(&sanitized, body.as_deref(), &links, &md_dir_rel);
                let md_abs = temp_dir.join(&md_rel);
                if let Some(parent) = md_abs.parent() {
                    if let Err(error) = fs::create_dir_all(parent) {
                        return Err(fail(&temp_dir, error.into()));
                    }
                }
                if let Err(error) = fs::write(&md_abs, document.as_bytes()) {
                    return Err(fail(&temp_dir, error.into()));
                }
                markdown_files += 1;
                Some(md_rel)
            } else {
                None
            };
            let export_files: Vec<String> = file_rels
                .iter()
                .map(|rel| format!("{item_rel_dir}/{rel}"))
                .collect();
            manifest_items.push(ManifestItem {
                id: sanitized.id.clone(),
                kind: sanitized.kind.as_json(),
                title: sanitized.title.clone(),
                added_at: sanitized.added_at.clone(),
                updated_at: sanitized.updated_at.clone(),
                rev: sanitized.rev,
                original_filename: sanitized.original_filename.clone(),
                ext: sanitized.ext.clone(),
                bytes: sanitized.bytes,
                width: sanitized.width,
                height: sanitized.height,
                sha256: sanitized.sha256.clone(),
                tags: normalize_tags(&sanitized.tags),
                folder_ids: sanitized.folders.clone(),
                folder_paths,
                rating: sanitized.rating.min(5),
                source_url: sanitized.source_url.clone(),
                author: sanitized.author.clone(),
                published_at: sanitized.published_at.clone(),
                exif: sanitized.exif.clone(),
                excerpt: sanitized.excerpt.clone(),
                note: sanitized.note.clone(),
                highlights: sanitized.highlights.clone(),
                image_notes: sanitized.image_notes.clone(),
                video_notes: sanitized.video_notes.clone(),
                is_live_photo: sanitized.is_live_photo,
                duration_ms: sanitized.duration_ms,
                library_dir: item_rel_dir.clone(),
                item_json: item_json_rel,
                markdown_path: markdown_rel,
                files: export_files,
            });
        }
        progress(MigrationProgress {
            phase: MigrationPhase::Metadata,
            done: total_items,
            total: total_items,
            current: String::new(),
            imported: total_items,
            skipped_duplicates: 0,
            failed: 0,
            canceling: false,
        });
        // ---------- 2. README ----------
        let readme = export_readme(&crate::article::scrub_share_token_urls_in_text(
            library.name.trim(),
        ));
        if let Err(error) = fs::write(temp_dir.join(EXPORT_README_NAME), readme.as_bytes()) {
            return Err(fail(&temp_dir, error.into()));
        }
        // ---------- 3. 清单内容文件（复用同步清单扫描，确定性排序 + 完整 SHA-256） ----------
        let content_entries = match sync_manifest::scan_tree_cancellable(&temp_dir, cancel) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                cleanup_temp(&temp_dir);
                return Ok(canceled_export_report(final_dir, started, issues));
            }
            Err(error) => return Err(fail(&temp_dir, CoreError::Io(error))),
        };
        let images = items.iter().filter(|i| i.json.kind == ItemKind::Image).count();
        let articles = items.iter().filter(|i| i.json.kind == ItemKind::Article).count();
        let videos = items.iter().filter(|i| i.json.kind == ItemKind::Video).count();
        let folders = export_folders(&library);
        let tags = library_tags(&library, &items);
        let mut tag_styles: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        for (name, record) in &library.tag_styles {
            if !record.is_active() {
                continue;
            }
            let Ok(mut value) = serde_json::to_value(record) else {
                continue;
            };
            scrub_json_value_strings(&mut value);
            tag_styles.insert(
                crate::article::scrub_share_token_urls_in_text(name),
                value,
            );
        }
        let content_bytes: u64 = content_entries.iter().map(|entry| entry.bytes).sum();
        let manifest = ExportManifest {
            schema: sync_manifest::EXPORT_SCHEMA,
            export_complete: true,
            exported_at: ms_to_rfc3339(now_ms()),
            generator: ExportGenerator {
                name: "Fullfold",
                version: env!("CARGO_PKG_VERSION"),
            },
            library: ExportLibraryInfo {
                id: library.id.clone(),
                name: crate::article::scrub_share_token_urls_in_text(&library.name),
            },
            options: ExportOptionsEcho {
                markdown: options.markdown,
                redact_local_paths: options.redact_local_paths,
                zip: options.zip,
            },
            stats: ExportStats {
                items: total_items,
                images,
                articles,
                videos,
                folders: folders.len(),
                tags: tags.len(),
                files: content_entries.len() + 2,
                bytes: content_bytes,
                markdown_files,
            },
            folders,
            tags,
            tag_styles,
            items: manifest_items,
            files: content_entries,
            warnings: issues.iter().map(|issue| issue.reason.clone()).collect(),
        };
        let manifest_bytes = match serde_json::to_vec_pretty(&manifest) {
            Ok(mut bytes) => {
                bytes.push(b'\n');
                bytes
            }
            Err(error) => {
                return Err(fail(
                    &temp_dir,
                    CoreError::Corrupt(format!("manifest.json 序列化失败：{error}")),
                ));
            }
        };
        if let Err(error) = fs::write(temp_dir.join(MANIFEST_FILE_NAME), &manifest_bytes) {
            return Err(fail(&temp_dir, error.into()));
        }
        // ---------- 4. checksums.sha256（覆盖除自身外的全部最终文件） ----------
        progress(MigrationProgress {
            phase: MigrationPhase::Verifying,
            done: 0,
            total: 1,
            current: String::new(),
            imported: total_items,
            skipped_duplicates: 0,
            failed: 0,
            canceling: false,
        });
        let final_entries = match sync_manifest::scan_tree_cancellable(&temp_dir, cancel) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                cleanup_temp(&temp_dir);
                return Ok(canceled_export_report(final_dir, started, issues));
            }
            Err(error) => return Err(fail(&temp_dir, CoreError::Io(error))),
        };
        let checksums = sync_manifest::checksums_text(&final_entries);
        if let Err(error) = fs::write(temp_dir.join(CHECKSUMS_FILE_NAME), checksums.as_bytes()) {
            return Err(fail(&temp_dir, error.into()));
        }
        let total_files = final_entries.len() + 1;
        let total_bytes: u64 = final_entries.iter().map(|entry| entry.bytes).sum::<u64>()
            + checksums.len() as u64;
        // ---------- 5. 可选 ZIP ----------
        let mut zip_final: Option<PathBuf> = None;
        let mut zip_temp: Option<PathBuf> = None;
        if options.zip {
            progress(MigrationProgress {
                phase: MigrationPhase::Packaging,
                done: 0,
                total: 1,
                current: String::new(),
                imported: total_items,
                skipped_duplicates: 0,
                failed: 0,
                canceling: false,
            });
            let zip_entry = SyncEntry {
                path: CHECKSUMS_FILE_NAME.to_string(),
                class: PathClass::Truth,
                bytes: checksums.len() as u64,
                sha256: hex_lower(&Sha256::digest(checksums.as_bytes())),
            };
            let mut zip_entries = final_entries.clone();
            zip_entries.push(zip_entry);
            sync_manifest::sort_entries(&mut zip_entries);
            let target_zip = sibling_zip_path(&final_dir);
            if target_zip.exists() {
                return Err(fail(
                    &temp_dir,
                    CoreError::Locked(format!("ZIP 目标已存在：{}", target_zip.display())),
                ));
            }
            let tmp_zip = sibling_zip_path(&temp_dir);
            if let Err(error) =
                crate::zip_store::write_zip_from_dir(&temp_dir, &zip_entries, &tmp_zip)
            {
                let _ = fs::remove_file(&tmp_zip);
                return Err(fail(&temp_dir, CoreError::Io(std::io::Error::other(error))));
            }
            zip_temp = Some(tmp_zip);
            zip_final = Some(target_zip);
        }
        if cancel.load(Ordering::Relaxed) {
            cleanup_temp(&temp_dir);
            if let Some(tmp) = &zip_temp {
                let _ = fs::remove_file(tmp);
            }
            return Ok(canceled_export_report(final_dir, started, issues));
        }
        // ---------- 6. 原子改名落盘 ----------
        if replace_empty_dir && final_dir.exists() {
            if let Err(error) = fs::remove_dir(&final_dir) {
                cleanup_temp(&temp_dir);
                if let Some(tmp) = &zip_temp {
                    let _ = fs::remove_file(tmp);
                }
                return Err(error.into());
            }
        }
        if let Err(error) = fs::rename(&temp_dir, &final_dir) {
            cleanup_temp(&temp_dir);
            if let Some(tmp) = &zip_temp {
                let _ = fs::remove_file(tmp);
            }
            return Err(error.into());
        }
        let zip_path = if let (Some(tmp), Some(target)) = (zip_temp, zip_final) {
            if let Err(error) = fs::rename(&tmp, &target) {
                let _ = fs::remove_file(&tmp);
                return Err(error.into());
            }
            Some(target)
        } else {
            None
        };
        progress(MigrationProgress {
            phase: MigrationPhase::Done,
            done: total_items,
            total: total_items,
            current: String::new(),
            imported: total_items,
            skipped_duplicates: 0,
            failed: 0,
            canceling: false,
        });
        Ok(LibraryExportReport {
            output_dir: final_dir,
            zip_path,
            items: total_items,
            files: total_files,
            bytes: total_bytes,
            markdown_files,
            checksums_written: true,
            canceled: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
            issues,
        })
    }
}

fn estimate_export_requirement(items: &[ExportItem], markdown: bool) -> (usize, u64, u64) {
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for item in items {
        let (files, bytes) = count_item_export_files(&item.dir);
        total_files += files.saturating_sub(1); // 原 item.json 由脱敏副本替代
        total_bytes = total_bytes.saturating_add(bytes);
        total_files += 1; // 脱敏 item.json
        if markdown {
            total_files += 1;
            total_bytes = total_bytes.saturating_add(2048);
        }
    }
    // README + manifest + checksums。
    total_files += 3;
    total_bytes = total_bytes.saturating_add(64 * 1024);
    let required_bytes = total_bytes.saturating_add(16 * 1024 * 1024);
    (total_files, total_bytes, required_bytes)
}

fn export_space_shortfall(required_bytes: u64, free_bytes: Option<u64>) -> Option<String> {
    let free = free_bytes?;
    (free < required_bytes).then(|| {
        format!(
            "目标磁盘空间不足：需要 {required_bytes} 字节，可用 {free} 字节。请清理空间后重试。"
        )
    })
}

fn ensure_export_disk_space(required_bytes: u64, free_bytes: Option<u64>) -> Result<()> {
    match export_space_shortfall(required_bytes, free_bytes) {
        Some(reason) => Err(CoreError::Unsupported(reason)),
        None => Ok(()),
    }
}

fn canceled_export_report(
    output_dir: PathBuf,
    started: Instant,
    issues: Vec<MigrationIssue>,
) -> LibraryExportReport {
    LibraryExportReport {
        output_dir,
        canceled: true,
        elapsed_ms: started.elapsed().as_millis() as u64,
        issues,
        ..Default::default()
    }
}

fn target_conflict_reason(dest: &Path) -> Option<String> {
    match fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Some("目标路径是符号链接，已拒绝写入".to_string())
        }
        Ok(meta) if !meta.is_dir() => Some("目标路径不是文件夹".to_string()),
        _ => None,
    }
}

fn prepare_export_paths(dest: &Path) -> Result<(PathBuf, PathBuf, bool)> {
    let dest_exists = dest.exists();
    let (final_dir, replace_empty_dir) = if dest_exists {
        let mut entries = fs::read_dir(dest)?;
        if entries.next().is_none() {
            (dest.to_path_buf(), true)
        } else {
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
            let mut candidate = dest.join(format!("Fullfold-导出-{stamp}"));
            let mut suffix = 2u32;
            while candidate.exists() {
                candidate = dest.join(format!("Fullfold-导出-{stamp}-{suffix}"));
                suffix += 1;
            }
            (candidate, false)
        }
    } else {
        (dest.to_path_buf(), false)
    };
    let parent = final_dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&parent)?;
    let temp_name = format!(
        ".{}.tmp-{}",
        final_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("export"),
        new_id("exp")
    );
    let temp_dir = parent.join(temp_name);
    fs::create_dir_all(&temp_dir)?;
    Ok((final_dir, temp_dir, replace_empty_dir))
}

fn sibling_zip_path(dir: &Path) -> PathBuf {
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("export");
    dir.with_file_name(format!("{name}.zip"))
}

fn count_item_export_files(dir: &Path) -> (usize, u64) {
    let mut files = 1usize; // item.json
    let mut bytes = fs::metadata(dir.join("item.json")).map(|m| m.len()).unwrap_or(0);
    for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() || entry.file_type().is_symlink() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(dir) else {
            continue;
        };
        let rel = sync_manifest::normalize_rel_path(&rel.to_string_lossy());
        if rel == "item.json" || sync_manifest::is_excluded_path(&rel) {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if is_junk_name(&name) {
            continue;
        }
        files += 1;
        bytes = bytes.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
    }
    (files, bytes)
}

fn copy_stream_no_hash(source: &Path, dest: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut reader = File::open(source)?;
    let mut writer = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dest)?;
    let mut buf = vec![0u8; sync_manifest::STREAM_BUFFER_BYTES];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::Canceled);
        }
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buf[..read])?;
    }
    Ok(())
}

fn scrub_json_value_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            *text = crate::article::scrub_share_token_urls_in_text(text);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scrub_json_value_strings(item);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values_mut() {
                scrub_json_value_strings(item);
            }
        }
        _ => {}
    }
}

fn copy_item_tree(
    src_dir: &Path,
    export_dir: &Path,
    cancel: &AtomicBool,
    files: &mut Vec<String>,
) -> Result<()> {
    for entry in WalkDir::new(src_dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
    {
        let entry = entry.map_err(|error| {
            CoreError::Io(std::io::Error::other(format!("遍历条目目录失败：{error}")))
        })?;
        let file_type = entry.file_type();
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(src_dir) else {
            continue;
        };
        let rel = sync_manifest::normalize_rel_path(&rel.to_string_lossy());
        if rel.is_empty() || rel == "item.json" || sync_manifest::is_excluded_path(&rel) {
            continue;
        }
        if rel
            .split('/')
            .any(|part| is_junk_name(part))
        {
            continue;
        }
        let target = export_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        copy_stream_no_hash(entry.path(), &target, cancel)?;
        // 导出副本兜底：文本/版本文件不设大小/NUL 阈值；UTF-8/UTF-16 按原编码清洗写回。
        scrub_export_file(&target, &rel)?;
        files.push(rel);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportTextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

fn decode_utf16_text(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| {
            if little_endian {
                u16::from_le_bytes([chunk[0], chunk[1]])
            } else {
                u16::from_be_bytes([chunk[0], chunk[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn looks_like_utf16(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 4 || bytes.len() % 2 != 0 {
        return None;
    }
    let mut even_zero = 0usize;
    let mut odd_zero = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == 0 {
            if index % 2 == 0 {
                even_zero += 1;
            } else {
                odd_zero += 1;
            }
        }
    }
    let pairs = bytes.len() / 2;
    if odd_zero * 8 > pairs {
        Some(true)
    } else if even_zero * 8 > pairs {
        Some(false)
    } else {
        None
    }
}

fn decode_export_text(bytes: &[u8]) -> (String, ExportTextEncoding) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (
            String::from_utf8_lossy(&bytes[3..]).into_owned(),
            ExportTextEncoding::Utf8Bom,
        );
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (
            decode_utf16_text(&bytes[2..], true),
            ExportTextEncoding::Utf16Le,
        );
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (
            decode_utf16_text(&bytes[2..], false),
            ExportTextEncoding::Utf16Be,
        );
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_string(), ExportTextEncoding::Utf8);
    }
    if let Some(little) = looks_like_utf16(bytes) {
        return (
            decode_utf16_text(bytes, little),
            if little {
                ExportTextEncoding::Utf16Le
            } else {
                ExportTextEncoding::Utf16Be
            },
        );
    }
    (
        String::from_utf8_lossy(bytes).into_owned(),
        ExportTextEncoding::Utf8,
    )
}

fn encode_export_text(text: &str, encoding: ExportTextEncoding) -> Vec<u8> {
    match encoding {
        ExportTextEncoding::Utf8 => text.as_bytes().to_vec(),
        ExportTextEncoding::Utf8Bom => {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend_from_slice(text.as_bytes());
            out
        }
        ExportTextEncoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out
        }
        ExportTextEncoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            out
        }
    }
}

fn is_known_export_text(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower.starts_with("versions/") || lower == "files/content.md" || lower == "files/snapshot.html" || lower == "video.json" {
        return true;
    }
    let ext = lower.rsplit('.').next().unwrap_or("");
    matches!(
        ext,
        "md" | "markdown" | "mdown" | "mdx"
            | "html" | "htm" | "xhtml" | "shtml"
            | "txt" | "text"
            | "json" | "jsonl" | "ndjson"
            | "xml" | "css" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx"
            | "csv" | "tsv" | "yaml" | "yml" | "toml" | "ini" | "cfg"
            | "log" | "rst" | "svg" | "nfo" | "asc"
    )
}

fn scrub_export_file(target: &Path, rel: &str) -> Result<()> {
    let meta = fs::metadata(target)?;
    let known = is_known_export_text(rel);
    if !known {
        // 未知扩展名：小文件尝试按可读文本扫描；UTF-16 BOM 文件无论大小都处理。
        let mut head = [0u8; 3];
        let read = fs::File::open(target)?.read(&mut head)?;
        let bom = read >= 2
            && ((head[0] == 0xFF && head[1] == 0xFE) || (head[0] == 0xFE && head[1] == 0xFF));
        if !bom && meta.len() > 8 * 1024 * 1024 {
            return Ok(());
        }
    }
    let bytes = fs::read(target)?;
    let (text, encoding) = decode_export_text(&bytes);
    let cleaned = crate::article::scrub_share_token_urls_in_text(&text);
    if cleaned != text {
        fs::write(target, encode_export_text(&cleaned, encoding))?;
    }
    Ok(())
}

fn folder_chain(library: &LibraryJson, id: &str) -> Vec<FolderRecord> {
    let mut chain: Vec<FolderRecord> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut current = Some(id.to_string());
    while let Some(folder_id) = current {
        if !seen.insert(folder_id.clone()) {
            break;
        }
        let Some(folder) = library.folder(&folder_id) else {
            break;
        };
        chain.push(folder.clone());
        current = folder.parent.clone();
    }
    chain.reverse();
    chain
}

fn folder_display_path(library: &LibraryJson, id: &str) -> Option<String> {
    let chain = folder_chain(library, id);
    if chain.is_empty() {
        None
    } else {
        Some(crate::article::scrub_share_token_urls_in_text(
            &chain
                .iter()
                .map(|folder| folder.name.clone())
                .collect::<Vec<_>>()
                .join(" / "),
        ))
    }
}

fn primary_folder_segments(library: &LibraryJson, item: &ItemJson) -> Vec<String> {
    for id in &item.folders {
        let chain = folder_chain(library, id);
        if !chain.is_empty() {
            return chain
                .into_iter()
                .map(|folder| crate::article::scrub_share_token_urls_in_text(&folder.name))
                .collect();
        }
    }
    Vec::new()
}

fn export_folders(library: &LibraryJson) -> Vec<ExportFolder> {
    let mut folders: Vec<ExportFolder> = library
        .folders
        .iter()
        .filter(|folder| folder.deleted_at.is_none())
        .map(|folder| {
            let name = crate::article::scrub_share_token_urls_in_text(&folder.name);
            let path = folder_display_path(library, &folder.id).unwrap_or_else(|| name.clone());
            ExportFolder {
                id: folder.id.clone(),
                name,
                parent: folder.parent.clone(),
                path,
                color: folder.color.clone(),
                icon: crate::icon_style::sanitize_icon_spec(folder.icon.as_ref()),
            }
        })
        .collect();
    folders.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.id.cmp(&b.id)));
    folders
}

fn library_tags(library: &LibraryJson, items: &[ExportItem]) -> Vec<String> {
    let mut set: BTreeSet<String> = BTreeSet::new();
    let clean_tag = |tag: &str| {
        crate::article::scrub_share_token_urls_in_text(tag.trim()).to_lowercase()
    };
    for tag in library.clip_tags.iter().chain(library.gallery_tags.iter()) {
        let trimmed = clean_tag(tag);
        if !trimmed.is_empty() {
            set.insert(trimmed);
        }
    }
    for item in items {
        for tag in &item.json.tags {
            let trimmed = clean_tag(tag);
            if !trimmed.is_empty() {
                set.insert(trimmed);
            }
        }
    }
    for tag in library.tag_styles.keys() {
        let trimmed = clean_tag(tag);
        if !trimmed.is_empty() {
            set.insert(trimmed);
        }
    }
    set.into_iter().collect()
}

fn markdown_links(item: &ExportItem) -> MarkdownLinks {
    let dir = &item.dir;
    let exists = |rel: &str| dir.join(rel).is_file();
    let kind = item.json.kind;
    let mut primary_media: Option<String> = None;
    let mut cover = item.json.cover.clone().filter(|rel| exists(rel));
    let mut video_poster: Option<String> = None;
    let mut video_file: Option<String> = None;
    match kind {
        ItemKind::Image => {
            if let Some(render) = item.json.render.clone().filter(|rel| exists(rel)) {
                primary_media = Some(render);
            } else {
                let rel = format!("files/original.{}", item.json.ext.to_lowercase());
                if exists(&rel) {
                    primary_media = Some(rel);
                }
            }
        }
        ItemKind::Video => {
            video_file = item
                .json
                .video_file
                .clone()
                .or_else(|| item.json.videos.iter().find_map(|video| video.file.clone()))
                .filter(|rel| exists(rel));
            video_poster = cover
                .clone()
                .or_else(|| item.json.videos.iter().find_map(|video| video.poster.clone()))
                .filter(|rel| exists(rel));
            primary_media = video_file.clone();
            if cover.is_none() {
                cover = video_poster.clone();
            }
        }
        ItemKind::Article => {
            if cover.is_none() {
                if let Some(first) = item.json.inline_images.first() {
                    if exists(&first.path) {
                        cover = Some(first.path.clone());
                    }
                }
            }
        }
    }
    MarkdownLinks {
        item_dir_rel: export_item_rel_dir(item.added_at_ms, &item.json.id),
        primary_media,
        cover,
        video_poster,
        video_file,
    }
}

fn build_markdown_path(library: &LibraryJson, item: &ItemJson) -> (String, String) {
    let raw_segments = primary_folder_segments(library, item);
    let id8 = short_id8(&item.id);
    let title_raw = item.title.trim();
    let mut title_chars = 60usize;
    let mut segment_chars = 48usize;
    loop {
        let title = sanitize_path_segment(
            if title_raw.is_empty() { "未命名" } else { title_raw },
            "未命名",
            title_chars,
        );
        let segments: Vec<String> = raw_segments
            .iter()
            .map(|name| sanitize_path_segment(name, "文件夹", segment_chars))
            .collect();
        let mut dir_parts: Vec<String> = vec![EXPORT_MARKDOWN_DIR.to_string()];
        dir_parts.extend(segments);
        let dir_rel = dir_parts.join("/");
        let file_name = format!("{title}-{id8}.md");
        let rel = format!("{dir_rel}/{file_name}");
        if rel.len() <= 180 {
            return (rel, dir_rel);
        }
        if title_chars > 16 {
            title_chars = title_chars.saturating_sub(12);
            continue;
        }
        if segment_chars > 12 {
            segment_chars = segment_chars.saturating_sub(12);
            continue;
        }
        // 极端情况下退回根目录，保证不超 Windows 路径预算。
        let title = sanitize_path_segment(
            if title_raw.is_empty() { "未命名" } else { title_raw },
            "未命名",
            24,
        );
        let dir_rel = EXPORT_MARKDOWN_DIR.to_string();
        return (
            format!("{dir_rel}/{title}-{id8}.md"),
            dir_rel,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_space_check_rejects_insufficient_disk() {
        assert!(export_space_shortfall(1000, Some(999)).is_some());
        assert!(export_space_shortfall(1000, Some(1000)).is_none());
        assert!(export_space_shortfall(1000, None).is_none());
        let err = ensure_export_disk_space(1000, Some(10)).unwrap_err();
        assert!(format!("{err}").contains("磁盘空间不足"), "unexpected error: {err}");
        assert!(ensure_export_disk_space(1000, Some(2000)).is_ok());
    }
}
