//! 视频封面解析：按文件头嗅探放行静态图、兜底链、静态首帧回退与下载回执路径。
//!
//! - 视频专属封面链：`video.poster` → `<video poster>` → `files/videos/<vid>.{jpg,png,webp}`；
//! - 单视频条目可用 `item.cover` 兜底，多视频条目绝不串用文章配图；
//! - 真动图 / 无法判定的封面不直连 GPUI，改走条目静态首帧缩略图（与列表同源）。

use std::path::{Path, PathBuf};

use crate::api::{Item, ItemVideo};

/// 视频专属封面兜底文件名扩展顺序（与 core 抓取 / 抽帧落盘一致）。
const VIDEO_POSTER_FALLBACK_EXTS: [&str; 3] = ["jpg", "png", "webp"];
/// 下载回执兜底检查的固定封面文件名（覆盖旧条目 `files/cover.*` 与 `files/poster.*`）。
const DOWNLOAD_COVER_FILES: [&str; 8] = [
    "files/cover.jpg",
    "files/cover.jpeg",
    "files/cover.png",
    "files/cover.webp",
    "files/poster.jpg",
    "files/poster.jpeg",
    "files/poster.png",
    "files/poster.webp",
];

fn local_rel(rel: Option<&str>) -> Option<&str> {
    rel.map(str::trim)
        .filter(|rel| !rel.is_empty() && !rel.contains("://") && !rel.starts_with("//"))
}

fn safe_existing_file(dir: &Path, rel: &str) -> Option<PathBuf> {
    let path = crate::reader_frames::safe_local_join(dir, rel)?;
    path.is_file().then_some(path)
}

/// 是否可交给 GPUI `img()` 静态显示：按字节嗅探（带缓存，首帧后仅 stat），
/// 仅 Static 放行；动图与 Unknown 一律不放行，避免直连动图原件。
fn is_static_displayable(path: &Path) -> bool {
    crate::animated_images::is_safe_static_original(path)
}

/// 仅解析视频专属封面（不含条目级封面兜底）：按兜底链找首个**静态可显示**文件。
pub(crate) fn resolve_video_specific_poster(
    dir: Option<&Path>,
    video: Option<&ItemVideo>,
    poster_attr: Option<&str>,
) -> Option<PathBuf> {
    let dir = dir?;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(rel) = local_rel(video.and_then(|video| video.poster.as_deref())) {
        candidates.push(rel.to_string());
    }
    if let Some(rel) = local_rel(poster_attr) {
        candidates.push(rel.to_string());
    }
    if let Some(video_id) = video
        .map(|video| video.id.trim())
        .filter(|id| fullfold_core::valid_video_id(id))
    {
        for ext in VIDEO_POSTER_FALLBACK_EXTS {
            candidates.push(format!("files/videos/{video_id}.{ext}"));
        }
    }
    candidates.into_iter().find_map(|rel| {
        let path = safe_existing_file(dir, &rel)?;
        is_static_displayable(&path).then_some(path)
    })
}

/// 原位视频块 / 灯箱的完整封面解析：
/// 视频专属链 → 单视频条目 `item.cover`（须静态）→ 已缓存条目缩略图（静态首帧，与列表同源）。
///
/// 多视频条目绝不借用文章配图或文章派生缩略图（由 `effective_videos().len() > 1` 拦截）。
pub(crate) fn resolve_video_poster_for_item(
    dir: Option<&Path>,
    item: Option<&Item>,
    video: Option<&ItemVideo>,
    poster_attr: Option<&str>,
    cached_entry_thumb: Option<&Path>,
) -> Option<PathBuf> {
    let dir = dir?;
    if let Some(path) = resolve_video_specific_poster(Some(dir), video, poster_attr) {
        return Some(path);
    }
    let item = item?;
    if item.effective_videos().len() > 1 {
        return None;
    }
    if let Some(cover) = local_rel(item.cover.as_deref())
        && let Some(path) = safe_existing_file(dir, cover)
        && is_static_displayable(&path)
    {
        return Some(path);
    }
    if let Some(thumb) = cached_entry_thumb
        && thumb.is_file()
        && is_static_displayable(thumb)
    {
        return Some(thumb.to_path_buf());
    }
    None
}

/// 下载完成回执：视频槽位最终有效的专属封面相对路径。
///
/// 优先核对后台回传路径，再按 core 实际落盘位置 `files/videos/<vid>.{jpg,png,webp}` 兜底，
/// 不硬编码单一扩展名。
pub(crate) fn downloaded_video_poster_rel(
    item_dir: Option<&Path>,
    video_id: &str,
    summary_poster: Option<&str>,
) -> Option<String> {
    let dir = item_dir?;
    if let Some(rel) = local_rel(summary_poster)
        && safe_existing_file(dir, rel).is_some()
    {
        return Some(rel.to_string());
    }
    let video_id = video_id.trim();
    if fullfold_core::valid_video_id(video_id) {
        for ext in VIDEO_POSTER_FALLBACK_EXTS {
            let rel = format!("files/videos/{video_id}.{ext}");
            if safe_existing_file(dir, &rel).is_some() {
                return Some(rel);
            }
        }
    }
    None
}

/// 下载完成回执：列表 / 阅读器可用的条目封面相对路径（按真实文件核对）。
///
/// 依次接受：条目现有封面 → 视频专属封面（`files/videos/<vid>.jpg|png|webp` 等）
/// → `files/cover.*` / `files/poster.*` 兼容文件名；绝不只认固定的 `cover.jpg`。
pub(crate) fn downloaded_cover_rel(
    item_dir: Option<&Path>,
    video_id: &str,
    summary_poster: Option<&str>,
    summary_cover: Option<&str>,
) -> Option<String> {
    let dir = item_dir?;
    if let Some(rel) = local_rel(summary_cover)
        && safe_existing_file(dir, rel).is_some()
    {
        return Some(rel.to_string());
    }
    if let Some(rel) = downloaded_video_poster_rel(Some(dir), video_id, summary_poster) {
        return Some(rel);
    }
    DOWNLOAD_COVER_FILES
        .into_iter()
        .find(|rel| safe_existing_file(dir, rel).is_some())
        .map(str::to_string)
}
