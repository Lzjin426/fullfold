//! macOS 应用菜单快捷键的主窗口路由：与既有键盘优先级链共用语义，
//! 不通过全局 GPUI KeyBinding 抢占按键（菜单里的 KeyBinding 仅用于展示）。

use crate::platform::app_menu::{AppMenuShortcut, classify_app_menu_shortcut};
use crate::*;

impl AppView {
    /// 主窗口更强的模态/录制/浮层是否应吞掉菜单的隐藏类快捷键。
    fn app_menu_shortcut_blocked(&mut self, cx: &mut Context<Self>) -> bool {
        self.shortcut_modal_blocks_focus()
            || !self.modal.recapture_queue.is_empty()
            || self.media_notes.editor.is_some()
            || self.clip_images.pick.is_some()
            || self.navigation.search_panel.is_some()
            || self.navigation.quick_jump.is_some()
            || self.navigation.popup.is_some()
            || self.navigation.context_menu.is_some()
            || self.image_adopt_flow.snapshot_menu.is_some()
            || self.quiet_integration.quiet_dialog.is_some()
            || self.migration.open
            || self.quiet.apple.arrange_menu_open
            || self.quiet.apple.filter_menu_open
            || self.quiet.apple.album_picker_open
            || self.quiet.apple.date_jump_open
            || self.window_controls.shortcut_recording.is_some()
            || self.window_controls.shortcut_conflict.is_some()
            || self.window_controls.shortcut_recording_error.is_some()
            || self.any_input_composing(cx)
    }

    /// 根捕获阶段的 macOS 应用菜单快捷键入口：必须在快捷键录制拦截之后调用，
    /// 确保录制态优先记录按键。命中菜单快捷键后由主窗口既有路由处理并消费事件，
    /// 避免原生菜单 key equivalent 回落穿透模态。
    pub(crate) fn handle_app_menu_shortcut_capture(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_macos = crate::platform::caps().is_macos;
        if !is_macos {
            return false;
        }
        let key = ev.keystroke.key.as_str();
        let mods = crate::keymap::KeyMods::from_gpui(ev.keystroke.modifiers);
        let settings_matches = self.shortcut_matches("settings.open", key, ev.keystroke.modifiers);
        let Some(action) =
            classify_app_menu_shortcut(key, mods, is_macos, ev.is_held, settings_matches)
        else {
            return false;
        };
        match action {
            AppMenuShortcut::ToggleSettings => {
                // 复用既有主窗口优先级链：设置已打开→关闭；Quiet 导出/搜索/确认等模态吞掉；
                // 普通状态→打开设置「通用」页。
                self.handle_key(ev, window, cx);
            }
            AppMenuShortcut::Hide => {
                if !self.app_menu_shortcut_blocked(cx) {
                    cx.hide();
                }
            }
            AppMenuShortcut::HideOthers => {
                if !self.app_menu_shortcut_blocked(cx) {
                    cx.hide_other_apps();
                }
            }
        }
        cx.stop_propagation();
        true
    }
}
