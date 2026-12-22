//! 网页剪藏触发按需/自动离线下载的纯逻辑：筛选未就绪视频槽位与生成去重下载计划。

use std::collections::BTreeSet;

use crate::api::{ItemId, ItemVideo};

/// 列出尚未就绪的视频槽位 ID：仅当元数据有本地文件且真实文件存在非空才视为已就绪。
/// 已就绪槽位、空 ID 与重复 ID 不进入待下载列表。
pub(crate) fn unready_video_slot_ids(
    videos: &[ItemVideo],
    mut is_ready: impl FnMut(&str) -> bool,
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut pending = Vec::new();
    for video in videos {
        let id = video.id.trim();
        if id.is_empty() {
            continue;
        }
        let ready = video
            .file
            .as_deref()
            .map(str::trim)
            .filter(|rel| !rel.is_empty())
            .is_some_and(&mut is_ready);
        if seen.insert(id.to_string()) && !ready {
            pending.push(id.to_string());
        }
    }
    pending
}

/// 剪藏落库后的自动下载计划：设置开启时展平并去重 `(条目, 视频槽位)`，关闭时恒为空。
pub(crate) fn capture_saved_auto_download_plan(
    enabled: bool,
    captured: &[(ItemId, Vec<String>)],
) -> Vec<(ItemId, String)> {
    if !enabled {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut plan = Vec::new();
    for (item_id, video_ids) in captured {
        if item_id.trim().is_empty() {
            continue;
        }
        for raw in video_ids {
            let video_id = raw.trim();
            if video_id.is_empty() {
                continue;
            }
            if seen.insert((item_id.clone(), video_id.to_string())) {
                plan.push((item_id.clone(), video_id.to_string()));
            }
        }
    }
    plan
}

#[cfg(test)]
#[path = "../../tests/unit/video_capture_auto_download_tests.rs"]
mod tests;
