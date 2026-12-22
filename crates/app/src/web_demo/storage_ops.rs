//! 网页演示内存库的磁盘空间统计与离线视频释放空实现。

use crate::api::{
    DiskSpaceReport, Item, ItemKind, VideoReleaseOutcome, VideoReleaseTarget,
};

pub(super) fn report(items: &[Item]) -> DiskSpaceReport {
    let mut report = DiskSpaceReport::default();
    for item in items {
        if item.deleted_at.is_some() {
            report.trash_count += 1;
            report.trash_bytes = report.trash_bytes.saturating_add(item.bytes);
            continue;
        }
        match item.kind {
            ItemKind::Article => {
                report.web_clip_bytes = report.web_clip_bytes.saturating_add(item.bytes);
            }
            ItemKind::Video => {
                report.clipped_video_bytes = report.clipped_video_bytes.saturating_add(item.bytes);
            }
            ItemKind::Image => {
                let local = item.source_path.is_some() || item.source_url.is_none();
                if local {
                    report.local_images_bytes =
                        report.local_images_bytes.saturating_add(item.bytes);
                } else {
                    report.web_clip_bytes = report.web_clip_bytes.saturating_add(item.bytes);
                }
            }
        }
    }
    report.total_bytes = report
        .clipped_video_bytes
        .saturating_add(report.web_clip_bytes)
        .saturating_add(report.local_images_bytes)
        .saturating_add(report.external_cache_bytes)
        .saturating_add(report.redundant_cache_bytes)
        .saturating_add(report.library_thumbs_bytes)
        .saturating_add(report.library_records_bytes);
    report
}

pub(super) fn release(targets: &[VideoReleaseTarget]) -> VideoReleaseOutcome {
    VideoReleaseOutcome {
        skipped_ineligible: targets.len(),
        ..Default::default()
    }
}
