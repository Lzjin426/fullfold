//! Main-window global search shortcut routing and input-method guards.
//!
//! 从 `keyboard.rs` 拆出，集中承载全局搜索快捷键判定、输入法组字态探测与窗口根捕获入口，
//! 让主键盘路由文件保持在体量红线内。

use crate::*;

/// 全局搜索快捷键的修饰键快照（纯逻辑可单测）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GlobalKeyMods {
    pub control: bool,
    pub platform: bool,
    pub alt: bool,
    pub shift: bool,
}

impl GlobalKeyMods {
    pub(crate) fn from_gpui(mods: Modifiers) -> Self {
        Self {
            control: mods.control,
            platform: mods.platform,
            alt: mods.alt,
            shift: mods.shift,
        }
    }
}

/// 全局搜索快捷键（macOS `Cmd+K` / Windows·Linux `Ctrl+K`）路由结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GlobalSearchShortcut {
    Open,
    Close,
    Ignore,
}

/// 主视图类别：仅用于回归测试显式覆盖所有主界面形态；全局搜索不因视图拒绝。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchShortcutView {
    StartupNoFocus,
    List,
    Gallery,
    Reader,
    ExternalRepo,
}

/// 指定生效和弦（默认 `mod+k`）时的全局搜索路由：模态层打开或 IME 组字时避让；
/// 面板已打开时再按一次立即关闭（绝不被输入法或焦点丢失吞掉）。
pub(crate) fn global_search_shortcut_action_for_chord(
    chord: &crate::keymap::Chord,
    key: &str,
    mods: GlobalKeyMods,
    mac: bool,
    panel_open: bool,
    modal_blocks_search: bool,
    ime_composing: bool,
) -> GlobalSearchShortcut {
    let key_mods = crate::keymap::KeyMods {
        control: mods.control,
        platform: mods.platform,
        alt: mods.alt,
        shift: mods.shift,
    };
    if !chord.matches(key, key_mods, mac) {
        return GlobalSearchShortcut::Ignore;
    }
    if modal_blocks_search {
        return GlobalSearchShortcut::Ignore;
    }
    if panel_open {
        return GlobalSearchShortcut::Close;
    }
    if ime_composing {
        return GlobalSearchShortcut::Ignore;
    }
    GlobalSearchShortcut::Open
}

/// 全局搜索快捷键的唯一判定（默认绑定版，保留纯函数单测）。
pub(crate) fn global_search_shortcut_action(
    key: &str,
    mods: GlobalKeyMods,
    panel_open: bool,
    modal_blocks_search: bool,
    ime_composing: bool,
) -> GlobalSearchShortcut {
    let chord = crate::keymap::Chord::parse("mod+k").expect("默认全局搜索和弦合法");
    global_search_shortcut_action_for_chord(
        &chord,
        key,
        mods,
        false,
        panel_open,
        modal_blocks_search,
        ime_composing,
    )
}

/// 视图无关的薄封装：各主视图下同一路由，防止未来误加视图级拦截。
pub(crate) fn global_search_shortcut_for_view(
    _view: SearchShortcutView,
    key: &str,
    mods: GlobalKeyMods,
    panel_open: bool,
    modal_blocks_search: bool,
    ime_composing: bool,
) -> GlobalSearchShortcut {
    global_search_shortcut_action(key, mods, panel_open, modal_blocks_search, ime_composing)
}

impl AppView {
    /// 任意输入框（搜索框、批注框、对话框输入框等）是否处于系统输入法组字态。
    pub(crate) fn any_input_composing(&self, cx: &mut Context<Self>) -> bool {
        if self.navigation.search.read(cx).is_composing() {
            return true;
        }
        if let Some(overlay) = &self.navigation.quick_jump {
            if overlay.input.read(cx).is_composing() {
                return true;
            }
        }
        if let Some(panel) = &self.navigation.search_panel {
            if panel.input.read(cx).is_composing() {
                return true;
            }
            if panel
                .v3
                .batch_popup
                .as_ref()
                .is_some_and(|b| b.input.read(cx).is_composing())
            {
                return true;
            }
        }
        if let Some(w) = &self.welcome {
            if w.name_input
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
            {
                return true;
            }
        }
        if self
            .clip_images
            .search
            .as_ref()
            .is_some_and(|i| i.read(cx).is_composing())
        {
            return true;
        }
        if self.window_controls.shortcut_search.read(cx).is_composing() {
            return true;
        }
        if self
            .proxy_host_input
            .as_ref()
            .is_some_and(|i| i.read(cx).is_composing())
            || self
                .proxy_port_input
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
            || self
                .feedback
                .description_input
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
        {
            return true;
        }
        if let Some(d) = &self.modal.dialog {
            if d.input.as_ref().is_some_and(|i| i.read(cx).is_composing()) {
                return true;
            }
        }
        if let Some(editing) = &self.interaction.editing {
            let composing = match &editing.input {
                EditInput::Single(i) => i.read(cx).is_composing(),
                EditInput::Multi(i) => i.read(cx).is_composing(),
            };
            if composing {
                return true;
            }
        }
        if let Some(clip) = &self.clip_reader {
            if clip
                .tag_input
                .as_ref()
                .is_some_and(|(i, _)| i.read(cx).is_composing())
            {
                return true;
            }
            if clip
                .editing_hl
                .as_ref()
                .is_some_and(|(_, i, _)| i.read(cx).is_composing())
            {
                return true;
            }
            if clip
                .find
                .input
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
            {
                return true;
            }
        }
        if let Some(edit) = &self.navigation.inline_folder {
            if edit.input.read(cx).is_composing() {
                return true;
            }
        }
        if let Some(crate::ui::inspector::popovers::InspectorPopover::Tags { input, .. }) =
            &self.navigation.inspector_popover
        {
            if input.read(cx).is_composing() {
                return true;
            }
        }
        if let Some(picker) = &self.navigation.icon_picker {
            if picker.search.read(cx).is_composing() || picker.custom.read(cx).is_composing() {
                return true;
            }
        }
        if let Some((input, _)) = &self.navigation.filter_picker.hex_input {
            if input.read(cx).is_composing() {
                return true;
            }
        }
        if let Some(input) = &self.quiet.apple.date_from_input {
            if input.read(cx).is_composing() {
                return true;
            }
        }
        if let Some(input) = &self.quiet.apple.date_to_input {
            if input.read(cx).is_composing() {
                return true;
            }
        }
        if let Some(editor) = &self.media_notes.editor {
            if editor.input.read(cx).is_composing() {
                return true;
            }
        }
        if self
            .quiet
            .external_mount
            .as_ref()
            .is_some_and(|dialog| dialog.name_input.read(cx).is_composing())
        {
            return true;
        }
        if let Some(q) = &self.quiet_integration.quiet_dialog {
            if q.title_input.read(cx).is_composing()
                || q.search_input.read(cx).is_composing()
                || q.obsidian.search_input.read(cx).is_composing()
            {
                return true;
            }
            if q
                .new_folder_input
                .as_ref()
                .is_some_and(|(i, _)| i.read(cx).is_composing())
                || q.obsidian
                    .new_folder_input
                    .as_ref()
                    .is_some_and(|(i, _)| i.read(cx).is_composing())
                || q.link_input
                    .as_ref()
                    .is_some_and(|(i, _)| i.read(cx).is_composing())
            {
                return true;
            }
        }
        false
    }

    /// 主窗口弹窗拥有键盘和焦点，搜索入口不能在其上打开面板。
    pub(crate) fn search_panel_blocked_by_modal(&self) -> bool {
        self.window_controls.settings_tab.is_some()
            || self.video.close_guard_open
            || self.modal.dialog.is_some()
    }

    /// 窗口根捕获阶段的全局搜索快捷键：先于任何子控件动作与冒泡处理，
    /// 没有焦点或焦点失联时也能稳定拉起/关闭面板。
    pub(crate) fn handle_global_search_capture(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = GlobalKeyMods::from_gpui(ev.keystroke.modifiers);
        let chord = crate::keymap::effective_chord_with(
            "search.panel",
            &self.settings.shortcut_overrides,
        )
        .unwrap_or_else(|| crate::keymap::Chord::parse("mod+k").expect("默认全局搜索和弦合法"));
        let action = global_search_shortcut_action_for_chord(
            &chord,
            ev.keystroke.key.as_str(),
            mods,
            crate::platform::caps().is_macos,
            self.navigation.search_panel.is_some(),
            self.search_panel_blocked_by_modal()
                || self.navigation.quick_jump.is_some()
                || self.quiet.external_mount.is_some(),
            self.any_input_composing(cx),
        );
        match action {
            GlobalSearchShortcut::Open => {
                self.open_search_panel(window, cx);
                cx.notify();
                true
            }
            GlobalSearchShortcut::Close => {
                self.close_search_panel(window, cx);
                cx.notify();
                true
            }
            GlobalSearchShortcut::Ignore => false,
        }
    }
}
