//! 快捷键展示与入口：跨平台键帽文案、组合提示与 `?` 直达快捷键设置。
//!
//! 全部命令默认绑定、自定义覆盖与冲突检测统一收口在 `crate::keymap`；
//! 展示界面在 `ui/settings/shortcuts.rs`。跨平台键帽经 `platform::caps()` 渲染，
//! 本文件不写 `target_os` 分支。

use gpui_kit::*;

use crate::platform::{caps, PlatformCaps};
use crate::ui::settings_modal::SettingsTab;
use crate::AppView;

pub(crate) use crate::keymap::{effective_chord, ShortcutGroupId};

/// 组合键提示文案（按显式平台能力渲染）：macOS「⌘C」/ 其他「Ctrl+C」。
pub(crate) fn combo_label_for_caps(key: &str, platform: PlatformCaps) -> String {
    format!("{}{key}", platform.mod_key_prefix)
}

/// 当前平台的组合键提示文案。
pub(crate) fn current_combo_label(key: &str) -> String {
    combo_label_for_caps(key, caps())
}

/// 当前命令生效键位的组合文本（跟随用户自定义改键实时变化）。
pub(crate) fn command_combo_label(command_id: &str) -> String {
    crate::keymap::command_combo_label(command_id)
}

/// Alt/Option + Shift + 字母的组合提示：macOS「⌥⇧S」/ 其他「Alt+Shift+S」。
pub(crate) fn alt_shift_label(key: &str) -> String {
    let platform = caps();
    let alt = platform.alt_key_cap;
    let shift = platform.shift_key_cap;
    if platform.is_macos {
        format!("{alt}{shift}{key}")
    } else {
        format!("{alt}+{shift}+{key}")
    }
}

/// 当前平台的删除键提示文案：macOS「⌫」/ 其他「Backspace」。
pub(crate) fn current_delete_label() -> &'static str {
    caps().delete_key_cap
}

/// 固定组合键（不对外开放改键，如 Shift+Enter）的平台化文本。
pub(crate) fn fixed_chord_label(wire: &str) -> String {
    crate::keymap::Chord::parse(wire)
        .map(|chord| chord.label(caps()))
        .unwrap_or_default()
}

/// `?` 快捷键入口的目标设置页签与初始筛选清理（生产路径与单测共用）。
pub(crate) fn open_shortcuts_target(
    shortcut_query: &mut String,
    language_open: &mut bool,
) -> SettingsTab {
    shortcut_query.clear();
    *language_open = false;
    SettingsTab::Shortcuts
}

impl AppView {
    /// 按 `?` 直接打开设置弹窗并切到「快捷键」页，清空旧词并聚焦搜索框。
    pub(crate) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.interaction.tag_picker_open = false;
        self.interaction.folder_picker_open = false;
        let tab = open_shortcuts_target(
            &mut self.window_controls.shortcut_query,
            &mut self.window_controls.settings_language_open,
        );
        self.window_controls
            .shortcut_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.switch_settings_tab(tab, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        alt_shift_label, combo_label_for_caps, current_delete_label, open_shortcuts_target,
    };
    use crate::platform::PlatformCaps;
    use crate::ui::settings_modal::SettingsTab;

    #[test]
    fn combo_and_delete_hints_follow_platform() {
        let mac = PlatformCaps::for_platform(true, false);
        let win = PlatformCaps::for_platform(false, true);
        assert_eq!(combo_label_for_caps("C", mac), "⌘C");
        assert_eq!(combo_label_for_caps("C", win), "Ctrl+C");
        assert_eq!(combo_label_for_caps(",", mac), "⌘,");
        assert_eq!(combo_label_for_caps(",", win), "Ctrl+,");
        assert_eq!(mac.delete_key_cap, "⌫");
        assert_eq!(win.delete_key_cap, "Backspace");
        assert_eq!(mac.enter_key_cap, "↩");
        assert_eq!(win.enter_key_cap, "Enter");
        assert_eq!(mac.ctrl_key_cap, "⌃");
        assert_eq!(win.ctrl_key_cap, "Ctrl");
        let _ = (alt_shift_label("S"), current_delete_label());
    }

    #[test]
    fn open_shortcuts_switches_to_settings_shortcuts_tab() {
        let mut query = String::from("shift");
        let mut lang_open = true;
        let tab = open_shortcuts_target(&mut query, &mut lang_open);
        assert_eq!(tab, SettingsTab::Shortcuts);
        assert!(query.is_empty());
        assert!(!lang_open);
    }
}
