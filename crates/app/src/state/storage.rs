//! 「设置 → 磁盘空间」交互状态：构成明细展开、清理在途与危险二次确认。

use std::sync::Arc;

use crate::api::{SafeCleanOutcome, TrashSnapshot};

/// 设置页内的危险二次确认类型（默认聚焦取消，回车不误删）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StorageConfirmKind {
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
            StorageConfirmKind::EmptyTrash { snapshot, .. } => snapshot
                .as_ref()
                .is_some_and(|snapshot| !snapshot.is_empty()),
        }
    }

    pub(crate) fn request_id(&self) -> u64 {
        match &self.kind {
            StorageConfirmKind::EmptyTrash { request_id, .. } => *request_id,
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
    /// 离线视频管理弹窗（方案 A）状态。
    pub video_manager: super::video_manager::VideoManagerState,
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

/// 设置卡片捕获阶段 `on_mouse_down_out`（点外按下）的裁决。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsOutsideDownAction {
    /// 非左键：不处理也不拦截。
    Ignore,
    /// 离线视频管理弹窗叠在设置卡片之上：点击交给管理弹窗自身（卡片/遮罩/确认层）处理，
    /// 设置页既不关闭也不拦截事件。
    DelegateToVideoManager,
    /// 仅收起设置页内的语言下拉。
    CloseLanguageDropdown,
    /// 收起翻译页局部浮层；没有浮层时关闭设置弹窗。
    CloseSettingsOrOverlay,
}

/// 设置卡片点外关闭的纯判定（便于回归）。
///
/// 离线视频管理弹窗是叠在设置卡片之上的独立模态（自带全窗遮罩，卡片尺寸大于设置卡片），
/// 其卡片边缘的勾选框、筛选/排序、底部批量条、行内释放与遮罩点击都会落在设置卡片外。
/// 设置卡片的 `on_mouse_down_out` 在捕获阶段先于气泡阶段执行，若不先让位，会直接
/// `close_settings`（同时关闭管理弹窗），用户点勾选框就会让整个设置页消失。
pub(crate) fn settings_outside_down_action(
    button_is_left: bool,
    video_manager_open: bool,
    language_open: bool,
) -> SettingsOutsideDownAction {
    if !button_is_left {
        return SettingsOutsideDownAction::Ignore;
    }
    if video_manager_open {
        return SettingsOutsideDownAction::DelegateToVideoManager;
    }
    if language_open {
        return SettingsOutsideDownAction::CloseLanguageDropdown;
    }
    SettingsOutsideDownAction::CloseSettingsOrOverlay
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

#[cfg(test)]
#[path = "../../tests/unit/video_manager_overlay_click_tests.rs"]
mod overlay_click_tests;
