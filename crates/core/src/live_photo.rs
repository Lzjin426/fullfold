//! 实况照片（Live Photo）数据模型辅助与旧版拆分素材自动合并。
//!
//! 旧版从 iCloud 照片导入实况时会把静态图与伴生 MOV 入库为两条独立素材
//! （`apple-photo://<id>` 与 `apple-photo://<id>#live-video`）。这里在打开图库时
//! 按来源标识把它们合并回一条实况：伴生视频流式复制进静态图条目的 `files/live.<ext>`，
//! 静态图条目写入 `is_live_photo` + `live_photo_video`，随后移除旧的伴生视频条目目录。
//! 迁移前先备份 `.fullfold/index.db`，任何写盘失败都保留原条目、不丢用户图；
//! 即使静态图已标记 live，也会继续清理残留的旧 `#live-video` 条目并触发索引重建。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::api::{CoreError, ItemId, ItemKind, Result};
use crate::model::{ItemJson, read_item_json, write_item_json};
use crate::util::{atomic_write, item_dir, meta_dir, new_ulid, now_ms};

/// `apple-photo://<localId>#live-video` 后缀。
pub(crate) const LEGACY_LIVE_VIDEO_SUFFIX: &str = "#live-video";

/// 流式复制缓冲区（避免把伴生视频整段读入内存）。
const COPY_BUF_BYTES: usize = 64 * 1024;

/// 从索引里读出的候选条目（只需少量字段即可定位旧拆分实况）。
#[derive(Debug, Clone)]
pub(crate) struct LiveCandidate {
    pub id: ItemId,
    pub added_at: i64,
    pub kind: ItemKind,
    pub source_path: String,
    pub indexed_live_photo: bool,
    pub indexed_live_video: Option<String>,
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

fn normalize_video_ext(ext: &str) -> String {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if crate::quiet_gallery::is_video_ext(&lower) {
        lower
    } else {
        "mov".to_string()
    }
}

fn file_has_content(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.len() > 0)
        .unwrap_or(false)
}

/// 校验并解析条目内的伴生视频相对路径，拒绝绝对路径与 `..` 穿越。
fn safe_item_path(dir: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim();
    if rel.is_empty() {
        return None;
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return None;
    }
    if !path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(dir.join(path))
}

/// 条目当前有效（存在且非空）的伴生视频路径与相对路径。
pub(crate) fn existing_live_companion(dir: &Path, item: &ItemJson) -> Option<(String, PathBuf)> {
    let rel = item.live_photo_video.as_deref()?;
    let path = safe_item_path(dir, rel)?;
    file_has_content(&path).then(|| (rel.trim().to_string(), path))
}

fn same_file_content(a: &Path, b: &Path) -> bool {
    let (Ok(meta_a), Ok(meta_b)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if meta_a.len() != meta_b.len() {
        return false;
    }
    let (Ok(mut file_a), Ok(mut file_b)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let mut buf_a = vec![0u8; COPY_BUF_BYTES];
    let mut buf_b = vec![0u8; COPY_BUF_BYTES];
    loop {
        let read_a = match file_a.read(&mut buf_a) {
            Ok(0) => return file_b.read(&mut buf_b).map(|n| n == 0).unwrap_or(false),
            Ok(n) => n,
            Err(_) => return false,
        };
        let read_b = match file_b.read(&mut buf_b[..read_a]) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if read_b != read_a || buf_a[..read_a] != buf_b[..read_a] {
            return false;
        }
    }
}

/// 选择一个不会覆盖既有不同伴生文件的落点：同内容复用，空文件可覆盖，异内容顺延 `live-2.*`。
fn choose_live_dest(
    files_dir: &Path,
    ext: &str,
    same_existing: impl Fn(&Path) -> bool,
) -> (String, PathBuf) {
    for index in 0..1000u32 {
        let name = if index == 0 {
            format!("live.{ext}")
        } else {
            format!("live-{}.{ext}", index + 1)
        };
        let rel = format!("files/{name}");
        let dest = files_dir.join(&name);
        match fs::metadata(&dest) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => {
                if same_existing(&dest) {
                    return (rel, dest);
                }
            }
            _ => return (rel, dest),
        }
    }
    let name = format!("live-{}.{ext}", new_ulid());
    (format!("files/{name}"), files_dir.join(name))
}

fn atomic_copy_file(source: &Path, dest: &Path) -> Result<u64> {
    let parent = dest
        .parent()
        .ok_or_else(|| CoreError::Io(io::Error::other("伴生视频目标没有父目录")))?;
    fs::create_dir_all(parent)?;
    let filename = dest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("live");
    let tmp = parent.join(format!(".{filename}.{}.tmp", new_ulid()));
    let result = (|| -> Result<u64> {
        let src = File::open(source)?;
        let mut reader = BufReader::with_capacity(COPY_BUF_BYTES, src);
        let mut out = File::create(&tmp)?;
        let copied = {
            let mut writer = io::BufWriter::with_capacity(COPY_BUF_BYTES, &mut out);
            io::copy(&mut reader, &mut writer)?
        };
        out.flush()?;
        out.sync_all()?;
        drop(out);
        if copied == 0 {
            return Err(CoreError::Unsupported("伴生视频为空".to_string()));
        }
        fs::rename(&tmp, dest)?;
        Ok(copied)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 流式保存磁盘来源的伴生视频（不整段读入内存）；返回条目内相对路径。
pub(crate) fn store_live_video_file(dir: &Path, source: &Path, ext: &str) -> Result<String> {
    let ext = normalize_video_ext(ext);
    let len = fs::metadata(source)
        .map_err(CoreError::Io)?
        .len();
    if len == 0 {
        return Err(CoreError::Unsupported("伴生视频为空".to_string()));
    }
    let files_dir = dir.join("files");
    fs::create_dir_all(&files_dir)?;
    let (rel, dest) = choose_live_dest(&files_dir, &ext, |existing| {
        same_file_content(source, existing)
    });
    if !(file_has_content(&dest) && same_file_content(source, &dest)) {
        atomic_copy_file(source, &dest)?;
    }
    Ok(rel)
}

/// 保存字节来源的伴生视频（捕获/重复升级路径）；返回条目内相对路径。
pub(crate) fn store_live_video_bytes(dir: &Path, bytes: &[u8], ext: &str) -> Result<String> {
    if bytes.is_empty() {
        return Err(CoreError::Unsupported("伴生视频为空".to_string()));
    }
    let ext = normalize_video_ext(ext);
    let files_dir = dir.join("files");
    fs::create_dir_all(&files_dir)?;
    let (rel, dest) = choose_live_dest(&files_dir, &ext, |existing| {
        fs::read(existing).map(|data| data == bytes).unwrap_or(false)
    });
    let same = file_has_content(&dest)
        && fs::read(&dest).map(|data| data == bytes).unwrap_or(false);
    if !same {
        atomic_write(&dest, bytes)?;
    }
    Ok(rel)
}

struct LiveMigrationWork {
    image_dir: PathBuf,
    image: ItemJson,
    needs_copy: bool,
    needs_write: bool,
    source_video: Option<(PathBuf, String)>,
    legacy_dirs: Vec<PathBuf>,
}

/// 迁移统计：返回需要重建索引的变更/残留数；0 表示无需迁移且索引一致。
pub(crate) fn migrate_split_live_photos(
    root: &Path,
    candidates: &[LiveCandidate],
) -> Result<usize> {
    if candidates.is_empty() {
        return Ok(0);
    }
    // 1) 配对：同一 localId 下旧静态图 + 全部 `#live-video` 视频条目。
    let mut images_by_id: BTreeMap<&str, &LiveCandidate> = BTreeMap::new();
    let mut videos_by_id: BTreeMap<&str, Vec<&LiveCandidate>> = BTreeMap::new();
    for candidate in candidates {
        if candidate.kind == ItemKind::Image {
            if let Some(id) = apple_photo_local_id(&candidate.source_path) {
                images_by_id.entry(id).or_insert(candidate);
            }
        } else if candidate.kind == ItemKind::Video {
            if let Some(id) = legacy_live_video_local_id(&candidate.source_path) {
                videos_by_id.entry(id).or_default().push(candidate);
            }
        }
    }

    let mut stale_index = false;
    // 没有对应静态图候选的残留视频索引行：目录缺失说明索引已陈旧，触发重建清除。
    for (local_id, vids) in &videos_by_id {
        if images_by_id.contains_key(local_id) {
            continue;
        }
        for video in vids {
            let video_dir = item_dir(root, video.added_at, &video.id);
            if !video_dir.join("item.json").is_file() {
                stale_index = true;
            }
        }
    }

    let mut work: Vec<LiveMigrationWork> = Vec::new();
    for (local_id, image_candidate) in &images_by_id {
        let image_dir = item_dir(root, image_candidate.added_at, &image_candidate.id);
        let Ok(mut image_item) = read_item_json(&image_dir) else {
            stale_index = true;
            continue;
        };
        if image_item.kind != ItemKind::Image
            || apple_photo_local_id(image_item.source_path.as_deref().unwrap_or(""))
                != Some(*local_id)
        {
            continue;
        }
        // item.json 为真相源：索引里的 live 字段与磁盘不一致就必须重建索引。
        if image_item.is_live_photo != image_candidate.indexed_live_photo
            || image_item.live_photo_video != image_candidate.indexed_live_video
        {
            stale_index = true;
        }
        let Some(video_candidates) = videos_by_id.get(*local_id) else {
            continue;
        };
        let mut legacy_items: Vec<ItemJson> = Vec::new();
        let mut legacy_dirs: Vec<PathBuf> = Vec::new();
        let mut source_video: Option<(PathBuf, String)> = None;
        for video in video_candidates {
            let video_dir = item_dir(root, video.added_at, &video.id);
            let Ok(video_item) = read_item_json(&video_dir) else {
                // 索引仍有旧视频行但目录已删/损坏：重建索引清理残留。
                stale_index = true;
                continue;
            };
            if video_item.kind != ItemKind::Video
                || legacy_live_video_local_id(video_item.source_path.as_deref().unwrap_or(""))
                    != Some(*local_id)
            {
                continue;
            }
            if source_video.is_none() {
                source_video = find_companion_video_path(&video_dir, &video_item);
            }
            legacy_dirs.push(video_dir);
            legacy_items.push(video_item);
        }

        let already_live = image_item.is_live_photo
            && existing_live_companion(&image_dir, &image_item).is_some();
        let needs_copy = !already_live;
        if needs_copy && source_video.is_none() {
            // 缺少可恢复的伴生视频：保留静态图、旧视频条目与全部文件原样，不丢用户数据。
            continue;
        }
        let mut merged_changed = false;
        for video_item in &legacy_items {
            merged_changed |= merge_companion_metadata(&mut image_item, video_item);
        }
        let needs_write = needs_copy || merged_changed;
        if !needs_write && legacy_dirs.is_empty() {
            continue;
        }
        work.push(LiveMigrationWork {
            image_dir,
            image: image_item,
            needs_copy,
            needs_write,
            source_video,
            legacy_dirs,
        });
    }
    if work.is_empty() {
        return Ok(usize::from(stale_index));
    }

    // 2) 迁移前自动备份索引（在任何真相源改动之前，只做一次）。
    backup_index(root)?;

    // 3) 逐对流式合并：先复制伴生视频并写回静态图 item.json，成功后再移除旧视频条目目录。
    for mut item in work {
        if item.needs_copy {
            let (source_path, ext) = item
                .source_video
                .as_ref()
                .ok_or_else(|| CoreError::Corrupt("实况迁移缺少伴生视频来源".to_string()))?;
            let rel = store_live_video_file(&item.image_dir, source_path, ext)?;
            item.image.is_live_photo = true;
            item.image.live_photo_video = Some(rel);
            write_item_json(&item.image_dir, &item.image)?;
        } else if item.needs_write {
            write_item_json(&item.image_dir, &item.image)?;
        }
        for dir in &item.legacy_dirs {
            if dir.exists() {
                fs::remove_dir_all(dir)?;
            }
        }
    }
    // 已逐对流式合并并移除旧条目：返回正数以触发索引重建（清理旧视频行/刷新 live 摘要）。
    Ok(1)
}

/// 读取旧伴生视频条目里的视频文件路径与扩展名（只看元数据，不读内容）。
fn find_companion_video_path(video_dir: &Path, video_item: &ItemJson) -> Option<(PathBuf, String)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(rel) = video_item.video_file.as_deref().filter(|rel| !rel.trim().is_empty()) {
        if let Some(path) = safe_item_path(video_dir, rel) {
            candidates.push(path);
        }
    }
    for video in &video_item.videos {
        if let Some(rel) = video.file.as_deref().filter(|rel| !rel.trim().is_empty()) {
            if let Some(path) = safe_item_path(video_dir, rel) {
                candidates.push(path);
            }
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
        if !file_has_content(&path) {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|ext| crate::quiet_gallery::is_video_ext(ext))
            .unwrap_or_else(|| "mov".to_string());
        return Some((path, ext));
    }
    None
}

/// 合并旧伴生视频条目上可能存在的用户元数据，避免迁移丢信息（标签/文件夹/收藏/评分/备注/笔记）。
fn merge_companion_metadata(image: &mut ItemJson, video: &ItemJson) -> bool {
    let mut changed = false;
    for tag in &video.tags {
        if !image.tags.iter().any(|existing| existing == tag) {
            image.tags.push(tag.clone());
            changed = true;
        }
    }
    for folder in &video.folders {
        if !image.folders.contains(folder) {
            image.folders.push(folder.clone());
            changed = true;
        }
    }
    if video.favorite && !image.favorite {
        image.favorite = true;
        changed = true;
    }
    if image.note.trim().is_empty() && !video.note.trim().is_empty() {
        image.note = video.note.clone();
        changed = true;
    }
    if video.rating > image.rating {
        image.rating = video.rating;
        changed = true;
    }
    if image.image_notes.is_empty() && !video.image_notes.is_empty() {
        image.image_notes = video.image_notes.clone();
        changed = true;
    }
    if image.video_notes.is_empty() && !video.video_notes.is_empty() {
        image.video_notes = video.video_notes.clone();
        changed = true;
    }
    for source in &video.sources {
        if !image.sources.contains(source) {
            image.sources.push(source.clone());
            changed = true;
        }
    }
    changed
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
