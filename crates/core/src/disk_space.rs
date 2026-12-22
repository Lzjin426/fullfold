//! 设置「磁盘空间」方案 A：只读构成明细扫描、一键安全清理与离线视频释放。
//!
//! - 扫描只读本地文件元数据与 `item.json`，有界（条目预算耗尽置 `truncated`）；
//! - 清理只触及未占用、可重建的 Apple/视频临时缓存、废弃旧实况缓存与非活动下载残片，
//!   绝不调用/转接整删主图库缩略图的 `clear_cache`；
//! - 视频释放与单条删除共用核心原子逻辑，严格排除本地导入原片、实况伴生、共享引用
//!   与来源不明视频。

use std::path::{Path, PathBuf};

use crate::api::{
    DiskSpaceReport, ItemKind, ItemVideo, OfflineVideoEntry, ReleasableVideo, Result, SafeCleanOutcome,
    VideoProtection,
};
use crate::model::{read_item_json, ItemJson};
use crate::storage_usage::STORAGE_USAGE_MAX_ENTRIES;
use crate::video::{
    download_owner_active, is_download_token, item_has_active_download, release_slots,
    validate_video_relative_path, video_release_exclusion, DOWNLOAD_LOCK_FILE,
    DOWNLOAD_WORKDIR_PREFIX, LEGACY_DOWNLOAD_WORKDIR,
};

const MAX_DEPTH: usize = 8;

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "ts", "m2ts", "mts", "avi", "flv", "wmv", "3gp", "ogv",
    "mpg", "mpeg",
];

struct Budget {
    remaining: usize,
    truncated: bool,
}

impl Budget {
    fn new(limit: usize) -> Self {
        Self {
            remaining: limit,
            truncated: false,
        }
    }

    fn take(&mut self) -> bool {
        if self.remaining == 0 {
            self.truncated = true;
            return false;
        }
        self.remaining -= 1;
        true
    }
}

fn extension_in(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| list.contains(&ext.as_str()))
}

fn non_empty(value: Option<&str>) -> bool {
    value.is_some_and(|text| !text.trim().is_empty())
}

fn rel_path_string(dir: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(dir).ok()?;
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            std::path::Component::Normal(part) => parts.push(part.to_string_lossy().to_string()),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// 判断相对条目目录的路径是否属于下载残片（`.video-dl*`、`.download.lock`、`.part`/`.ytdl`）。
fn is_partial_artifact(rel: &str, is_dir: bool) -> bool {
    let mut parts = rel.split('/');
    let first = parts.next().unwrap_or("");
    if first != "files" {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return false;
    }
    for (index, part) in rest.iter().enumerate() {
        if *part == LEGACY_DOWNLOAD_WORKDIR
            || part
                .strip_prefix(DOWNLOAD_WORKDIR_PREFIX)
                .is_some_and(is_download_token)
        {
            return true;
        }
        if index + 1 == rest.len() {
            return *part == DOWNLOAD_LOCK_FILE
                || (!is_dir && (part.ends_with(".part") || part.ends_with(".ytdl")));
        }
    }
    false
}

/// 统计图库空间构成（只读）。扫描预算与旧统计共用同一上限。
pub fn scan(root: &Path, meta: &Path) -> DiskSpaceReport {
    let mut report = DiskSpaceReport::default();
    let mut budget = Budget::new(STORAGE_USAGE_MAX_ENTRIES);
    let mut releasable = Vec::new();
    scan_content_root(root, meta, &mut budget, &mut report, &mut releasable);
    scan_meta(meta, &mut budget, &mut report);
    report.releasable_videos = releasable;
    report.offline_videos.sort_by(|left, right| {
        left.item_id
            .cmp(&right.item_id)
            .then_with(|| left.video_id.cmp(&right.video_id))
    });
    report.total_bytes = report
        .clipped_video_bytes
        .saturating_add(report.web_clip_bytes)
        .saturating_add(report.local_images_bytes)
        .saturating_add(report.external_cache_bytes)
        .saturating_add(report.redundant_cache_bytes)
        .saturating_add(report.library_thumbs_bytes)
        .saturating_add(report.library_records_bytes);
    report.safe_cleanable_bytes = report
        .external_cache_bytes
        .saturating_add(report.redundant_cache_bytes);
    report.truncated = budget.truncated;
    report
}

fn scan_content_root(
    root: &Path,
    meta: &Path,
    budget: &mut Budget,
    report: &mut DiskSpaceReport,
    releasable: &mut Vec<ReleasableVideo>,
) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if budget.truncated {
            return;
        }
        if !budget.take() {
            return;
        }
        let path = entry.path();
        if path == meta {
            continue;
        }
        if entry
            .file_name()
            .to_str()
            .is_some_and(depth_zero_meta_name)
        {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            scan_content_tree(&path, meta, 1, budget, report, releasable);
        } else if file_type.is_file() {
            report.library_records_bytes = report
                .library_records_bytes
                .saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
}

fn depth_zero_meta_name(name: &str) -> bool {
    name == ".fullfold" || name == ".tuxia"
}

fn scan_content_tree(
    dir: &Path,
    meta: &Path,
    depth: usize,
    budget: &mut Budget,
    report: &mut DiskSpaceReport,
    releasable: &mut Vec<ReleasableVideo>,
) {
    if depth > MAX_DEPTH || budget.truncated {
        return;
    }
    if dir.join("item.json").is_file() {
        scan_item_dir(dir, meta, budget, report, releasable);
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if budget.truncated {
            return;
        }
        if !budget.take() {
            return;
        }
        let path = entry.path();
        if path == meta {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            scan_content_tree(&path, meta, depth + 1, budget, report, releasable);
        } else if file_type.is_file() {
            report.library_records_bytes = report
                .library_records_bytes
                .saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
}

fn is_web_origin_item(item: &ItemJson, slots: &[ItemVideo]) -> bool {
    if item.kind == ItemKind::Article {
        return true;
    }
    let from_item = non_empty(item.source_url.as_deref())
        || non_empty(item.media_url.as_deref())
        || non_empty(item.platform.as_deref());
    from_item
        || slots.iter().any(|slot| {
            !slot.page_url.trim().is_empty()
                || non_empty(slot.media_url.as_deref())
                || !slot.platform.trim().is_empty()
        })
}

fn scan_item_dir(
    dir: &Path,
    meta: &Path,
    budget: &mut Budget,
    report: &mut DiskSpaceReport,
    releasable: &mut Vec<ReleasableVideo>,
) {
    let parsed = read_item_json(dir).ok();
    let mut slot_files: Vec<String> = Vec::new();
    let mut local_media = false;
    let mut web_clip_item = false;
    if let Some(item) = &parsed {
        let slots = release_slots(item, dir);
        let web_origin = is_web_origin_item(item, &slots);
        local_media =
            item.kind != ItemKind::Article && (non_empty(item.source_path.as_deref()) || !web_origin);
        web_clip_item = !local_media;
        let mut entries: Vec<OfflineVideoEntry> = Vec::new();
        for slot in &slots {
            let Some(rel) = slot
                .file
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| value.replace('\\', "/"))
            else {
                continue;
            };
            // 先校验相对路径组件与扩展名，恶意/损坏 item.json 不能诱导越界 stat。
            if validate_video_relative_path(&rel).is_err() {
                continue;
            }
            slot_files.push(rel.clone());
            let Ok(meta) = std::fs::symlink_metadata(dir.join(&rel)) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let bytes = meta.len();
            if bytes == 0 {
                continue;
            }
            let protection = video_release_exclusion(dir, item, slot);
            let platform = if !slot.platform.trim().is_empty() {
                slot.platform.trim().to_string()
            } else if let Some(platform) = item
                .platform
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                platform.to_string()
            } else if !slot.page_url.trim().is_empty() {
                crate::video::detect_platform(&slot.page_url).unwrap_or_default()
            } else {
                item.source_url
                    .as_deref()
                    .and_then(crate::video::detect_platform)
                    .unwrap_or_default()
            };
            let page_url = if !slot.page_url.trim().is_empty() {
                slot.page_url.trim().to_string()
            } else {
                item.source_url.clone().unwrap_or_default()
            };
            let poster = slot
                .poster
                .clone()
                .filter(|path| !path.trim().is_empty())
                .or_else(|| item.cover.clone().filter(|path| !path.trim().is_empty()));
            entries.push(OfflineVideoEntry {
                item_id: item.id.clone(),
                video_id: slot.id.clone(),
                title: item.title.clone(),
                platform,
                page_url,
                bytes,
                duration_ms: if slot.duration_ms > 0 {
                    slot.duration_ms
                } else {
                    item.duration_ms
                },
                added_at_ms: crate::util::rfc3339_to_ms(&item.added_at).unwrap_or(0),
                poster,
                protection,
            });
            if web_origin && protection.is_none() {
                releasable.push(ReleasableVideo {
                    item_id: item.id.clone(),
                    video_id: slot.id.clone(),
                    bytes,
                });
            }
        }
        // 实况照片伴生视频：生产条目是 kind=image 且 videos[] 为空，只有 live_photo_video；
        // 复用单槽路径校验与保护类别，video_id 固定为不参与释放解析的 `live`。
        if let Some(raw) = item.live_photo_video.as_deref() {
            let rel = raw.trim().replace('\\', "/");
            if !rel.is_empty()
                && validate_video_relative_path(&rel).is_ok()
                && !slot_files.iter().any(|existing| existing == &rel)
                && let Ok(meta) = std::fs::symlink_metadata(dir.join(&rel))
                && !meta.file_type().is_symlink()
                && meta.is_file()
                && meta.len() > 0
            {
                slot_files.push(rel);
                let platform = item
                    .platform
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        item.source_url
                            .as_deref()
                            .and_then(crate::video::detect_platform)
                    })
                    .unwrap_or_default();
                entries.push(OfflineVideoEntry {
                    item_id: item.id.clone(),
                    video_id: "live".to_string(),
                    title: item.title.clone(),
                    platform,
                    page_url: item.source_url.clone().unwrap_or_default(),
                    bytes: meta.len(),
                    duration_ms: item.duration_ms,
                    added_at_ms: crate::util::rfc3339_to_ms(&item.added_at).unwrap_or(0),
                    poster: item
                        .cover
                        .clone()
                        .filter(|path| !path.trim().is_empty()),
                    protection: Some(VideoProtection::LiveCompanion),
                });
            }
        }
        report.offline_videos.extend(entries);
    }
    let mut partial_bytes = 0u64;
    walk_item_files(
        dir,
        dir,
        0,
        budget,
        report,
        &slot_files,
        local_media,
        web_clip_item,
        &mut partial_bytes,
    );
    if partial_bytes > 0 {
        let active = parsed
            .as_ref()
            .is_some_and(|item| item_has_active_download(meta, &item.id, &dir.join("files")));
        if active {
            report.library_records_bytes = report.library_records_bytes.saturating_add(partial_bytes);
        } else {
            report.redundant_cache_bytes = report.redundant_cache_bytes.saturating_add(partial_bytes);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_item_files(
    item_dir: &Path,
    dir: &Path,
    depth: usize,
    budget: &mut Budget,
    report: &mut DiskSpaceReport,
    slot_files: &[String],
    local_media: bool,
    web_clip_item: bool,
    partial_bytes: &mut u64,
) {
    if depth > MAX_DEPTH || budget.truncated {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if budget.truncated {
            return;
        }
        if !budget.take() {
            return;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let Some(rel) = rel_path_string(item_dir, &path) else {
            continue;
        };
        if file_type.is_dir() {
            if is_partial_artifact(&rel, true) {
                let bytes = subtree_bytes(&path, budget);
                *partial_bytes = partial_bytes.saturating_add(bytes);
                continue;
            }
            walk_item_files(
                item_dir,
                &path,
                depth + 1,
                budget,
                report,
                slot_files,
                local_media,
                web_clip_item,
                partial_bytes,
            );
        } else if file_type.is_file() {
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if rel == "item.json" {
                report.library_records_bytes = report.library_records_bytes.saturating_add(bytes);
                continue;
            }
            if is_partial_artifact(&rel, false) {
                *partial_bytes = partial_bytes.saturating_add(bytes);
                continue;
            }
            let is_video_slot = slot_files.iter().any(|slot_rel| slot_rel == &rel);
            if is_video_slot && !local_media {
                report.clipped_video_bytes = report.clipped_video_bytes.saturating_add(bytes);
            } else if local_media {
                report.local_images_bytes = report.local_images_bytes.saturating_add(bytes);
            } else if web_clip_item || !extension_in(&path, VIDEO_EXTENSIONS) {
                report.web_clip_bytes = report.web_clip_bytes.saturating_add(bytes);
            } else {
                report.clipped_video_bytes = report.clipped_video_bytes.saturating_add(bytes);
            }
        }
    }
}

fn subtree_bytes(dir: &Path, budget: &mut Budget) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        if budget.truncated {
            return total;
        }
        if !budget.take() {
            return total;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            total = total.saturating_add(subtree_bytes(&entry.path(), budget));
        } else if file_type.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    total
}

fn scan_meta(meta: &Path, budget: &mut Budget, report: &mut DiskSpaceReport) {
    scan_trash(&meta.join("trash"), budget, report);
    let cache = meta.join("cache");
    if let Ok(entries) = std::fs::read_dir(&cache) {
        for entry in entries.flatten() {
            if budget.truncated {
                break;
            }
            if !budget.take() {
                break;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let path = entry.path();
            match name.as_ref() {
                "thumbs" if file_type.is_dir() => {
                    let bytes = subtree_bytes(&path, budget);
                    report.library_thumbs_bytes = report.library_thumbs_bytes.saturating_add(bytes);
                }
                "apple-photos" if file_type.is_dir() => scan_apple_photos(&path, budget, report),
                "video-thumbs" if file_type.is_dir() => {
                    let bytes = subtree_bytes(&path, budget);
                    report.external_cache_bytes = report.external_cache_bytes.saturating_add(bytes);
                }
                "video-downloads" if file_type.is_dir() => {
                    scan_video_downloads(&path, budget, report)
                }
                _ if file_type.is_dir() => {
                    let bytes = subtree_bytes(&path, budget);
                    report.library_records_bytes = report.library_records_bytes.saturating_add(bytes);
                }
                _ if file_type.is_file() => {
                    report.library_records_bytes = report
                        .library_records_bytes
                        .saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
                }
                _ => {}
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(meta) {
        for entry in entries.flatten() {
            if budget.truncated {
                break;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == "trash" || name == "cache" {
                continue;
            }
            if !budget.take() {
                break;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                let bytes = subtree_bytes(&path, budget);
                report.library_records_bytes = report.library_records_bytes.saturating_add(bytes);
            } else if file_type.is_file() {
                report.library_records_bytes = report
                    .library_records_bytes
                    .saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
}

fn scan_apple_photos(dir: &Path, budget: &mut Budget, report: &mut DiskSpaceReport) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if budget.truncated {
            return;
        }
        if !budget.take() {
            return;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let bytes = if file_type.is_dir() {
            subtree_bytes(&path, budget)
        } else if file_type.is_file() {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        match name.as_ref() {
            "thumbs" | "previews" | "videos" if file_type.is_dir() => {
                report.external_cache_bytes = report.external_cache_bytes.saturating_add(bytes);
            }
            "live" if file_type.is_dir() => {
                report.redundant_cache_bytes = report.redundant_cache_bytes.saturating_add(bytes);
            }
            _ => {
                report.library_records_bytes = report.library_records_bytes.saturating_add(bytes);
            }
        }
    }
}

fn scan_video_downloads(dir: &Path, budget: &mut Budget, report: &mut DiskSpaceReport) {
    let Ok(items) = std::fs::read_dir(dir) else {
        return;
    };
    for item in items.flatten() {
        if budget.truncated {
            return;
        }
        if !budget.take() {
            return;
        }
        let Ok(item_type) = item.file_type() else {
            continue;
        };
        if item_type.is_symlink() {
            continue;
        }
        if !item_type.is_dir() {
            report.library_records_bytes = report
                .library_records_bytes
                .saturating_add(item.metadata().map(|m| m.len()).unwrap_or(0));
            continue;
        }
        let Ok(workdirs) = std::fs::read_dir(item.path()) else {
            continue;
        };
        for workdir in workdirs.flatten() {
            if budget.truncated {
                return;
            }
            if !budget.take() {
                return;
            }
            let Ok(work_type) = workdir.file_type() else {
                continue;
            };
            if work_type.is_symlink() {
                continue;
            }
            let path = workdir.path();
            if !work_type.is_dir() {
                report.library_records_bytes = report
                    .library_records_bytes
                    .saturating_add(workdir.metadata().map(|m| m.len()).unwrap_or(0));
                continue;
            }
            let name = workdir.file_name();
            let active = name.to_str().is_some_and(is_download_token)
                && !matches!(download_owner_active(&path), Ok(false));
            let bytes = subtree_bytes(&path, budget);
            if active {
                report.library_records_bytes = report.library_records_bytes.saturating_add(bytes);
            } else {
                report.redundant_cache_bytes = report.redundant_cache_bytes.saturating_add(bytes);
            }
        }
    }
}

fn scan_trash(trash: &Path, budget: &mut Budget, report: &mut DiskSpaceReport) {
    let Ok(entries) = std::fs::read_dir(trash) else {
        return;
    };
    for entry in entries.flatten() {
        if budget.truncated {
            return;
        }
        if !budget.take() {
            return;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if path.join("item.json").is_file() {
                report.trash_count += 1;
            }
            report.trash_bytes = report.trash_bytes.saturating_add(subtree_bytes(&path, budget));
        } else if file_type.is_file() {
            report.trash_bytes = report
                .trash_bytes
                .saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
}

// ---------- 安全清理 ----------

fn record_error(outcome: &mut SafeCleanOutcome, message: String) {
    outcome.failed += 1;
    if outcome.error.is_none() {
        outcome.error = Some(message);
    }
}

fn remove_file_counted(path: &Path, outcome: &mut SafeCleanOutcome) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return;
    }
    let bytes = meta.len();
    match std::fs::remove_file(path) {
        Ok(()) => {
            outcome.freed_bytes = outcome.freed_bytes.saturating_add(bytes);
            outcome.removed_files += 1;
        }
        Err(err) => record_error(outcome, err.to_string()),
    }
}

/// 清理目录内容（跳过符号链接与正在写入的 `.tmp` 文件）；返回是否已清空。
fn clean_dir_contents(dir: &Path, outcome: &mut SafeCleanOutcome, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut remaining = 0usize;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            remaining += 1;
            continue;
        };
        if file_type.is_symlink() {
            remaining += 1;
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if !(clean_dir_contents(&path, outcome, depth + 1)
                && std::fs::remove_dir(&path).is_ok())
            {
                remaining += 1;
            }
        } else if file_type.is_file() {
            let is_tmp = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"));
            if is_tmp {
                outcome.skipped_active += 1;
                remaining += 1;
                continue;
            }
            let before = outcome.removed_files;
            remove_file_counted(&path, outcome);
            if outcome.removed_files == before {
                remaining += 1;
            }
        } else {
            remaining += 1;
        }
    }
    remaining == 0
}

fn clean_cache_tree(dir: &Path, outcome: &mut SafeCleanOutcome) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    if clean_dir_contents(dir, outcome, 0) {
        let _ = std::fs::remove_dir(dir);
    }
}

fn clean_video_download_cache(meta: &Path, outcome: &mut SafeCleanOutcome) {
    let root = meta.join("cache").join("video-downloads");
    let Ok(items) = std::fs::read_dir(&root) else {
        return;
    };
    for item in items.flatten() {
        let Ok(item_type) = item.file_type() else {
            continue;
        };
        if !item_type.is_dir() || item_type.is_symlink() {
            continue;
        }
        let item_path = item.path();
        let Ok(workdirs) = std::fs::read_dir(&item_path) else {
            continue;
        };
        let mut remaining = 0usize;
        for workdir in workdirs.flatten() {
            let Ok(work_type) = workdir.file_type() else {
                remaining += 1;
                continue;
            };
            if !work_type.is_dir() || work_type.is_symlink() {
                remaining += 1;
                continue;
            }
            let path = workdir.path();
            let name = workdir.file_name();
            let active = name.to_str().is_some_and(is_download_token)
                && !matches!(download_owner_active(&path), Ok(false));
            if active {
                outcome.skipped_active += 1;
                remaining += 1;
                continue;
            }
            let bytes = dir_bytes_without_links(&path);
            let files = count_files_without_links(&path).max(1);
            match std::fs::remove_dir_all(&path) {
                Ok(()) => {
                    outcome.freed_bytes = outcome.freed_bytes.saturating_add(bytes);
                    outcome.removed_files += files;
                }
                Err(err) => record_error(outcome, err.to_string()),
            }
        }
        if remaining == 0 {
            let _ = std::fs::remove_dir(&item_path);
        }
    }
}

fn dir_bytes_without_links(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            total = total.saturating_add(dir_bytes_without_links(&entry.path()));
        } else if file_type.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    total
}

fn count_files_without_links(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            count += count_files_without_links(&entry.path());
        } else if file_type.is_file() {
            count += 1;
        }
    }
    count
}

/// 迭代图库内条目目录（含回收站），用于清理非活动下载残片。
fn collect_item_dirs(dir: &Path, meta: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if path == meta {
            continue;
        }
        if file_type.is_dir() {
            if depth == 0 && entry.file_name().to_str().is_some_and(depth_zero_meta_name) {
                continue;
            }
            if path.join("item.json").is_file() {
                out.push(path);
            } else {
                collect_item_dirs(&path, meta, depth + 1, out);
            }
        }
    }
}

fn clean_item_partials(item_dir: &Path, meta: &Path, outcome: &mut SafeCleanOutcome) {
    let files_dir = item_dir.join("files");
    let fallback_id = item_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let item_id = read_item_json(item_dir)
        .map(|item| item.id)
        .unwrap_or_else(|_| fallback_id.to_string());
    let active = item_has_active_download(meta, &item_id, &files_dir);
    let mut targets: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&files_dir) {
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let path = entry.path();
            let is_workdir = name == LEGACY_DOWNLOAD_WORKDIR
                || name
                    .strip_prefix(DOWNLOAD_WORKDIR_PREFIX)
                    .is_some_and(is_download_token);
            if is_workdir && file_type.is_dir() {
                if matches!(download_owner_active(&path), Ok(true)) {
                    outcome.skipped_active += 1;
                } else {
                    targets.push(path);
                }
            } else if name == DOWNLOAD_LOCK_FILE && file_type.is_file() {
                targets.push(path);
            }
        }
    }
    for dir in [files_dir.clone(), files_dir.join("videos")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() || !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.ends_with(".part") || name.ends_with(".ytdl") {
                targets.push(entry.path());
            }
        }
    }
    if active {
        if !targets.is_empty() {
            outcome.skipped_active += targets.len();
        }
        return;
    }
    for target in targets {
        if target.is_dir() {
            let bytes = dir_bytes_without_links(&target);
            let count = count_files_without_links(&target);
            match std::fs::remove_dir_all(&target) {
                Ok(()) => {
                    outcome.freed_bytes = outcome.freed_bytes.saturating_add(bytes);
                    outcome.removed_files += count.max(1);
                }
                Err(err) => record_error(outcome, err.to_string()),
            }
        } else {
            remove_file_counted(&target, outcome);
        }
    }
}

/// 一键安全清理：仅清未占用、可重建的外部临时缓存、废弃旧实况缓存与非活动下载残片。
pub fn safe_clean(root: &Path, meta: &Path) -> Result<SafeCleanOutcome> {
    let mut outcome = SafeCleanOutcome::default();
    let cache = meta.join("cache");
    for rel in [
        "apple-photos/thumbs",
        "apple-photos/previews",
        "apple-photos/videos",
        "video-thumbs",
        "apple-photos/live",
    ] {
        clean_cache_tree(&cache.join(rel), &mut outcome);
    }
    clean_video_download_cache(meta, &mut outcome);
    let mut item_dirs = Vec::new();
    collect_item_dirs(root, meta, 0, &mut item_dirs);
    collect_item_dirs(&meta.join("trash"), meta, MAX_DEPTH, &mut item_dirs);
    for dir in item_dirs {
        clean_item_partials(&dir, meta, &mut outcome);
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_marks_truncated_when_budget_is_exhausted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("lib");
        let meta = root.join(".fullfold");
        std::fs::create_dir_all(meta.join("cache/thumbs")).unwrap();
        std::fs::create_dir_all(root.join("2026/2026-01/cap_a/files")).unwrap();
        std::fs::write(root.join("2026/2026-01/cap_a/files/a.txt"), b"abc").unwrap();
        std::fs::write(meta.join("cache/thumbs/t.jpg"), b"x").unwrap();
        let mut budget = Budget::new(2);
        let mut report = DiskSpaceReport::default();
        let mut releasable = Vec::new();
        scan_content_root(&root, &meta, &mut budget, &mut report, &mut releasable);
        assert!(budget.truncated, "触及条目预算后必须标记 truncated");
    }

    #[test]
    fn partial_artifact_paths_are_classified() {
        assert!(is_partial_artifact("files/.download.lock", false));
        assert!(is_partial_artifact("files/videos/v1.mp4.part", false));
        assert!(is_partial_artifact("files/videos/v1.mp4.ytdl", false));
        assert!(is_partial_artifact("files/.video-dl", true));
        assert!(is_partial_artifact(
            "files/.video-dl-download_aaaaaaaaaaaaaaaaaaaaaaaaaa",
            true
        ));
        assert!(!is_partial_artifact("files/videos/v1.mp4", false));
        assert!(!is_partial_artifact("files/content.md", false));
    }
}
