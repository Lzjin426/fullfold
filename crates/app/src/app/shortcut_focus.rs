//! Window-level shortcuts, alongside the existing input and modal dispatch.

use crate::*;

fn next_region(
    count: usize,
    current: Option<usize>,
    backwards: bool,
    blocked: bool,
) -> Option<usize> {
    if blocked {
        return None;
    }
    match (count, current, backwards) {
        (0, _, _) => None,
        (count, Some(index), true) => Some((index + count - 1) % count),
        (count, Some(index), false) => Some((index + 1) % count),
        (count, None, true) => Some(count - 1),
        (_, None, false) => Some(0),
    }
}

impl AppView {
    /// 版本历史共享弹窗是否打开（供焦点/快捷键背景锁使用；Wasm 无云同步）。
    pub(crate) fn cloud_sync_history_modal_open(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            self.cloud_sync.history_open
        }
        #[cfg(target_family = "wasm")]
        {
            false
        }
    }

    pub(super) fn shortcut_modal_blocks_focus(&self) -> bool {
        matches!(
            self.key_scope(),
            crate::app::key_scope::KeyScope::TextEntry(_)
                | crate::app::key_scope::KeyScope::Overlay(_)
        ) || self.window_controls.settings_tab.is_some()
            || self.cloud_sync_history_modal_open()
            || self.migration.open
            || self.video.close_guard_open
            || self.video.lightbox.is_some()
            || self.welcome.is_some()
            || self.pair_prompt.is_some()
            || self.modal.dialog.is_some()
            || self.modal.overlay.is_some()
            || self.modal.image_preview.is_some()
            || self.reader.is_some()
            || self.quiet_integration.quiet_dialog.is_some()
            || self.quiet_integration.quiet_versions.is_some()
            || self.quiet.repo_picker.is_some()
            || self.quiet.obsidian_picker.is_some()
            || self.interaction.tag_picker_open
            || self.interaction.folder_picker_open
            || self.interaction.editing.is_some()
            || self.clip_reader.as_ref().is_some_and(|clip| {
                clip.tag_input.is_some()
                    || clip.editing_hl.is_some()
                    || clip.archive_confirm_open
                    || clip.bottom_folder_open || clip.bottom_tags_expanded
                    || clip.typography_open
            })
    }

    fn inspector_shortcut_visible(&self) -> bool {
        self.chrome.inspector_spring.target > 0.5
            && self.chrome.inspector_spring.value > 0.5
            && !self.quiet_gallery_active()
            && !self.collection.selection.is_empty()
    }

    pub(super) fn handle_focus_cycle(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let command = crate::keymap::window_command(
            key,
            crate::keymap::KeyMods::from_gpui(mods),
            crate::platform::caps(),
            &self.settings.shortcut_overrides,
        );
        if self.navigation.icon_picker.is_some()
            && key == "tab"
            && !mods.platform
            && !mods.control
            && !mods.alt
            && !self.any_input_composing(cx)
        {
            self.cycle_icon_picker_focus(window, cx, mods.shift);
            cx.stop_propagation();
            return true;
        }
        if (self.navigation.popup.is_some() || self.navigation.context_menu.is_some())
            && !self.quiet_gallery_active()
            && key == "tab"
            && !mods.platform
            && !mods.control
            && !mods.alt
            && !self.any_input_composing(cx)
        {
            if mods.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
            return true;
        }
        let editing_key = !mods.platform
            && !mods.control
            && !mods.alt
            && !mods.shift
            && matches!(
                key,
                "up" | "down" | "enter" | "space" | "pageup" | "pagedown" | "home" | "end"
            );
        if (command.is_none() && !editing_key) || self.any_input_composing(cx) {
            return false;
        }
        let blocked = self.shortcut_modal_blocks_focus()
            || self.navigation.search_panel.is_some()
            || self.navigation.quick_jump.is_some()
            || self.navigation.popup.is_some()
            || self.navigation.context_menu.is_some();
        match command {
            Some("window.minimize" | "window.close" | "window.fullscreen") => {
                if blocked || ev.is_held {
                    return true;
                }
                match command {
                    Some("window.minimize") => window.minimize_window(),
                    Some("window.close") if crate::platform::caps().is_windows => return false,
                    Some("window.close") => self.request_window_close(window, cx),
                    Some("window.fullscreen") => window.toggle_fullscreen(),
                    _ => unreachable!(),
                }
                return true;
            }
            _ => {}
        }
        if blocked && !matches!(command, Some("focus.next" | "focus.previous")) {
            return false;
        }

        let collection_visible = self.space != AppSpace::Clips || !self.clip_focus_mode;
        let sidebar_visible = collection_visible && !self.chrome.sidebar_collapsed;
        if editing_key {
            if sidebar_visible
                && self.sidebar_focus.is_focused(window)
                && self.handle_sidebar_focus_key(key, window, cx)
            {
                return true;
            }
            if self.inspector_shortcut_visible() && self.inspector_focus.is_focused(window) {
                if !ev.is_held && matches!(key, "enter" | "space") {
                    self.open_picker_for_selection(true, window, cx);
                    return true;
                }
                let scroll = &self.inspector_focus_scroll;
                let mut offset = scroll.offset();
                let page = scroll.bounds().size.height;
                let limit = scroll.max_offset().y.abs();
                offset.y = match key {
                    "up" => offset.y + px(32.),
                    "down" => offset.y - px(32.),
                    "pageup" => offset.y + page,
                    "pagedown" => offset.y - page,
                    "home" => px(0.),
                    "end" => -limit,
                    _ => return true,
                }
                .clamp(-limit, px(0.));
                scroll.set_offset(offset);
                cx.notify();
                return true;
            }
            if !ev.is_held && matches!(key, "enter" | "space") {
                if self.toolbar_search_focus.is_focused(window) {
                    self.open_search_panel(window, cx);
                    return true;
                }
                if self.reader_find_focus.is_focused(window) && self.reader_find_available() {
                    self.open_reader_find(window, cx);
                    return true;
                }
            }
        }
        if !matches!(command, Some("focus.next" | "focus.previous")) {
            return false;
        }
        if ev.is_held {
            return true;
        }

        let mut regions = Vec::with_capacity(5);
        if sidebar_visible {
            regions.push(self.sidebar_focus.clone());
        }
        if collection_visible && !self.quiet_gallery_active() {
            regions.push(self.toolbar_search_focus.clone());
            if !self.collection.items.is_empty() {
                regions.push(self.collection_focus.clone());
            }
        }
        if self.reader_find_available() {
            let find = &self.clip_reader.as_ref().expect("available reader").find;
            if find.open
                && let Some(input) = &find.input
            {
                regions.push(input.read(cx).focus_handle(cx));
            } else {
                regions.push(self.reader_find_focus.clone());
            }
        }

        if self.inspector_shortcut_visible() {
            regions.push(self.inspector_focus.clone());
        }

        let current = regions
            .iter()
            .position(|region| region.contains_focused(window, cx));
        if let Some(index) = next_region(
            regions.len(),
            current,
            command == Some("focus.previous"),
            blocked,
        ) {
            let next = &regions[index];
            if *next == self.sidebar_focus {
                self.focus_sidebar_navigation(window, cx);
            } else {
                next.focus(window, cx);
            }
            cx.notify();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::next_region;

    #[test]
    fn cycles_only_available_regions() {
        assert_eq!(next_region(0, None, false, false), None);
        assert_eq!(next_region(1, Some(0), true, false), Some(0));
        assert_eq!(next_region(3, None, false, false), Some(0));
        assert_eq!(next_region(3, None, true, false), Some(2));
        assert_eq!(next_region(3, Some(2), false, false), Some(0));
        assert_eq!(next_region(3, Some(0), true, false), Some(2));
        assert_eq!(next_region(3, Some(0), true, true), None);
    }
}
