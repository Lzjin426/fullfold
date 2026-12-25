//! 同步结果报告与面向用户的大白话摘要。

use chrono::{Local, TimeZone};

use crate::sync::merge::MergeReport;
use crate::sync::snapshot::Snapshot;
use crate::sync::engine::SyncOutcomeStatus;

pub(crate) fn recompute_asset_report(report: &mut MergeReport, local: &Snapshot, merged: &Snapshot) {
    report.added_assets.clear();
    report.updated_assets.clear();
    report.deleted_assets.clear();
    for (path, entry) in &merged.assets {
        match local.assets.get(path) {
            None => report.added_assets.push(path.clone()),
            Some(existing)
                if existing.sha != entry.sha
                    || existing.size != entry.size
                    || existing.chunked != entry.chunked =>
            {
                report.updated_assets.push(path.clone());
            }
            _ => {}
        }
    }
    for path in local.assets.keys() {
        if !merged.assets.contains_key(path) {
            report.deleted_assets.push(path.clone());
        }
    }
}

pub(crate) fn count_item_diff(target: &Snapshot, base: &Snapshot) -> usize {
    target
        .items
        .iter()
        .filter(|(id, item)| {
            base.items
                .get(*id)
                .map_or(true, |existing| {
                    existing.json_sha != item.json_sha || existing.path != item.path
                })
        })
        .count()
}

pub(crate) fn count_asset_diff(target: &Snapshot, base: &Snapshot) -> usize {
    target
        .assets
        .iter()
        .filter(|(path, entry)| {
            base.assets.get(*path).map_or(true, |existing| {
                existing.sha != entry.sha
                    || existing.size != entry.size
                    || existing.chunked != entry.chunked
            })
        })
        .count()
}

pub(crate) fn format_hhmm(now_ms: i64) -> String {
    Local
        .timestamp_millis_opt(now_ms)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
        .unwrap_or_else(|| "00:00".to_string())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_summary(
    status: &SyncOutcomeStatus,
    now_ms: i64,
    remote_name: &str,
    report: &MergeReport,
    uploaded_items: usize,
    uploaded_files: usize,
    downloaded_items: usize,
    downloaded_files: usize,
    base_missing_note: bool,
) -> String {
    let hhmm = format_hhmm(now_ms);
    let name = if remote_name.trim().is_empty() {
        "另一台设备"
    } else {
        remote_name.trim()
    };
    let mut extra = String::new();
    if !report.kept_both.is_empty() {
        extra.push_str(&format!("，{} 个文件保留双份", report.kept_both.len()));
    }
    if !report.conflicts.is_empty() {
        extra.push_str(&format!(
            "，{} 处正文冲突已保存待处理",
            report.conflicts.len()
        ));
    }
    if base_missing_note {
        extra.push_str("（基线不可用，已按首次合并处理）");
    }
    match status {
        SyncOutcomeStatus::UpToDate => "已是最新".to_string(),
        SyncOutcomeStatus::Uploaded { .. } => {
            format!("{hhmm} 已上传 {uploaded_items} 个条目、{uploaded_files} 个文件{extra}")
        }
        SyncOutcomeStatus::Downloaded { .. } => {
            let added = report.added_items.len();
            let updated = report.updated_items.len();
            let mut summary = format!("{hhmm} 从 {name} 同步 {added} 个新条目");
            if updated > 0 {
                summary.push_str(&format!("、更新 {updated} 个条目"));
            }
            summary.push_str(&format!("、{downloaded_files} 张图片{extra}"));
            let _ = downloaded_items;
            summary
        }
        SyncOutcomeStatus::Merged { .. } => format!(
            "{hhmm} 已合并 {name} 的更新并上传：{uploaded_items} 个条目、{uploaded_files} 个文件{extra}"
        ),
        SyncOutcomeStatus::Restored { .. } => "已恢复到所选版本".to_string(),
        SyncOutcomeStatus::Disabled => "同步已关闭".to_string(),
        SyncOutcomeStatus::Paused => "同步已暂停".to_string(),
        SyncOutcomeStatus::ScopeNotStarted => "尚未选择同步范围并开始同步".to_string(),
    }
}
