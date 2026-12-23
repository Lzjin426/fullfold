//! 视频原文件识别与保护：合并前剥离视频资产、合并后还原、应用前按开关过滤。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::sync::snapshot::{resolve_item_relative, Snapshot};
use crate::sync::state::SyncError;

/// 视频原文件的常见扩展名（用于远端快照的路径启发式识别）。
const VIDEO_EXTENSIONS: &[&str] = &[
    ".mp4", ".mov", ".m4v", ".webm", ".mkv", ".avi", ".flv", ".wmv", ".mpg", ".mpeg", ".3gp",
    ".ogv", ".m2ts", ".ts",
];

pub(crate) fn extract_item_video_refs(
    json: &serde_json::Value,
    item_dir: &str,
    out: &mut BTreeSet<String>,
) {
    if let Some(file) = json.get("video_file").and_then(|value| value.as_str()) {
        if let Some(rel) = resolve_item_relative(item_dir, file) {
            out.insert(rel);
        }
    }
    if let Some(videos) = json.get("videos").and_then(|value| value.as_array()) {
        for video in videos {
            if let Some(file) = video.get("file").and_then(|value| value.as_str()) {
                if let Some(rel) = resolve_item_relative(item_dir, file) {
                    out.insert(rel);
                }
            }
        }
    }
}

pub(crate) fn is_video_asset_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(name) = lower.rsplit('/').next() else {
        return false;
    };
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let ext = &name[dot..];
    if !VIDEO_EXTENSIONS.contains(&ext) {
        return false;
    }
    lower.contains("/files/videos/")
        || lower.starts_with("files/videos/")
        || lower.contains("/files/original.")
        || lower.starts_with("files/original.")
}

pub(crate) fn collect_video_paths(snapshot: &Snapshot, root: Option<&Path>) -> BTreeSet<String> {
    let mut out = snapshot.excluded_video_paths.clone();
    for item in snapshot.items.values() {
        let dir = item
            .path
            .strip_suffix("/item.json")
            .unwrap_or(item.path.as_str());
        extract_item_video_refs(&item.json, dir, &mut out);
        if let Some(root) = root {
            if let Ok(bytes) = fs::read(root.join(&item.path)) {
                if let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    extract_item_video_refs(&raw, dir, &mut out);
                }
            }
        }
    }
    for path in snapshot.assets.keys() {
        if is_video_asset_path(path) {
            out.insert(path.clone());
        }
    }
    out
}

pub(crate) fn strip_video_assets(
    snapshot: &Snapshot,
    video_paths: &BTreeSet<String>,
) -> Result<Snapshot, SyncError> {
    let mut out = snapshot.clone();
    let mut changed = false;
    for path in video_paths {
        if out.assets.remove(path).is_some() {
            out.content_files.remove(path);
            changed = true;
        }
    }
    if changed {
        out.rebuild_tree()?;
    }
    Ok(out)
}

pub(crate) fn build_apply_target(
    merged: &Snapshot,
    local: &Snapshot,
    video_paths: &BTreeSet<String>,
    sync_videos: bool,
    root: &Path,
) -> Result<Snapshot, SyncError> {
    let mut target = merged.clone();
    if !sync_videos {
        let missing: Vec<String> = target
            .assets
            .keys()
            .filter(|path| video_paths.contains(*path) && !root.join(path).is_file())
            .cloned()
            .collect();
        if !missing.is_empty() {
            for path in &missing {
                target.assets.remove(path);
                target.content_files.remove(path);
            }
            target.rebuild_tree()?;
        }
    }
    for path in &local.excluded_video_paths {
        target.excluded_video_paths.insert(path.clone());
    }
    Ok(target)
}
