//! 设置弹窗的纯状态机辅助（Esc 分层、页签焦点衔接、关闭复位）。

use super::*;

/// 设置弹窗的 Esc 分层：IME 组字中优先放过输入法；语言下拉展开时先收起下拉；
/// 快捷键页有搜索词时先清搜索词；其余情况直接关闭设置弹窗。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsEscAction {
    IgnoreIme,
    CloseLanguageDropdown,
    ClearShortcutQuery,
    CloseSettings,
}

pub(crate) fn settings_esc_action(
    ime_composing: bool,
    language_dropdown_open: bool,
    in_shortcuts_tab: bool,
    shortcut_query_non_empty: bool,
) -> SettingsEscAction {
    if ime_composing {
        SettingsEscAction::IgnoreIme
    } else if language_dropdown_open {
        SettingsEscAction::CloseLanguageDropdown
    } else if in_shortcuts_tab && shortcut_query_non_empty {
        SettingsEscAction::ClearShortcutQuery
    } else {
        SettingsEscAction::CloseSettings
    }
}

/// 切换设置页签时的焦点衔接：切入快捷键页聚焦搜索框；离开带输入框的页签（快捷键 / 高级）
/// 时立刻交还 `grid_focus`，防止卸载输入框后焦点悬空导致 Esc / ⌘, 失灵。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTabFocusAction {
    FocusShortcutSearch,
    RestoreGridFocus,
    KeepCurrent,
}

pub(crate) fn settings_tab_focus_action(
    prev: Option<SettingsTab>,
    next: SettingsTab,
) -> SettingsTabFocusAction {
    if next == SettingsTab::Shortcuts {
        SettingsTabFocusAction::FocusShortcutSearch
    } else if matches!(
        prev,
        Some(
            SettingsTab::Shortcuts | SettingsTab::Advanced | SettingsTab::CloudSync
        )
    ) {
        SettingsTabFocusAction::RestoreGridFocus
    } else {
        SettingsTabFocusAction::KeepCurrent
    }
}

/// 关闭设置时的纯状态复位（与 `InputState` 清空及 `grid_focus` 归还共同构成唯一关闭路径）。
pub(crate) fn clear_settings_close_state(
    settings_tab: &mut Option<SettingsTab>,
    language_open: &mut bool,
    shortcut_query: &mut String,
) {
    *settings_tab = None;
    *language_open = false;
    shortcut_query.clear();
}

