//! 首次同步进度展示映射（真实 `SyncProgress` + 暂停/容量不足/超限状态）。

use fullfold_core::sync::{SyncPhase, SyncProgress};

use super::scope::*;

/// 首次同步进度展示（真实 `SyncProgress` + 暂停/容量不足/超限状态映射）。
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeRunView {
    /// 当前阶段文案（如「正在扫描图库」「正在上传」）。
    pub phase: String,
    /// 百分比 0..=100。
    pub percent: u32,
    /// 进度条占比 0..=1。
    pub fraction: f32,
    /// 已扫描计数文案。
    pub scanned_label: String,
    /// 已上传计数文案。
    pub uploaded_label: String,
    /// 字节文案（`已上传 X / Y`）。
    pub bytes_label: String,
    /// 状态说明。
    pub status: String,
    /// 暂停/继续按钮文案（完成后为 None）。
    pub pause_label: Option<&'static str>,
    /// 暂停/继续按钮是否为主按钮（暂停中/空间不足时为 true）。
    pub pause_primary: bool,
    /// 是否已完成。
    pub done: bool,
    /// 是否因空间不足暂停。
    pub blocked: bool,
    /// 超限文件局部提示（其余继续，不阻断）。
    pub oversize_note: Option<String>,
}

/// 由真实进度与冻结/暂停状态推导首次同步展示。
#[allow(clippy::too_many_arguments)]
pub fn scope_run_view(
    selection: ScopeSelection,
    inventory: Option<ScopeInventory>,
    progress: Option<&SyncProgress>,
    paused: bool,
    completed: bool,
    quota_blocked: bool,
    provider: &str,
    skipped_oversize: usize,
) -> ScopeRunView {
    let inv = inventory.unwrap_or_default();
    let selected = inv.selected(selection);
    let total_count = selected.count;
    let total_bytes = selected.bytes;
    let oversize_note = (skipped_oversize > 0)
        .then(|| fullfold_core::sync::oversize_notice(skipped_oversize));
    if completed && !quota_blocked {
        return ScopeRunView {
            phase: "同步完成".to_string(),
            percent: 100,
            fraction: 1.0,
            scanned_label: format!("{} / {} 项", format_scope_count(total_count), format_scope_count(total_count)),
            uploaded_label: format!("{} / {} 项", format_scope_count(total_count), format_scope_count(total_count)),
            bytes_label: format!(
                "已上传 {} / {}",
                format_scope_size(total_bytes),
                format_scope_size(total_bytes)
            ),
            status: format!("所选内容已同步到 {provider}。"),
            pause_label: None,
            pause_primary: false,
            done: true,
            blocked: false,
            oversize_note,
        };
    }
    let Some(progress) = progress else {
        // 真实 507/配额失败后 apply_update 会清 progress；此时阻塞态不得退回「等待开始/暂停同步」。
        if quota_blocked {
            return ScopeRunView {
                phase: SCOPE_BLOCKED_PHASE.to_string(),
                percent: 0,
                fraction: 0.0,
                scanned_label: format!("0 / {} 项", format_scope_count(total_count)),
                uploaded_label: format!("0 / {} 项", format_scope_count(total_count)),
                bytes_label: format!("已上传 0 MB / {}", format_scope_size(total_bytes)),
                status: SCOPE_BLOCKED_NOTE.to_string(),
                pause_label: Some("继续同步"),
                pause_primary: true,
                done: false,
                blocked: true,
                oversize_note,
            };
        }
        let phase = if paused {
            "已暂停".to_string()
        } else {
            "等待开始".to_string()
        };
        return ScopeRunView {
            phase,
            percent: 0,
            fraction: 0.0,
            scanned_label: format!("0 / {} 项", format_scope_count(total_count)),
            uploaded_label: format!("0 / {} 项", format_scope_count(total_count)),
            bytes_label: format!("已上传 0 MB / {}", format_scope_size(total_bytes)),
            status: if paused {
                SCOPE_PAUSED_NOTE.to_string()
            } else {
                SCOPE_RUNNING_NOTE.to_string()
            },
            pause_label: Some(if paused { "继续同步" } else { "暂停同步" }),
            pause_primary: paused,
            done: false,
            blocked: false,
            oversize_note,
        };
    };
    let scanning = progress.phase == SyncPhase::Scanning;
    let scanned_total = progress.items_total.or(inv_selected_count(inv, selection));
    let scanned = match progress.phase {
        SyncPhase::Scanning => match scanned_total {
            Some(total) if total > 0 => format!(
                "{} / {} 项",
                format_scope_count(progress.items_scanned.min(total)),
                format_scope_count(total)
            ),
            _ => format!("已扫描 {} 条", format_scope_count(progress.items_scanned)),
        },
        _ => match scanned_total {
            Some(total) if total > 0 => format!(
                "{} / {} 项",
                format_scope_count(total),
                format_scope_count(total)
            ),
            _ => format!("已扫描 {} 条", format_scope_count(progress.items_scanned)),
        },
    };
    let mut fraction = if scanning {
        0.0
    } else if let Some(total) = progress.bytes_upload_total.filter(|t| *t > 0) {
        (progress.bytes_uploaded as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else if let Some(total) = progress.objects_total.filter(|t| *t > 0) {
        (progress.objects_done as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let uploaded_total_bytes = progress.bytes_upload_total.unwrap_or(total_bytes);
    let blocked = quota_blocked;
    if blocked {
        fraction = fraction.min(0.999);
    }
    let percent = (fraction * 100.0).floor() as u32;
    let mut phase = if scanning {
        "正在扫描图库".to_string()
    } else if progress.phase == SyncPhase::Uploading {
        if progress.detail.trim().is_empty() {
            "正在上传".to_string()
        } else {
            format!("正在上传 · {}", progress.detail.trim())
        }
    } else if progress.phase == SyncPhase::Downloading {
        "正在读取云端变更".to_string()
    } else {
        "正在完成同步".to_string()
    };
    let uploaded_label = match (scanning, progress.objects_total) {
        (true, _) => format!("0 / {} 项", format_scope_count(total_count)),
        (false, Some(total)) => format!(
            "{} / {} 个对象",
            format_scope_count(progress.objects_done.min(total)),
            format_scope_count(total)
        ),
        (false, None) => format!(
            "{} / {} 项",
            format_scope_count(progress.objects_done.min(total_count)),
            format_scope_count(total_count)
        ),
    };
    let bytes_label = if scanning {
        format!(
            "已扫描 {} / {}",
            format_scope_size(progress.bytes_scanned),
            format_scope_size(progress.bytes_total.unwrap_or(total_bytes))
        )
    } else {
        format!(
            "已上传 {} / {}",
            format_scope_size(progress.bytes_uploaded.min(uploaded_total_bytes)),
            format_scope_size(uploaded_total_bytes)
        )
    };
    let status = if blocked {
        SCOPE_BLOCKED_NOTE.to_string()
    } else if paused {
        SCOPE_PAUSED_NOTE.to_string()
    } else {
        SCOPE_RUNNING_NOTE.to_string()
    };
    if blocked {
        phase = SCOPE_BLOCKED_PHASE.to_string();
    } else if paused {
        phase = format!("已暂停 · {phase}");
    }
    let (pause_label, pause_primary) = if blocked || paused {
        (Some("继续同步"), true)
    } else {
        (Some("暂停同步"), false)
    };
    ScopeRunView {
        phase,
        percent: if blocked { percent.min(99) } else { percent },
        fraction,
        scanned_label: scanned,
        uploaded_label,
        bytes_label,
        status,
        pause_label,
        pause_primary,
        done: false,
        blocked,
        oversize_note,
    }
}

fn inv_selected_count(inv: ScopeInventory, selection: ScopeSelection) -> Option<usize> {
    let count = inv.selected(selection).count;
    (count > 0).then_some(count)
}
