//! 「设置 → 磁盘空间」交互状态：构成明细展开、清理在途与危险二次确认。

use std::sync::Arc;

use crate::api::{SafeCleanOutcome, TrashSnapshot, VideoReleaseTarget};

/// 设置页内的危险二次确认类型（默认聚焦取消，回车不误删）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StorageConfirmKind {
    /// 释放网页剪藏下载的离线视频（目标集合在打开确认时锁定）。
    ReleaseVideos {
        request_id: u64,
        targets: Vec<VideoReleaseTarget>,
        bytes: u64,
    },
    /// 清空回收站（先取整库快照，确认时提交锁定快照并锁内复核）。
    EmptyTrash {
        stamp: String,
        request_id: u64,
        snapshot: Option<Arc<TrashSnapshot>>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct StorageConfirm {
    pub kind: StorageConfirmKind,
    /// 当前焦点是否在危险确认按钮；默认 false（安全停在「取消」）。
    pub confirm_focused: bool,
    pub busy: bool,
    pub error: Option<String>,
}

impl StorageConfirm {
    pub(crate) fn release_videos(
        request_id: u64,
        targets: Vec<VideoReleaseTarget>,
        bytes: u64,
    ) -> Self {
        Self {
            kind: StorageConfirmKind::ReleaseVideos {
                request_id,
                targets,
                bytes,
            },
            confirm_focused: false,
            busy: false,
            error: None,
        }
    }

    pub(crate) fn empty_trash(stamp: String, request_id: u64) -> Self {
        Self {
            kind: StorageConfirmKind::EmptyTrash {
                stamp,
                request_id,
                snapshot: None,
            },
            confirm_focused: false,
            busy: false,
            error: None,
        }
    }

    pub(crate) fn can_confirm(&self) -> bool {
        if self.busy {
            return false;
        }
        match &self.kind {
            StorageConfirmKind::ReleaseVideos { targets, .. } => !targets.is_empty(),
            StorageConfirmKind::EmptyTrash { snapshot, .. } => snapshot
                .as_ref()
                .is_some_and(|snapshot| !snapshot.is_empty()),
        }
    }

    pub(crate) fn request_id(&self) -> u64 {
        match &self.kind {
            StorageConfirmKind::ReleaseVideos { request_id, .. }
            | StorageConfirmKind::EmptyTrash { request_id, .. } => *request_id,
        }
    }
}

/// 设置 → 磁盘空间的界面状态（切库时整体复位）。
#[derive(Debug, Default)]
pub(crate) struct StorageUiState {
    /// 构成明细是否展开。
    pub breakdown_open: bool,
    /// 安全清理请求号（在途时禁用重复点击并匹配迟到回包）。
    pub clean_request_id: Option<u64>,
    /// 当前危险二次确认。
    pub confirm: Option<StorageConfirm>,
}

impl StorageUiState {
    pub(crate) fn clean_pending(&self) -> bool {
        self.clean_request_id.is_some()
    }
}

/// 二次确认弹层的按键裁决（纯函数便于回归）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StorageConfirmKeyAction {
    Ignore,
    Cancel,
    ToggleFocus,
    Confirm,
}

pub(crate) fn storage_confirm_key_action(
    key: &str,
    is_held: bool,
    has_modifier: bool,
    confirm: &StorageConfirm,
) -> StorageConfirmKeyAction {
    if is_held || has_modifier {
        return StorageConfirmKeyAction::Ignore;
    }
    match key {
        "escape" => {
            if confirm.busy {
                StorageConfirmKeyAction::Ignore
            } else {
                StorageConfirmKeyAction::Cancel
            }
        }
        "tab" | "left" | "right" => {
            if confirm.can_confirm() || !confirm.busy {
                StorageConfirmKeyAction::ToggleFocus
            } else {
                StorageConfirmKeyAction::Ignore
            }
        }
        "enter" | "return" | "space" => {
            if confirm.busy {
                StorageConfirmKeyAction::Ignore
            } else if confirm.confirm_focused && confirm.can_confirm() {
                StorageConfirmKeyAction::Confirm
            } else {
                // 默认焦点在取消；快照未就绪或空回收站时回车也只取消/无操作，绝不误删。
                StorageConfirmKeyAction::Cancel
            }
        }
        _ => StorageConfirmKeyAction::Ignore,
    }
}

/// 安全清理完成后的温和提示文案（按真实结果，不误报）。
pub(crate) fn safe_clean_notice(outcome: &SafeCleanOutcome) -> String {
    if outcome.failed > 0 && outcome.freed_bytes == 0 && outcome.removed_files == 0 {
        return crate::i18n::t("安全清理未完成：有文件正被占用或无法删除").to_string();
    }
    if outcome.failed > 0 {
        return crate::i18n::tf(
            "已安全清理并释放 {bytes}，{failed} 个文件未能删除",
            &[
                ("bytes", crate::video_intake::bytes_label(outcome.freed_bytes)),
                ("failed", outcome.failed.to_string()),
            ],
        );
    }
    if outcome.freed_bytes == 0 && outcome.removed_files == 0 {
        return crate::i18n::t("没有可安全清理的临时缓存").to_string();
    }
    crate::i18n::tf(
        "已安全清理，释放 {bytes}",
        &[("bytes", crate::video_intake::bytes_label(outcome.freed_bytes))],
    )
}

/// 回收站行摘要（如 `3 项 · 215.0 MB`）。
pub(crate) fn trash_usage_summary(count: usize, bytes: u64) -> String {
    if count == 0 {
        return crate::i18n::t("空").to_string();
    }
    crate::i18n::tf(
        "{count} 项 · {bytes}",
        &[
            ("count", count.to_string()),
            ("bytes", crate::video_intake::bytes_label(bytes)),
        ],
    )
}

#[cfg(test)]
#[path = "../../tests/unit/storage_state_tests.rs"]
mod tests;
