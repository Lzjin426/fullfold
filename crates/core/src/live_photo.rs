//! 实况照片（Live Photo）数据模型辅助与旧版拆分素材自动合并。
//!
//! 旧版从 iCloud 照片导入实况时会把静态图与伴生 MOV 入库为两条独立素材
//! （`apple-photo://<id>` 与 `apple-photo://<id>#live-video`）。这里在打开图库时
//! 按来源标识把它们合并回一条实况：伴生视频复制进静态图条目的 `files/live.<ext>`，
//! 静态图条目写入 `is_live_photo` + `live_photo_video`，随后移除旧的伴生视频条目目录。
//! 迁移前先备份 `.fullfold/index.db`，任何写盘失败都保留原条目、不丢用户图。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::api::{ItemId, ItemKind, Result};
use crate::model::{ItemJson, read_item_json, write_item_json};
use crate::util::{atomic_write, item_dir, meta_dir, now_ms};

/// `apple-photo://<localId>#live-video` 后缀。
pub(crate) const LEGACY_LIVE_VIDEO_SUFFIX: &str = "#live-video";

/// 从索引里读出的候选条目（只需少量字段即可定位旧拆分实况）。
#[derive(Debug, Clone)]
pub(crate) struct LiveCandidate {
    pub id: ItemId,
    pub added_at: i64,
    pub kind: ItemKind,
    pub source_path: String,
}

/// 旧版实况伴生视频的来源标识：`apple-photo://<id>#live-video` → `Some("<id>")`。
pub(crate) fn legacy_live_video_local_id(source_path: &str) -> Option<&str> {
    let rest = source_path.strip_prefix(crate::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX)?;
    let id = rest.strip_suffix(LEGACY_LIVE_VIDEO_SUFFIX)?;
    (!id.is_empty() && !id.contains('#')).then_some(id)
}

/// 旧版实况静态图的来源标识：`apple-photo://<id>`（不带 `#` 后缀）→ `Some("<id>")`。
pub(crate) fn apple_photo_local_id(source_path: &str) -> Option<&str> {
    let id = source_path.strip_prefix(crate::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX)?;
    (!id.is_empty() && !id.contains('#')).then_some(id)
}

/// 伴生视频在条目内的相对路径：`files/live.<ext>`。
pub(crate) fn live_video_rel(ext: &str) -> String {
    format!("files/live.{ext}")
}

/// 迁移统计：合并的实况条数；0 表示无需迁移。
pub(crate) fn migrate_split_live_photos(
    root: &Path,
    candidates: &[LiveCandidate],
) -> Result<usize> {
    if candidates.is_empty() {
        return Ok(0);
    }
    // 1) 配对：同一 localId 下未迁移的静态图 + `#live-video` 视频。
    let mut images_by_id: BTreeMap<&str, &LiveCandidate> = BTreeMap::new();
    let mut videos_by_id: BTreeMap<&str, &LiveCandidate> = BTreeMap::new();
    for candidate in candidates {
        if candidate.kind == ItemKind::Image {
            if let Some(id) = apple_photo_local_id(&candidate.source_path) {
                images_by_id.entry(id).or_insert(candidate);
            }
        } else if candidate.kind == ItemKind::Video {
            if let Some(id) = legacy_live_video_local_id(&candidate.source_path) {
                videos_by_id.entry(id).or_insert(candidate);
            }
        }
    }
    let mut pairs: Vec<(&LiveCandidate, &LiveCandidate)> = Vec::new();
    for (local_id, image) in &images_by_id {
        if let Some(video) = videos_by_id.get(local_id) {
            pairs.push((*image, *video));
        }
    }
    if pairs.is_empty() {
        return Ok(0);
    }

    // 2) 先确认至少一对能真正合并（图条目/视频文件都在）再备份索引并动手，避免无谓备份。
    let mut plan: Vec<(PathBuf, ItemJson, PathBuf, ItemJson, Vec<u8>, String)> = Vec::new();
    for (image_candidate, video_candidate) in pairs {
        let image_dir = item_dir(root, image_candidate.added_at, &image_candidate.id);
        let video_dir = item_dir(root, video_candidate.added_at, &video_candidate.id);
        if !image_dir.join("item.json").is_file() || !video_dir.join("item.json").is_file() {
            continue;
        }
        let Ok(image_item) = read_item_json(&image_dir) else {
            continue;
        };
        let Ok(video_item) = read_item_json(&video_dir) else {
            continue;
        };
        if image_item.kind != ItemKind::Image
            || video_item.kind != ItemKind::Video
            || image_item.is_live_photo
        {
            continue;
        }
        if apple_photo_local_id(image_item.source_path.as_deref().unwrap_or(""))
            != Some(
                legacy_live_video_local_id(video_item.source_path.as_deref().unwrap_or(""))
                    .unwrap_or(""),
            )
        {
            continue;
        }
        let Some((video_bytes, ext)) = read_companion_video(&video_dir, &video_item) else {
            continue;
        };
        plan.push((image_dir, image_item, video_dir, video_item, video_bytes, ext));
    }
    if plan.is_empty() {
        return Ok(0);
    }

    // 3) 迁移前自动备份索引（在任何真相源改动之前）。
    backup_index(root)?;

    // 4) 逐对合并：先复制伴生视频并写回静态图 item.json，成功后再移除旧视频条目目录。
    let mut merged = 0usize;
    for (image_dir, mut image_item, video_dir, video_item, video_bytes, ext) in plan {
        let rel = live_video_rel(&ext);
        let files_dir = image_dir.join("files");
        fs::create_dir_all(&files_dir)?;
        atomic_write(&files_dir.join(format!("live.{ext}")), &video_bytes)?;
        image_item.is_live_photo = true;
        image_item.live_photo_video = Some(rel);
        merge_companion_metadata(&mut image_item, &video_item);
        write_item_json(&image_dir, &image_item)?;
        // 视频字节已安全并入静态图条目后再移除旧拆分条目，避免中途失败丢用户图。
        if video_dir.exists() {
            fs::remove_dir_all(&video_dir)?;
        }
        merged += 1;
    }
    Ok(merged)
}

/// 读取伴生视频字节与扩展名；优先 `video_file`，旧条目缺失字段时在 `files/` 里找视频文件。
fn read_companion_video(video_dir: &Path, video_item: &ItemJson) -> Option<(Vec<u8>, String)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(rel) = video_item.video_file.as_deref().filter(|rel| !rel.trim().is_empty()) {
        candidates.push(video_dir.join(rel));
    }
    for video in &video_item.videos {
        if let Some(rel) = video.file.as_deref().filter(|rel| !rel.trim().is_empty()) {
            candidates.push(video_dir.join(rel));
        }
    }
    candidates.push(video_dir.join("files").join("original.mov"));
    if let Ok(entries) = fs::read_dir(video_dir.join("files")) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_video = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(crate::quiet_gallery::is_video_ext)
                .unwrap_or(false);
            if is_video {
                candidates.push(path);
            }
        }
    }
    for path in candidates {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|ext| crate::quiet_gallery::is_video_ext(ext))
            .unwrap_or_else(|| "mov".to_string());
        return Some((bytes, ext));
    }
    None
}

/// 合并旧伴生视频条目上可能存在的用户元数据，避免迁移丢信息（标签/文件夹/收藏/评分/备注/笔记）。
fn merge_companion_metadata(image: &mut ItemJson, video: &ItemJson) {
    for tag in &video.tags {
        if !image.tags.iter().any(|existing| existing == tag) {
            image.tags.push(tag.clone());
        }
    }
    for folder in &video.folders {
        if !image.folders.contains(folder) {
            image.folders.push(folder.clone());
        }
    }
    image.favorite |= video.favorite;
    if image.note.trim().is_empty() && !video.note.trim().is_empty() {
        image.note = video.note.clone();
    }
    image.rating = image.rating.max(video.rating);
    if image.image_notes.is_empty() && !video.image_notes.is_empty() {
        image.image_notes = video.image_notes.clone();
    }
    if image.video_notes.is_empty() && !video.video_notes.is_empty() {
        image.video_notes = video.video_notes.clone();
    }
    for source in &video.sources {
        if !image.sources.contains(source) {
            image.sources.push(source.clone());
        }
    }
}

/// 迁移前把 `.fullfold/index.db`（及其 WAL/SHM）快照到 `.fullfold/backups/`。
fn backup_index(root: &Path) -> Result<PathBuf> {
    let meta = meta_dir(root);
    let index = meta.join("index.db");
    let backups = meta.join("backups");
    fs::create_dir_all(&backups)?;
    let stamp = now_ms();
    let mut dest = backups.join(format!("index-before-live-photo-merge-{stamp}.db"));
    let mut seq = 1u32;
    while dest.exists() {
        dest = backups.join(format!("index-before-live-photo-merge-{stamp}-{seq}.db"));
        seq += 1;
    }
    if index.is_file() {
        fs::copy(&index, &dest)?;
        for suffix in ["-wal", "-shm"] {
            let src_side = index.with_file_name(format!("index.db{suffix}"));
            if src_side.is_file() {
                let dest_side = PathBuf::from(format!("{}{suffix}", dest.display()));
                let _ = fs::copy(&src_side, &dest_side);
            }
        }
    } else {
        fs::write(&dest, b"")?;
    }
    Ok(dest)
}
