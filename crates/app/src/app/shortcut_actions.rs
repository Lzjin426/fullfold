//! 快捷键运行时：生效键位匹配、录制/冲突/恢复默认的状态流转与主界面命令分发。
//!
//! 真实键盘入口只经 `matched_shortcut` 查 `keymap` 生效表；设置页录制、持久化与
//! 全局热键重注册共用同一套纯逻辑，避免展示表与真实绑定脱节。

use std::collections::BTreeMap;

use crate::keymap::{self, Chord, KeyMods, PendingConflict};
use crate::*;

#[cfg(not(target_family = "wasm"))]
pub(super) fn install_system_hotkeys(cx: &mut App, settings: &Settings) {
    use crate::hotkey::{Runtime, SEARCH, VISIBILITY};
    let (tx, rx) = async_channel::unbounded();
    cx.set_global(Runtime::new(tx, &settings.shortcut_overrides, settings.global_capture_hotkey));
    cx.on_app_quit(|cx| {
        cx.remove_global::<Runtime>();
        async {}
    }).detach();

    cx.on_window_closed(|cx, closed| {
        if cx.try_global::<super::run::MainWindow>().is_some_and(|main| main.handle.window_id() == closed) {
            cx.remove_global::<super::run::MainWindow>();
            if cx.has_global::<Runtime>() {
                cx.global_mut::<Runtime>().set_capture_window_open(false);
            }
        }
    }).detach();

    cx.spawn(async move |cx| {
        while let Ok(press) = rx.recv().await {
            let token = press.token;
            let target = cx.update(|cx| {
                let action = cx.try_global::<Runtime>()?.activated(token)?;
                let main = super::run::main_window(cx);
                let opening = if main.is_none() && matches!(action, SEARCH | VISIBILITY) {
                    Some(super::run::open_main_window_with_focus(cx, false))
                } else {
                    None
                };
                Some((action, main, opening))
            });
            let Some((action, mut main, opening)) = target else { continue; };
            let opened = opening.is_some();
            if let Some(opening) = opening {
                if let Err(error) = opening.await {
                    crate::logging::line("ERROR", &error);
                    continue;
                }
                main = cx.update(|cx| super::run::main_window(cx));
            }
            if let Some(main) = main {
                let _ = main.handle.update(cx, |_, window, cx| {
                    if cx.try_global::<Runtime>().and_then(|runtime| runtime.activated(token)) != Some(action) {
                        return;
                    }
                    let _ = main.view.update(cx, |view, cx| {
                        view.handle_system_hotkey(action, press.x11_time, opened, window, cx);
                    });
                });
            }
        }
    })
    .detach();
}

/// 旧文章阅读叠层的快捷键动作：Esc 关闭；复制走 `item.copy` 的当前生效绑定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReaderOverlayAction {
    Close,
    Copy,
}

/// 纯判定：阅读叠层按键 → 动作（跟随 `item.copy` 自定义改键）。
pub(crate) fn reader_overlay_action(
    key: &str,
    mods: KeyMods,
    mac: bool,
    overrides: &BTreeMap<String, String>,
) -> Option<ReaderOverlayAction> {
    match key {
        "escape" => Some(ReaderOverlayAction::Close),
        _ if keymap::command_matches_with("item.copy", key, mods, mac, overrides) => {
            Some(ReaderOverlayAction::Copy)
        }
        _ => None,
    }
}

impl AppView {
    pub(crate) fn shortcut_override_map(&self) -> &BTreeMap<String, String> {
        &self.settings.shortcut_overrides
    }

    /// 当前生效绑定是否命中某个命令（真实分发与设置页录制共用）。
    pub(crate) fn shortcut_matches(&self, command_id: &str, key: &str, mods: Modifiers) -> bool {
        keymap::command_matches_with(
            command_id,
            key,
            KeyMods::from_gpui(mods),
            crate::platform::caps().is_macos,
            &self.settings.shortcut_overrides,
        )
    }

    /// 当前作用域下按下的键命中的唯一命令（展示表与真实分发共用同一份 scope 数据）。
    pub(crate) fn matched_shortcut(
        &self,
        key: &str,
        mods: Modifiers,
    ) -> Option<&'static keymap::CommandSpec> {
        crate::app::key_scope::matched_command_in(
            self.key_scope(),
            key,
            KeyMods::from_gpui(mods),
            crate::platform::caps().is_macos,
            &self.settings.shortcut_overrides,
        )
    }

    // ---------- 录制 / 冲突 / 重置 ----------

    pub(crate) fn begin_shortcut_recording(
        &mut self,
        command_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spec) = keymap::find_command(command_id) else {
            return;
        };
        if !spec.editable || !keymap::command_supported_on(spec, crate::platform::caps()) {
            self.window_controls.shortcut_recording = None;
            self.window_controls.shortcut_recording_error = None;
            return;
        }
        self.window_controls.shortcut_recording = Some(spec.id.to_string());
        self.window_controls.shortcut_conflict = None;
        self.window_controls.shortcut_recording_error = None;
        // 让根焦点承接按键，避免设置页搜索框抢走录制键。
        self.grid_focus.focus(window, cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub(crate) fn cancel_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        self.window_controls.shortcut_recording = None;
        self.window_controls.shortcut_conflict = None;
        self.window_controls.shortcut_recording_error = None;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 根捕获阶段的录制拦截：录制/冲突待确认期间消费全部按键，绝不穿透业务命令。
    pub(crate) fn handle_shortcut_recording_capture(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.window_controls.settings_tab.is_none() {
            if self.window_controls.shortcut_recording.is_some()
                || self.window_controls.shortcut_conflict.is_some()
                || self.window_controls.shortcut_recording_error.is_some()
            {
                self.window_controls.shortcut_recording = None;
                self.window_controls.shortcut_conflict = None;
                self.window_controls.shortcut_recording_error = None;
            }
            return false;
        }
        if self.window_controls.shortcut_conflict.is_some() {
            if !ev.is_held {
                match ev.keystroke.key.as_str() {
                    "escape" => self.cancel_shortcut_recording(cx),
                    "enter" | "return" => self.confirm_shortcut_conflict(cx),
                    _ => {}
                }
            }
            return true;
        }
        let Some(command_id) = self.window_controls.shortcut_recording.clone() else {
            return false;
        };
        if ev.is_held {
            return true;
        }
        let key = ev.keystroke.key.as_str();
        if key == "escape" {
            self.cancel_shortcut_recording(cx);
            return true;
        }
        let mods = KeyMods::from_gpui(ev.keystroke.modifiers);
        let platform = crate::platform::caps();
        if !platform.is_macos && mods.platform
            && keymap::find_command(&command_id).is_some_and(|spec| spec.is_system())
        {
            self.reject_shortcut_recording(&command_id, "全局热键暂不支持 Windows 或 Super 键", cx);
            return true;
        }
        let Some(chord) = Chord::from_event(key, mods, platform.is_macos) else {
            // 纯修饰键：继续等待主键。
            return true;
        };
        if let Err(error) = keymap::validate_recorded_chord(&command_id, &chord) {
            self.reject_shortcut_recording(&command_id, error, cx);
            return true;
        }
        if !chord.is_recordable() {
            // 非法裸键：保留录制态等待有效组合键。
            return true;
        }
        self.apply_recorded_chord(&command_id, chord, cx);
        true
    }

    /// 录制到不可用键位：保留录制态并在原地提示原因，不落盘也不进入冲突确认。
    fn reject_shortcut_recording(
        &mut self,
        command_id: &str,
        error: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.window_controls.shortcut_recording = Some(command_id.to_string());
        self.window_controls.shortcut_conflict = None;
        self.window_controls.shortcut_recording_error = Some(error);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 接收录制到的新和弦：无冲突直接落盘；有冲突进入待确认替换态。
    pub(crate) fn apply_recorded_chord(
        &mut self,
        command_id: &str,
        chord: Chord,
        cx: &mut Context<Self>,
    ) {
        let Some(spec) = keymap::find_command(command_id) else {
            self.cancel_shortcut_recording(cx);
            return;
        };
        if !spec.editable || !keymap::command_supported_on(spec, crate::platform::caps()) {
            return;
        }
        if spec.is_system()
            && let Some(reason) = crate::hotkey::unavailable_reason()
        {
            self.reject_shortcut_recording(spec.id, reason, cx);
            return;
        }
        if let Err(error) = keymap::validate_recorded_chord(spec.id, &chord) {
            self.reject_shortcut_recording(spec.id, error, cx);
            return;
        }
        if !chord.is_recordable() {
            return;
        }
        self.window_controls.shortcut_recording_error = None;
        let current = keymap::effective_chord_with(spec.id, &self.settings.shortcut_overrides);
        if current.as_ref() == Some(&chord) {
            self.cancel_shortcut_recording(cx);
            return;
        }
        if let Some(conflict) =
            keymap::find_conflict(spec.id, &chord, &self.settings.shortcut_overrides)
        {
            if !conflict.editable || current.as_ref().is_none_or(|old| {
                keymap::validate_recorded_chord(conflict.id, old).is_err()
            }) {
                self.reject_shortcut_recording(spec.id, "此按键已在使用，请换一组按键", cx);
                return;
            }
            self.window_controls.shortcut_recording = None;
            self.window_controls.shortcut_recording_error = None;
            self.window_controls.shortcut_conflict = Some(PendingConflict {
                command_id: spec.id,
                chord,
                conflict_id: conflict.id,
            });
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            cx.notify();
            return;
        }
        let mut overrides = self.settings.shortcut_overrides.clone();
        keymap::write_override(&mut overrides, spec.id, &chord);
        self.apply_shortcut_settings(overrides, self.settings.global_capture_hotkey, Some(spec.id), cx);
    }

    /// 开发/测试入口：按 wire 和弦应用改键。
    pub(crate) fn apply_shortcut_wire(
        &mut self,
        command_id: &str,
        wire: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(chord) = Chord::parse(wire) else {
            return;
        };
        self.window_controls.shortcut_recording = Some(command_id.to_string());
        self.apply_recorded_chord(command_id, chord, cx);
    }

    /// 冲突提示中的「替换」：新和弦归当前命令，旧键位交换给冲突命令，不丢任何绑定。
    pub(crate) fn confirm_shortcut_conflict(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.window_controls.shortcut_conflict.clone() else {
            return;
        };
        let mut overrides = self.settings.shortcut_overrides.clone();
        keymap::apply_conflict_swap(&mut overrides, &pending);
        self.apply_shortcut_settings(overrides, self.settings.global_capture_hotkey, Some(pending.command_id), cx);
    }

    pub(crate) fn dismiss_shortcut_conflict(&mut self, cx: &mut Context<Self>) {
        self.window_controls.shortcut_conflict = None;
        self.window_controls.shortcut_recording = None;
        self.window_controls.shortcut_recording_error = None;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub(crate) fn reset_shortcut_command(&mut self, command_id: &str, cx: &mut Context<Self>) {
        let mut overrides = self.settings.shortcut_overrides.clone();
        if keymap::reset_override(&mut overrides, command_id) {
            if let Some(default) = keymap::effective_chord_with(command_id, &overrides)
                && keymap::find_conflict(command_id, &default, &overrides).is_some()
            {
                self.show_notice(crate::i18n::t("默认按键已在使用，请先重置冲突项").into());
                cx.notify();
                return;
            }
            self.apply_shortcut_settings(overrides, self.settings.global_capture_hotkey, None, cx);
        }
    }

    pub(crate) fn toggle_global_capture(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.settings.global_capture_hotkey;
        let overrides = self.settings.shortcut_overrides.clone();
        if cx.has_global::<crate::hotkey::Runtime>() {
            cx.global_mut::<crate::hotkey::Runtime>()
                .set_capture_enabled(&overrides, enabled);
        }
        self.window_controls.shortcut_reset_undo = None;
        self.settings.shortcut_overrides = overrides;
        self.settings.global_capture_hotkey = enabled;
        keymap::sync_global_overrides(&self.settings.shortcut_overrides);
        self.save_preferences();
        self.cancel_shortcut_recording(cx);
    }

    /// 设置行「重试」：原位重试对应全局热键注册，成功清除占用提示，失败保留原状。
    pub(crate) fn retry_system_hotkey(&mut self, command_id: &'static str, cx: &mut Context<Self>) {
        if cx.has_global::<crate::hotkey::Runtime>() {
            let _ = cx.global_mut::<crate::hotkey::Runtime>().retry(command_id);
        }
        cx.notify();
    }

    pub(super) fn apply_shortcut_settings(
        &mut self,
        overrides: BTreeMap<String, String>,
        capture: bool,
        recording: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if cx.has_global::<crate::hotkey::Runtime>() {
            let hotkeys = cx.global_mut::<crate::hotkey::Runtime>();
            if let Err(error) = hotkeys.reconfigure(&overrides, capture) {
                if let Some(command) = recording {
                    self.reject_shortcut_recording(command, error, cx);
                } else {
                    self.show_notice(crate::i18n::t(error).into());
                    cx.notify();
                }
                return;
            }
        }
        self.window_controls.shortcut_reset_undo = None;
        self.settings.shortcut_overrides = overrides;
        self.settings.global_capture_hotkey = capture;
        keymap::sync_global_overrides(&self.settings.shortcut_overrides);
        // 「设置…」菜单项快捷键随 settings.open 改键实时同步（展示与触发同源）。
        crate::platform::app_menu::refresh(cx);
        self.save_preferences();
        self.cancel_shortcut_recording(cx);
    }

    pub(crate) fn global_capture_label(&self) -> String {
        keymap::effective_chord_with(crate::hotkey::CAPTURE, &self.settings.shortcut_overrides)
            .map(|c| c.label(crate::platform::caps()))
            .unwrap_or_default()
    }

    pub(crate) fn handle_system_hotkey(
        &mut self,
        action: &'static str,
        x11_time: Option<u32>,
        opened: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::hotkey::{CAPTURE, SEARCH, VISIBILITY};
        if action == SEARCH && self.video.close_guard_open {
            return;
        }
        if let Some(recording) = self.window_controls.shortcut_recording.clone() {
            if window.is_window_active()
                && let Some(chord) = keymap::effective_chord_with(action, &self.settings.shortcut_overrides)
            {
                self.apply_recorded_chord(&recording, chord, cx);
            }
            return;
        }
        if self.window_controls.shortcut_conflict.is_some() {
            return;
        }
        use crate::platform::shortcut_window as platform;
        let requested = match action {
            CAPTURE => {
                self.handle_global_capture(cx);
                return;
            }
            VISIBILITY if !opened => platform::toggle_main_window(window, cx, x11_time),
            VISIBILITY | SEARCH => platform::set_main_window_visible(window, cx, true, x11_time),
            _ => return,
        };
        if !requested {
            self.show_notice(crate::i18n::t("系统未能将 Fullfold 切到前台，请手动切回窗口").into());
            cx.notify();
        } else if action == SEARCH && !self.shortcut_modal_blocks_focus() && !self.any_input_composing(cx) {
            self.focus_or_open_system_search(window, cx);
        }
    }

    // ---------- 主界面命令分发 ----------

    /// 分发一个命中的快捷键命令；返回 true 表示已消费该按键。
    pub(crate) fn dispatch_shortcut_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::app::key_scope::{HistoryOp, HistoryRoute, KeyScope};
        let scope = self.key_scope();
        let Some(spec) = keymap::find_command(id) else { return false; };
        // 作用域准入守卫：当前作用域禁止的命令直接消费，绝不落回后台写或全局撤回。
        if !crate::app::key_scope::command_allowed_in(scope, spec) {
            return true;
        }
        match id {
            "nav.prev_list" => {
                self.navigate_arrow("up", false, cx);
                true
            }
            "nav.next_list" => {
                self.navigate_arrow("down", false, cx);
                true
            }
            "item.select_all" => {
                if matches!(scope, KeyScope::Reader) {
                    self.select_reader_body_all(cx);
                } else if !self.quiet_gallery_active() {
                    self.collection.selection = self
                        .collection
                        .items
                        .iter()
                        .filter(|item| item.origin.is_none())
                        .map(|i| i.id.clone())
                        .collect();
                    self.collection.anchor_ix =
                        (!self.collection.items.is_empty()).then_some(0);
                    self.load_selection();
                }
                true
            }
            "item.copy" => {
                if matches!(scope, KeyScope::Reader) && self.clip_reader.is_some() {
                    self.clip_reader_copy(cx);
                } else if matches!(scope, KeyScope::Library)
                    && !self.collection.selection.is_empty()
                    && !self.selection_has_external()
                {
                    self.bg.send(Job::CopyItems(self.collection.selection.clone()));
                }
                true
            }
            "item.copy_ai" => {
                self.copy_for_ai_current(cx);
                true
            }
            "item.paste" => {
                if self.reader_scope_open() || self.quiet_gallery_active() {
                    return true;
                }
                if !self.paste_video_link(cx) {
                    let target_folder = self.current_folder_id();
                    self.import_from_clipboard(target_folder, cx);
                }
                true
            }
            "item.tag" => {
                self.open_picker_for_selection(true, cx);
                true
            }
            "item.folder" => {
                self.open_picker_for_selection(false, cx);
                true
            }
            "item.archive" => {
                self.archive_toggle_selection(cx);
                true
            }
            "item.archive_alt" => {
                if self.reader_scope_open() && self.clip_reader.is_some() {
                    self.toggle_clip_archive(cx);
                }
                true
            }
            "item.unarchive" => {
                if self.navigation.nav == NavSel::Archived && !self.collection.selection.is_empty()
                {
                    let ids = self.collection.selection.clone();
                    let n = ids.len();
                    self.set_status_for(
                        ids,
                        ItemStatus::Filed,
                        crate::i18n::tf("已取消归档 {n} 项", &[("n", format!("{}", n))]),
                        cx,
                    );
                }
                true
            }
            "item.trash" => {
                if matches!(scope, KeyScope::Library)
                    && !self.quiet_gallery_active()
                    && !self.collection.selection.is_empty()
                {
                    let ids = self.collection.selection.clone();
                    if self.navigation.nav == NavSel::Trash {
                        self.open_confirm_purge_dialog(ids, cx);
                    } else {
                        self.request_trash(ids, cx);
                    }
                }
                true
            }
            "item.undo" => {
                match crate::app::key_scope::history_route(scope, HistoryOp::Undo) {
                    HistoryRoute::Reader => {
                        let _ = self.undo_highlight_change(cx);
                    }
                    HistoryRoute::Library => {
                        self.undo_last_action(cx);
                    }
                    HistoryRoute::Consume => {}
                }
                true
            }
            "item.redo" | "item.redo_y" => {
                if matches!(crate::app::key_scope::history_route(scope, HistoryOp::Redo), HistoryRoute::Reader) {
                    let _ = self.redo_highlight_change(cx);
                }
                true
            }
            "nav.history_back" => {
                self.hist_back(window, cx);
                true
            }
            "nav.history_forward" => {
                self.hist_forward(window, cx);
                true
            }
            "dialog.new_folder" => {
                if !self.quiet_gallery_active() {
                    self.open_new_folder_dialog(None, None, window, cx);
                }
                true
            }
            "list.page_down" | "list.page_up" | "list.home" | "list.end" => {
                self.scroll_list_shortcut(id);
                true
            }
            "search.panel" => {
                if !self.any_input_composing(cx) {
                    self.open_search_panel(window, cx);
                }
                true
            }
            "quick_jump.open" => {
                if !self.any_input_composing(cx) {
                    self.open_quick_jump(window, cx);
                }
                true
            }
            "search.find" => {
                if self.reader_find_available() {
                    self.open_reader_find(window, cx);
                } else if self.navigation.search_open {
                    self.dismiss_search_bar(window, cx);
                } else {
                    self.navigation.search_open = true;
                    let fh = self.navigation.search.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                }
                true
            }
            "panel.sidebar" => {
                let next = !self.chrome.sidebar_collapsed;
                self.set_sidebar_collapsed(next);
                true
            }
            "panel.inspector" => {
                self.toggle_inspector();
                true
            }
            "space.clips" => {
                self.set_space(AppSpace::Clips, window, cx);
                true
            }
            "space.gallery" => {
                self.set_space(AppSpace::Gallery, window, cx);
                true
            }
            "view.zoom_in" => {
                self.shortcut_zoom(1, window, cx);
                true
            }
            "view.zoom_out" => {
                self.shortcut_zoom(-1, window, cx);
                true
            }
            "view.zoom_reset" => {
                self.shortcut_zoom(0, window, cx);
                true
            }
            "settings.open" => {
                self.open_settings(ui::settings_modal::SettingsTab::General, cx);
                true
            }
            "shortcuts.open" => {
                self.open_shortcuts(window, cx);
                true
            }
            "export.open" => {
                self.open_export_shortcut(window, cx);
                true
            }
            "reader.focus" => {
                if matches!(scope, KeyScope::Reader) && self.clip_reader.is_some() {
                    self.toggle_clip_focus(cx);
                }
                true
            }
            "reader.annotations" => {
                if matches!(scope, KeyScope::Reader) && self.clip_reader.is_some() {
                    self.close_popup();
                    self.toggle_reader_annotations(cx);
                }
                true
            }
            "reader.view_toggle" => {
                if matches!(scope, KeyScope::Reader) {
                    self.toggle_reader_view_shortcut(cx);
                }
                true
            }
            "reader.share" => {
                if matches!(scope, KeyScope::Reader) && self.clip_reader.is_some() {
                    if self.navigation.popup == Some(PopupKind::ReaderMore) {
                        self.close_popup();
                    } else {
                        self.open_popup(PopupKind::ReaderMore, false);
                    }
                }
                true
            }
            "reader.open_source" | "reader.open_source_key" => {
                if matches!(scope, KeyScope::Reader) {
                    self.open_current_clip_source_url();
                }
                true
            }
            // 系统级全局热键不在窗口内分发。
            "global.capture" => false,
            // 预览/详情的缩放键与系统基础键由预览层/主键链按上下文处理。
            "gallery.actual"
            | "gallery.fit"
            | "gallery.quicklook"
            | "gallery.detail"
            | "gallery.back"
            | "nav.prev"
            | "nav.next"
            | "nav.left"
            | "nav.right" => false,
            _ => false,
        }
    }

    fn scroll_list_shortcut(&mut self, id: &str) {
        let viewport = self.collection.list_handle.bounds().size.height.as_f32();
        let content = self.collection.list_handle.content_size().height.as_f32();
        let current = -self.collection.list_handle.offset().y.as_f32();
        let target = match id {
            "list.page_down" => current + viewport * 0.9,
            "list.page_up" => current - viewport * 0.9,
            "list.home" => 0.0,
            _ => (content - viewport).max(0.0),
        }
        .clamp(0.0, (content - viewport).max(0.0));
        self.collection
            .list_handle
            .set_offset(point(px(0.), px(-target)));
    }

    fn shortcut_zoom(&mut self, dir: i32, _window: &mut Window, cx: &mut Context<Self>) {
        if self.space == AppSpace::Clips {
            let next = if dir > 0 {
                (self.settings.reader_font_size + 1).min(22)
            } else if dir < 0 {
                self.settings.reader_font_size.saturating_sub(1).max(13)
            } else {
                15
            };
            self.settings.reader_font_size = next;
            self.save_preferences();
            if dir == 0 {
                self.show_notice(crate::i18n::t("正文字号已重置为 15 px").into());
            } else {
                self.show_notice(crate::i18n::tf(
                    "正文字号 {next} px",
                    &[("next", format!("{}", next))],
                ));
            }
        } else {
            match dir {
                1 => self.adjust_tile_scale(28.0),
                -1 => self.adjust_tile_scale(-28.0),
                _ => self.adjust_tile_scale(0.0),
            }
        }
        cx.notify();
    }

    fn toggle_reader_view_shortcut(&mut self, cx: &mut Context<Self>) {
        use crate::ui::reader_pane::ReaderViewMode;
        if !self.reader_scope_open() {
            return;
        }
        let Some(clip) = &self.clip_reader else { return; };
        if clip.item.as_ref().is_none_or(|item| item.kind != ItemKind::Article)
            || clip.snapshot.is_none()
        {
            return;
        }
        let next = if clip.view_mode == ReaderViewMode::Snapshot {
            ReaderViewMode::Clean
        } else {
            ReaderViewMode::Snapshot
        };
        self.set_reader_view_mode(next, cx);
    }

    fn open_export_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection_has_external() {
            return;
        }
        let reader_active = self.reader_scope_open();
        let clip_id = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .map(|item| &item.id);
        let ids = crate::app::keyboard_scope::export_target_ids(
            reader_active,
            &self.collection.selection,
            clip_id,
        );
        if ids.is_empty() {
            self.show_notice(crate::i18n::t("请先选中要导出的条目").into());
            return;
        }
        let target = self
            .settings
            .export_target
            .as_deref()
            .and_then(crate::ui::quiet_modal::ExportTarget::from_str)
            .unwrap_or(crate::ui::quiet_modal::ExportTarget::Quiet);
        self.open_export_dialog(ids, target, window, cx);
    }
}
