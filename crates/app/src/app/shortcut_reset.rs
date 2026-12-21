//! 重置全部自定义按键，只保留一次可恢复的快照。
use crate::*;

impl AppView {
    pub(crate) fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        let mut overrides = self.settings.shortcut_overrides.clone();
        if keymap::reset_all_overrides(&mut overrides) {
            let before = self.settings.shortcut_overrides.clone();
            self.apply_shortcut_settings(overrides, self.settings.global_capture_hotkey, None, cx);
            if self.settings.shortcut_overrides.is_empty() {
                self.window_controls.shortcut_reset_undo = Some(before);
            }
        } else if let Some(previous) = self.window_controls.shortcut_reset_undo.clone() {
            self.apply_shortcut_settings(previous, self.settings.global_capture_hotkey, None, cx);
        }
    }
}
