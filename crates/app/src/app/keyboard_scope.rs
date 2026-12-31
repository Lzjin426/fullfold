//! 主窗口各层按键处理器与作用域守卫（从 `keyboard.rs` 拆出，守住体量红线）。

use crate::app::key_scope;
use crate::keymap::{self, KeyMods};
use crate::ui::notifications::NoticeAction;
use crate::*;

/// 新建文件夹撤回失败：只保留可重试错误卡，绝不把动作重新压回键盘撤回栈。
pub(crate) fn folder_undo_failed(
    stack: &mut Vec<UndoAction>,
    id: crate::api::FolderId,
    name: String,
    library_root: std::path::PathBuf,
) -> NoticeAction {
    let _ = stack;
    NoticeAction::RetryFolderUndo {
        id,
        name,
        library_root,
    }
}

/// 打开原网页的目标：残留的 `clip_reader` 只在阅读器作用域内参与判断。
pub(crate) fn source_url_for_open<'a>(
    reader_active: bool,
    clip_url: Option<&'a str>,
    selection_url: Option<&'a str>,
) -> Option<&'a str> {
    if reader_active {
        clip_url.or(selection_url)
    } else {
        selection_url
    }
}

/// 导出目标：列表选区优先；仅阅读器作用域才回退到当前文章。
pub(crate) fn export_target_ids(
    reader_active: bool,
    selection: &[ItemId],
    clip_id: Option<&ItemId>,
) -> Vec<ItemId> {
    if !selection.is_empty() {
        return selection.to_vec();
    }
    if reader_active {
        clip_id.cloned().into_iter().collect()
    } else {
        Vec::new()
    }
}

/// 快照 WebView 发来的标注撤回必须携带当前文章身份且双方都处于快照模式。
pub(crate) fn snapshot_history_matches(
    current_item_id: Option<&str>,
    snapshot_mode: bool,
    message_item_id: &str,
) -> bool {
    snapshot_mode
        && !message_item_id.trim().is_empty()
        && current_item_id == Some(message_item_id)
}

impl AppView {
    /// 阅读器作用域（剪藏空间 + 当前文章打开）的单一判定。
    pub(crate) fn reader_scope_open(&self) -> bool {
        self.space == AppSpace::Clips && self.clip_reader.is_some()
    }

    pub(crate) fn key_scope_inputs(&self) -> key_scope::ScopeInputs {
        use crate::ui::inspector::popovers::InspectorPopover;
        let shortcut_recording = self.window_controls.shortcut_recording.is_some()
            || self.window_controls.shortcut_conflict.is_some()
            || self.window_controls.shortcut_recording_error.is_some();
        let (inspector_popover, inspector_popover_tags) = match &self.navigation.inspector_popover {
            Some(InspectorPopover::Tags { .. }) => (true, true),
            Some(_) => (true, false),
            None => (false, false),
        };
        let reader_active = self.reader_scope_open();
        let (reader_tag_input, reader_note_edit, reader_find_focused) = self
            .clip_reader
            .as_ref()
            .filter(|_| reader_active)
            .map(|clip| {
                (
                    clip.tag_input.is_some(),
                    clip.editing_hl.is_some(),
                    clip.find.open && clip.find.focused,
                )
            })
            .unwrap_or((false, false, false));
        let archive_confirm_open = reader_active
            && self
                .clip_reader
                .as_ref()
                .is_some_and(|clip| clip.archive_confirm_open);
        let readonly = if self.quiet_gallery_active() {
            Some(
                self.active_quiet_repo()
                    .map(|repo| match repo.kind {
                        fullfold_core::config::settings::ExternalRepoKind::Quiet => {
                            key_scope::ReadOnlySource::Quiet
                        }
                        fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                            key_scope::ReadOnlySource::Obsidian
                        }
                        fullfold_core::config::settings::ExternalRepoKind::Folder
                        | fullfold_core::config::settings::ExternalRepoKind::Logseq
                        | fullfold_core::config::settings::ExternalRepoKind::SiYuan
                        | fullfold_core::config::settings::ExternalRepoKind::Screenshots
                        | fullfold_core::config::settings::ExternalRepoKind::Telegram => {
                            key_scope::ReadOnlySource::Folder
                        }
                        fullfold_core::config::settings::ExternalRepoKind::Eagle => {
                            key_scope::ReadOnlySource::Eagle
                        }
                        fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
                            key_scope::ReadOnlySource::ApplePhotos
                        }
                    })
                    .unwrap_or(key_scope::ReadOnlySource::Folder),
            )
        } else {
            None
        };
        key_scope::ScopeInputs {
            shortcut_recording,
            close_guard_open: self.video.close_guard_open,
            pair_prompt_open: self.pair_prompt_modal_open(),
            recapture_open: !self.modal.recapture_queue.is_empty(),
            update_dialog_open: self.updates.update_dialog.is_some(),
            settings_open: self.window_controls.settings_tab.is_some(),
            migration_dialog_open: self.migration.open,
            welcome_open: self.welcome.is_some(),
            quiet_dialog_open: self.quiet_integration.quiet_dialog.is_some(),
            quiet_versions_open: self.quiet_integration.quiet_versions.is_some(),
            repo_picker_open: self.quiet.repo_picker.is_some(),
            obsidian_picker_open: self.quiet.obsidian_picker.is_some(),
            search_panel_open: self.navigation.search_panel.is_some(),
            dialog_open: self.modal.dialog.is_some(),
            dialog_input: self
                .modal
                .dialog
                .as_ref()
                .is_some_and(|d| d.input.is_some()),
            clip_images_pick: self.clip_images.pick.is_some(),
            video_lightbox: self.video.lightbox.is_some(),
            media_editor: self.media_notes.editor.is_some()
                || self.media_notes.video_overlay_editing,
            media_panel_target: self.media_notes.panel_target.is_some(),
            image_preview: self.modal.image_preview.is_some(),
            preview_overlay: self.modal.overlay.is_some(),
            detail_header_menu_open: self
                .modal
                .overlay
                .as_ref()
                .is_some_and(|ov| ov.detail_header_menu.is_some()),
            legacy_reader: self.reader.is_some(),
            search_focused: self.navigation.search_focused,
            inline_folder: self.navigation.inline_folder.is_some(),
            inspector_editing: self.interaction.editing.is_some(),
            inspector_popover,
            inspector_popover_tags,
            icon_picker_open: self.navigation.icon_picker.is_some(),
            filter_hex_focused: self.navigation.filter_picker.hex_focused,
            apple_date_jump: self.quiet.apple.date_jump_open,
            apple_menu_open: self.quiet.apple.arrange_menu_open
                || self.quiet.apple.filter_menu_open
                || self.quiet.apple.album_picker_open,
            reader_tag_input,
            reader_note_edit,
            reader_find_focused,
            popup_open: self.navigation.popup.is_some(),
            context_menu_open: self.navigation.context_menu.is_some(),
            tag_picker_open: self.interaction.tag_picker_open,
            folder_picker_open: self.interaction.folder_picker_open,
            archive_confirm_open,
            snapshot_menu_open: self.image_adopt_flow.snapshot_menu.is_some(),
            clip_reader_open: self.clip_reader.is_some(),
            space: self.space,
            readonly,
        }
    }

    pub(crate) fn key_scope(&self) -> key_scope::KeyScope {
        self.key_scope_inputs().resolve()
    }

    /// 顶层弹出菜单 / 右键菜单 / 筛选调色板：
    /// Esc 逐层关闭；未带修饰键的菜单导航与原生激活保留；其余（含全部 Cmd/Ctrl 组合）吞掉。
    pub(crate) fn handle_menu_popup_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        cmd: bool,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.navigation.filter_picker.hex_focused
            && self
                .navigation
                .filter_picker
                .hex_input
                .as_ref()
                .is_some_and(|(input, _)| input.read(cx).is_composing());
        let hex_action = self.navigation.filter_picker.hex_focused.then(|| {
            key_scope::text_entry_key_action(
                key_scope::TextEntryOwner::FilterHex,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                composing,
            )
        });
        if key == "escape" && hex_action == Some(key_scope::TextEntryAction::Swallow) {
            return;
        }
        let action = key_scope::overlay_key_action(
            key,
            KeyMods::from_gpui(mods),
            ev.is_held,
            composing,
        );
        if action == key_scope::OverlayKeyAction::Close {
            if self.quiet_gallery_active() {
                if self.navigation.context_menu.is_some() {
                    self.navigation.context_menu = None;
                    self.navigation.context_menu_parent = None;
                } else {
                    self.close_popup();
                }
                cx.notify();
                return;
            }
            if self.navigation.context_menu.is_some() {
                if !self.context_menu_back() {
                    self.close_context_menu();
                }
            } else {
                self.close_popup();
                if self.navigation.filter_picker.hex_focused {
                    self.navigation.filter_picker.hex_focused = false;
                    self.navigation.filter_picker.restore_grid_focus = true;
                }
            }
            cx.notify();
            return;
        }
        if self.quiet_gallery_active() {
            return;
        }
        if action == key_scope::OverlayKeyAction::MenuNavigate && !cmd && !mods.alt && !ev.is_held {
            match key {
                "down" => {
                    window.focus_next(cx);
                    cx.notify();
                }
                "up" => {
                    window.focus_prev(cx);
                    cx.notify();
                }
                "left" if self.navigation.context_menu_parent.is_some() => {
                    self.context_menu_back();
                    cx.notify();
                }
                _ => {}
            }
        }
    }

    /// 根捕获层已吞掉本次 IME 组字键：同步清掉各局部层在 action 捕获阶段留下的标记，
    /// 避免外层提前停止传播后，下一次非组字 Esc/Enter 被旧标记误吞。
    pub(crate) fn clear_ime_consumed_markers(&mut self) {
        self.window_controls.settings_ime_esc_consumed.set(false);
        if let Some(d) = &self.modal.dialog {
            d.ime_key_consumed.set(false);
        }
        if let Some(panel) = &self.navigation.search_panel {
            panel.ime_key_consumed.set(false);
        }
        if let Some(edit) = &self.navigation.inline_folder {
            edit.ime_esc_consumed.set(false);
            edit.ime_enter_consumed.set(false);
        }
        if let Some(crate::ui::inspector::popovers::InspectorPopover::Tags {
            ime_esc_consumed,
            ..
        }) = &self.navigation.inspector_popover
        {
            ime_esc_consumed.set(false);
        }
        if let Some(picker) = &self.navigation.icon_picker {
            picker.ime_esc_consumed.set(false);
            picker.ime_enter_consumed.set(false);
        }
        if let Some(clip) = &self.clip_reader {
            clip.find.ime_key_consumed.set(false);
        }
    }

    /// 捕获层没有同步停传播时（Escape 仍需让 InputState unmark 组字），
    /// 若下层 action 消费了事件导致 gpui 跳过 keydown，组字标记会在本次事件后残留。
    /// 在本轮 effect 结束前统一复位，保证下一键/下一次点击不被旧标记误伤。
    pub(crate) fn schedule_ime_consumed_reset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.defer_in(window, |this, _, _| {
            this.window_controls.ime_key_consumed.set(false);
            this.clear_ime_consumed_markers();
        });
    }

    /// 信息栏浮卡（标签输入 / 已选列表 / 导出）：键盘视为顶层模态，除 Esc 由外壳关闭外一律吞掉。
    pub(crate) fn handle_inspector_popover_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::inspector::popovers::InspectorPopover;
        let (is_tags, composing, ime_esc) = match &self.navigation.inspector_popover {
            Some(InspectorPopover::Tags {
                input,
                ime_esc_consumed,
                ..
            }) => {
                let composing = input.read(cx).is_composing();
                let ime_esc = if key == "escape" {
                    ime_esc_consumed.replace(false)
                } else {
                    false
                };
                (true, composing, ime_esc)
            }
            Some(_) => (false, false, false),
            None => return,
        };
        if key == "escape" {
            let action = key_scope::text_entry_key_action(
                key_scope::TextEntryOwner::InspectorTags,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                composing || ime_esc,
            );
            if action == key_scope::TextEntryAction::Cancel {
                self.close_inspector_popover(cx);
            }
            return;
        }
        let cmd = mods.control || mods.platform;
        if is_tags && !cmd && matches!(key, "enter" | "return" | "up" | "down") {
            // Enter 暂存 / 上下焦点由卡片自身捕获处理；冒泡到根也只停在这里。
            return;
        }
        // Backspace / Cmd+Z / Cmd+A/C/V/Cmd+Shift+Z 等一律吞掉，绝不落回图库。
    }

    /// 侧栏原位新建/重命名文件夹、新建标签行：等同文本输入焦点，未消费键全部停住。
    pub(crate) fn handle_inline_folder_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = &self.navigation.inline_folder else {
            return;
        };
        let composing = edit.input.read(cx).is_composing();
        let ime_esc = if key == "escape" {
            edit.ime_esc_consumed.replace(false)
        } else {
            false
        };
        let ime_enter = if matches!(key, "enter" | "return") {
            edit.ime_enter_consumed.replace(false)
        } else {
            false
        };
        let action = key_scope::text_entry_key_action(
            key_scope::TextEntryOwner::SidebarInlineEdit,
            key,
            KeyMods::from_gpui(mods),
            ev.is_held,
            composing || ime_esc || ime_enter,
        );
        match action {
            key_scope::TextEntryAction::Cancel => self.cancel_inline_folder(cx),
            key_scope::TextEntryAction::Commit => self.commit_inline_folder(cx),
            key_scope::TextEntryAction::Swallow => {}
        }
        // Backspace / Cmd+Z / Cmd+A/C/V/Cmd+Shift+Z 等一律吞掉，绝不删除后台选区或触发全局撤回。
    }

    /// 只读外部图库/日期面板/菜单：任何 Cmd 组合（含 Cmd+Z）都不得落回主图库。
    pub(crate) fn handle_apple_overlay_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quiet.apple.arrange_menu_open
            || self.quiet.apple.filter_menu_open
            || self.quiet.apple.album_picker_open
        {
            if key == "escape" && !ev.is_held {
                self.close_apple_menus();
                self.grid_focus.focus(window, cx);
                cx.notify();
            }
            return;
        }
        if self.quiet.apple.date_jump_open {
            let composing = self
                .quiet
                .apple
                .date_from_input
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
                || self
                    .quiet
                    .apple
                    .date_to_input
                    .as_ref()
                    .is_some_and(|i| i.read(cx).is_composing());
            let action = key_scope::text_entry_key_action(
                key_scope::TextEntryOwner::AppleDate,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                composing,
            );
            if action == key_scope::TextEntryAction::Cancel {
                self.close_apple_menus();
                self.grid_focus.focus(window, cx);
                cx.notify();
            }
            return;
        }
    }
}

/// 供 `keyboard.rs` 复用的快捷键匹配（保持接口稳定）。
pub(crate) fn matched_shortcut_for(
    scope: key_scope::KeyScope,
    key: &str,
    mods: Modifiers,
    overrides: &std::collections::BTreeMap<String, String>,
) -> Option<&'static keymap::CommandSpec> {
    key_scope::matched_command_in(
        scope,
        key,
        KeyMods::from_gpui(mods),
        crate::platform::caps().is_macos,
        overrides,
    )
}
