//! Main-window coordination.

use crate::app::key_scope::{self, TextEntryAction, TextEntryOwner};
use crate::keymap::KeyMods;
use crate::*;

/// 外部仓库选择器的按键路由：弹窗打开时除 Esc 外一律吞掉，绝不穿透到主图库快捷键。
///
/// 返回 `true` 表示按键已被模态消费；`obsidian_open` / `repo_open` 会在 Esc 时置回
/// `false`，调用方据此执行真实关闭。这样可以直接对状态做单元测试。
pub(crate) fn apply_quiet_picker_key(
    repo_open: &mut bool,
    obsidian_open: &mut bool,
    key: &str,
) -> bool {
    let open = if *obsidian_open {
        obsidian_open
    } else if *repo_open {
        repo_open
    } else {
        return false;
    };
    if key == "escape" {
        *open = false;
    }
    true
}

#[allow(unused_imports)]
pub(crate) use super::keyboard_search::{
    GlobalKeyMods, GlobalSearchShortcut, SearchShortcutView, global_search_shortcut_action,
    global_search_shortcut_for_view,
};

impl AppView {
    // 全局搜索快捷键判定、IME 组字态与窗口根捕获入口见 `keyboard_search.rs`。

    // ---------- 键盘快捷键 ----------

    /// GPUI 与 WebView2 的 Space 松开共用：短按保留快看，长按松手关闭。
    pub(crate) fn finish_space_hold(&mut self, cx: &mut Context<Self>) {
        let action = crate::ui::detail_view::space_release_action(
            self.collection.space_hold_opened_at.take(),
            Instant::now(),
        );
        if action == crate::ui::detail_view::SpaceRelease::Close
            && self
                .modal.overlay
                .as_ref()
                .map(|ov| ov.mode == PreviewMode::QuickLook)
                .unwrap_or(false)
        {
            self.close_preview();
            cx.notify();
        }
    }

    pub(crate) fn handle_key_up(&mut self, ev: &KeyUpEvent, cx: &mut Context<Self>) {
        if self.media_notes.editor.is_some() || self.media_notes.video_overlay_editing {
            return;
        }
        if ev.keystroke.key == "space" {
            self.finish_space_hold(cx);
        }
    }

    pub(crate) fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let cmd = mods.control || mods.platform;

        // 0.0 下载中关闭窗口拦截弹窗：Esc / Enter 均安全留在软件继续下载，吞掉其余按键。
        if self.video.close_guard_open {
            if matches!(key, "escape" | "enter" | "return") && !ev.is_held {
                self.dismiss_video_close_guard(cx);
            }
            return;
        }

        // 0.005 阅读器未提交批注草稿退出确认层：Esc/默认回车=返回保存，Tab 仅在两项间切换。
        if self.exit.draft_guard_open() {
            self.handle_exit_draft_guard_key(ev, window, cx);
            cx.stop_propagation();
            return;
        }

        // 0.006 右键/阅读器内联菜单的本地视频删除确认层（与管理弹窗共用确认态）：
        // Esc 取消不删文件，默认回车聚焦取消，Tab 在取消/确认间切换。
        if self.storage.video_manager.confirm.is_some() && !self.storage.video_manager.open {
            if self.handle_video_release_confirm_key(ev, window, cx) {
                cx.stop_propagation();
                return;
            }
        }

        // 0.01 macOS ⌘Q：先于编辑框/弹窗路由，统一同步草稿并异步排空保存（可取消、可重试）。
        if self.handle_app_quit_shortcut(ev, window, cx) {
            return;
        }

        // 0.012 更新结果模态弹窗：独占全部按键，Esc 只关本层，Tab 在两按钮间切换，默认回车=稍后。
        if self.updates.update_dialog.is_some() {
            self.handle_update_dialog_key(ev, window, cx);
            return;
        }

        // 0.015 插件配对授权确认弹层：模态接管全部按键，Esc/Enter 默认安全拒绝，
        // Tab/左右切换按钮焦点；扩展引导页内原位确认不走此分支。
        if self.pair_prompt_modal_open() {
            self.handle_pair_prompt_key(ev, window, cx);
            return;
        }

        // 0.018 旧剪藏重新抓取询问弹窗：模态吞掉全部按键，Esc 在非处理中时安全关闭，绝不穿透主界面。
        if !self.modal.recapture_queue.is_empty() {
            if key == "escape" && !ev.is_held && !self.modal.recapture_busy {
                self.dismiss_recapture_prompt(cx);
            }
            cx.stop_propagation();
            return;
        }

        // 0.02 媒体标注编辑框：Esc 保留草稿并收起编辑框，Cmd/Ctrl+Enter 保存；
        // 其它按键一律留给输入框/编辑器消费，绝不穿透关闭预览或切图。
        if self.media_notes.editor.is_some() {
            let composing = self
                .media_notes
                .editor
                .as_ref()
                .map(|editor| editor.input.read(cx).is_composing())
                .unwrap_or(false);
            let action = key_scope::text_entry_key_action(
                TextEntryOwner::MediaNoteEditor,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                composing,
            );
            if key == "escape" && action == TextEntryAction::Cancel {
                if self.navigation.context_menu.is_some() {
                    self.navigation.context_menu = None;
                } else {
                    self.close_media_note_editor_stash(cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if cmd && matches!(key, "enter" | "return") && !composing {
                self.save_media_note_editor(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            return;
        }

        // 0.05 视频放大灯箱：Esc / F 退回正文原位续播；播放控制键直接转发到播放器。
        if self.video.lightbox.is_some() {
            // 页内标注输入框编辑中：主窗不得把按键转成播放快捷键或误关灯箱。
            if self.media_notes.video_overlay_editing {
                return;
            }
            if key == "escape"
                && !ev.is_held
                && !cmd
                && !mods.alt
                && self.media_notes.panel_target.is_some()
            {
                self.close_media_notes_panel(cx);
                cx.stop_propagation();
                return;
            }
            if !cmd && !mods.alt {
                match key {
                    "escape" | "f" | "F" => self.close_video_lightbox(None, cx),
                    "space" => self.snapshot_webview.eval_video_cmd("toggle"),
                    "left" => self.snapshot_webview.eval_video_cmd("seek:-5"),
                    "right" => self.snapshot_webview.eval_video_cmd("seek:+5"),
                    "up" => self.snapshot_webview.eval_video_cmd("vol:+5"),
                    "down" => self.snapshot_webview.eval_video_cmd("vol:-5"),
                    "m" | "M" => self.snapshot_webview.eval_video_cmd("mute"),
                    _ => {}
                }
            }
            return;
        }

        // 0.06 挑选配图浮层：Esc 关闭 / Enter 确认，其余按键吞掉绝不穿透主界面。
        if self.clip_images.pick.is_some() {
            if !ev.is_held && key == "escape" {
                self.close_image_pick_sheet(cx);
            } else if !ev.is_held && matches!(key, "enter" | "return") && !cmd && !mods.alt && !mods.shift {
                self.confirm_image_pick_sheet(cx);
            }
            return;
        }

        // 0.07 ⌘J 全局快捷跳转浮层：顶层输入态，按键由浮层统一裁决。
        if self.navigation.quick_jump.is_some() {
            self.handle_quick_jump_key(ev, window, cx);
            return;
        }

        // 0. Ctrl+K 全局搜索面板：模态吞掉其余按键；shell 的 capture 已先处理导航键，
        // 这里兜底防止漏键触发主界面快捷键。
        if self.navigation.search_panel.is_some() {
            self.handle_search_panel_key(ev, window, cx);
            return;
        }

        // 0.0 图库迁移与整库导出弹窗：模态锁住背景，Tab 只在层内循环，Esc 先取消运行中任务或关闭。
        if self.migration.open {
            if !ev.is_held {
                self.handle_migration_key(key, mods.shift, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // 0. 设置弹窗（含快捷键动作切换关闭）；录制态由根捕获层处理，这里兜底。
        if self.window_controls.settings_tab.is_some() {
            if self.storage.video_manager.open {
                self.handle_video_manager_key(ev, window, cx);
                return;
            }
            if self.storage.confirm.is_some() {
                self.handle_storage_confirm_key(ev, window, cx);
                return;
            }
            if self.window_controls.shortcut_recording.is_some()
                || self.window_controls.shortcut_conflict.is_some()
                || self.window_controls.shortcut_recording_error.is_some()
            {
                return;
            }
            if key == "escape" {
                let ime_consumed = self.window_controls.settings_ime_esc_consumed.replace(false);
                if !ev.is_held {
                    self.handle_settings_escape(ime_consumed, window, cx);
                }
            } else if self.shortcut_matches("settings.open", key, mods) {
                self.close_settings(window, cx);
                cx.notify();
            }
            return;
        }
        // 0.1 Quiet 导出弹窗：必须先于全局 ⌘, —— 否则导出途中按 ⌘, 会误开设置页
        if self.quiet_integration.quiet_dialog.is_some() {
            self.handle_quiet_dialog_key(key, cmd, window, cx);
            return;
        }
        // 0.105 外部仓库挂载弹窗：模态独占按键，Esc 关闭弹窗并还焦根层，
        // 根焦点（刚由 + 菜单打开）与名称输入框聚焦两条路径都走同一裁决，绝不穿透背景。
        if self.handle_external_mount_modal_key(ev, window, cx) {
            return;
        }
        // 0.11 外部仓库选择器（Quiet / Obsidian）：Esc 关闭，其余按键吞掉，
        // 绝不让 Delete / Backspace / Space / Enter 穿透触发背后主图库操作。
        let had_repo_picker = self.quiet.repo_picker.is_some();
        let had_obsidian_picker = self.quiet.obsidian_picker.is_some();
        let mut repo_picker_open = had_repo_picker;
        let mut obsidian_picker_open = had_obsidian_picker;
        if apply_quiet_picker_key(&mut repo_picker_open, &mut obsidian_picker_open, key) {
            if had_obsidian_picker && !obsidian_picker_open {
                self.close_obsidian_picker(window, cx);
            }
            if had_repo_picker && !repo_picker_open {
                self.close_quiet_repo_picker(window, cx);
            }
            cx.notify();
            return;
        }
        // 0.12 Quiet 版本历史弹窗：Esc 先退出只读查看，再关弹窗。
        if self.quiet_integration.quiet_versions.is_some() {
            if key == "escape" {
                self.quiet_versions_escape();
                cx.notify();
            }
            return;
        }

        if self.shortcut_matches("settings.open", key, mods)
            && !matches!(
                self.key_scope(),
                crate::app::key_scope::KeyScope::TextEntry(_)
                    | crate::app::key_scope::KeyScope::Blocked(_)
                    | crate::app::key_scope::KeyScope::Overlay(_)
            )
        {
            self.open_settings(ui::settings_modal::SettingsTab::General, cx);
            return;
        }

        // 0.2 剪藏右栏内联输入态（底部添加标签 / 编辑批注）
        let (has_tag_input, has_editing_hl) = if self.reader_scope_open() {
            self.clip_reader
                .as_ref()
                .map(|clip| (clip.tag_input.is_some(), clip.editing_hl.is_some()))
                .unwrap_or((false, false))
        } else {
            (false, false)
        };
        if has_tag_input || has_editing_hl {
            let owner = if has_tag_input {
                TextEntryOwner::ReaderTagInput
            } else {
                TextEntryOwner::ReaderNoteEdit
            };
            let action = key_scope::text_entry_key_action(
                owner,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                false,
            );
            if action == TextEntryAction::Cancel {
                if has_editing_hl {
                    // Esc 收起批注编辑：不落盘、保留当前选段草稿（与失焦/切标注一致）。
                    self.stash_active_annotation_draft(cx);
                }
                if has_tag_input {
                    if let Some(clip) = &mut self.clip_reader {
                        clip.tag_input = None;
                    }
                }
                if !has_editing_hl {
                    cx.notify();
                }
            }
            return;
        }

        // 0.3 欢迎页
        if self.welcome.is_some() {
            let composing = self
                .welcome
                .as_ref()
                .and_then(|w| w.name_input.as_ref())
                .is_some_and(|i| i.read(cx).is_composing());
            if key == "escape" && !composing {
                let place_open = self
                    .welcome
                    .as_mut()
                    .filter(|w| w.place_menu_open)
                    .map(|w| w.place_menu_open = false)
                    .is_some();
                if place_open || self.onboarding_switch.menu_open {
                    self.onboarding_switch.menu_open = false;
                    cx.notify();
                    return;
                }
                if self.handle_extension_guide_escape() {
                    cx.notify();
                    return;
                }
                let back_to_switch = self
                    .welcome
                    .as_mut()
                    .filter(|w| w.can_cancel && w.mode_new && !w.busy)
                    .map(|w| {
                        w.mode_new = false;
                        w.error = None;
                        w.place_menu_open = false;
                    })
                    .is_some();
                if back_to_switch {
                    self.pending_cloud_join = None;
                    self.pending_cloud_join_root = None;
                    self.pending_cloud_join_expected = None;
                }
                if !back_to_switch {
                    self.close_welcome();
                }
                cx.notify();
            } else if matches!(key, "enter" | "return")
                && !ev.is_held
                && !composing
                && !cmd
                && !mods.alt
                && !mods.shift
                && self.welcome.as_ref().is_some_and(|w| w.mode_new && !w.busy && w.ext_guide.is_none() && !w.place_menu_open)
            {
                self.onboarding_submit_new_library(cx);
            }
            return;
        }

        // 0.4 对话框（含确认弹窗与输入弹窗）
        if self.modal.dialog.is_some() {
            if let Some(d) = &self.modal.dialog {
                if d.closing || d.ime_key_consumed.replace(false) {
                    return;
                }
                if d.input
                    .as_ref()
                    .map(|input| input.read(cx).is_composing())
                    .unwrap_or(false)
                {
                    return;
                }
            }
            if self.danger_key(ev, cx) { return; }
            // 只接受无修饰键的单击 Enter/Esc；带修饰键交给输入组件或系统。
            let dialog_key = matches!(key, "escape" | "enter" | "return");
            if dialog_key
                && (ev.is_held
                    || mods.shift
                    || mods.control
                    || mods.platform
                    || mods.alt)
            {
                return;
            }
            match key_scope::text_entry_key_action(
                TextEntryOwner::DialogInput,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                false,
            ) {
                TextEntryAction::Cancel => self.cancel_dialog(cx),
                TextEntryAction::Commit => self.confirm_dialog(cx),
                TextEntryAction::Swallow => {}
            }
            return;
        }

        // 0.5 搜索输入框聚焦态
        if self.navigation.search_focused {
            let action = key_scope::text_entry_key_action(
                TextEntryOwner::TopSearch,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                false,
            );
            if action == TextEntryAction::Cancel {
                if self.navigation.search_text.trim().is_empty() {
                    self.dismiss_search_bar(window, cx);
                } else {
                    self.clear_search(window, cx);
                }
            }
            return;
        }

        // 0.55 侧栏原位新建/重命名文件夹、新建标签行：文本输入态独占全部未消费键。
        if self.navigation.inline_folder.is_some() {
            self.handle_inline_folder_key(key, mods, ev, cx);
            return;
        }

        // 0.6 检查器原地编辑态
        if self.interaction.editing.is_some() {
            let action = key_scope::text_entry_key_action(
                TextEntryOwner::InspectorEdit,
                key,
                KeyMods::from_gpui(mods),
                ev.is_held,
                false,
            );
            if action == TextEntryAction::Cancel {
                self.interaction.editing = None;
                cx.notify();
            } else if cmd && matches!(key, "enter" | "return") {
                self.commit_edit(window, cx);
                cx.notify();
            }
            return;
        }

        // 0.61 信息栏浮卡（标签输入 / 已选列表 / 导出）：顶层模态，除 Esc 与自身按键外全部吞掉。
        if self.navigation.inspector_popover.is_some() {
            self.handle_inspector_popover_key(key, mods, ev, cx);
            return;
        }

        // 0.62 快照页内一次性配图菜单：只留 Esc 关闭，其余键绝不穿透。
        if self.image_adopt_flow.snapshot_menu.is_some() {
            if key == "escape" && !cmd && !ev.is_held {
                self.close_snapshot_image_menu(cx);
            }
            return;
        }

        // 0.65 阅读器归档确认气泡：未确认绝不归档，除 Esc 取消外一切按键吞掉。
        if let Some(clip) = &mut self.clip_reader {
            if clip.archive_confirm_open {
                if key == "escape" && !ev.is_held && !cmd && !mods.alt {
                    clip.archive_confirm_open = false;
                    cx.notify();
                }
                return;
            }
        }

        // 0.68 侧栏文件夹 / 标签图标浮层：顶层浮层，Esc 收起并还焦，其余键不穿透。
        if self.navigation.icon_picker.is_some() {
            self.handle_icon_picker_key(key, mods, ev, window, cx);
            return;
        }

        // 0.7 弹出菜单 / 右键菜单 / 筛选调色板：顶层浮层吞掉全部修饰键与后台命令。
        if self.navigation.popup.is_some()
            || self.navigation.context_menu.is_some()
            || self.navigation.filter_picker.open
            || self.navigation.filter_picker.hex_focused
        {
            self.handle_menu_popup_key(key, mods, cmd, ev, window, cx);
            return;
        }

        // 0.8 标签/文件夹选择器：详情内打开时先由选择器收 Esc，不能被详情快捷键吞掉。
        if self.interaction.tag_picker_open || self.interaction.folder_picker_open {
            if key == "escape" {
                self.interaction.tag_picker_open = false;
                self.interaction.folder_picker_open = false;
                cx.notify();
            }
            return;
        }

        // 只读外部图库的顶栏菜单与 iCloud 日期面板：浮层/输入框各自吞掉全部按键（含 Cmd 组合）。
        if self.quiet.apple.arrange_menu_open
            || self.quiet.apple.filter_menu_open
            || self.quiet.apple.album_picker_open
            || self.quiet.apple.date_jump_open
        {
            self.handle_apple_overlay_key(key, mods, ev, window, cx);
            return;
        }

        // 0.82 媒体标注面板打开时：Esc 只收起面板，不关闭预览/清空选区。
        if key == "escape"
            && !ev.is_held
            && !cmd
            && !mods.alt
            && self.media_notes.panel_target.is_some()
        {
            self.close_media_notes_panel(cx);
            cx.stop_propagation();
            return;
        }

        // 0.85 预览层（单图灯箱 / 快看 / 详情）统一快捷键路由。
        if self.handle_preview_key(key, mods, cmd, ev, window, cx) {
            cx.notify();
            return;
        }

        // 0.4 阅读页叠层快捷键：复制走 keymap 的 `item.copy` 生效绑定（跟随自定义改键）。
        if self.reader.is_some() {
            match super::shortcut_actions::reader_overlay_action(
                key,
                crate::keymap::KeyMods::from_gpui(mods),
                crate::platform::caps().is_macos,
                &self.settings.shortcut_overrides,
            ) {
                Some(super::shortcut_actions::ReaderOverlayAction::Close) => self.close_reader(),
                Some(super::shortcut_actions::ReaderOverlayAction::Copy) => self.reader_copy(cx),
                None => {}
            }
            cx.notify();
            return;
        }

        // 0.42 纯净阅读页内查找条：Esc 关闭归还焦点，⌘/Ctrl+F 重新聚焦，
        // Enter / ⇧Enter 跳下一条 / 上一条；输入框聚焦时其余按键全让给输入。
        if self.reader_scope_open() && self.clip_reader.as_ref().is_some_and(|c| c.find.open) {
            let focused = self
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.find.focused);
            if key == "escape" {
                self.close_reader_find(window, cx);
                return;
            }
            if self.shortcut_matches("search.find", key, mods) {
                self.refocus_reader_find(window, cx);
                return;
            }
            // 专注阅读快捷键不是文本输入：查找条开着（含输入框聚焦）也照常生效，
            // 绝不被下面「输入框让键」的逻辑吞掉。
            if self.shortcut_matches("reader.focus", key, mods) {
                self.toggle_clip_focus(cx);
                return;
            }
            if matches!(key, "enter" | "return") {
                // 组字中的回车已由查找条 action-capture 标记拦下，这里只做兜底。
                let composing = self
                    .clip_reader
                    .as_ref()
                    .and_then(|c| c.find.input.as_ref())
                    .map(|input| input.read(cx).is_composing())
                    .unwrap_or(false);
                if !composing {
                    self.reader_find_step(if mods.shift { -1 } else { 1 }, cx);
                }
                return;
            }
            if focused {
                // 查找输入框聚焦：字符键由输入框消费，这里挡住主界面单键快捷键。
                return;
            }
        }

        // 0.45 阅读目录展开时，Esc 先收起目录，不穿透到阅读区与划词选择。
        if self.reader_scope_open() && key == "escape" {
            let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
            let now = web_time::Instant::now();
            let dismissed = self.clip_reader.as_mut().is_some_and(|clip| {
                let open = clip.toc_open()
                    || !clip.toc_anim.done(now)
                    || clip.toc_anim.value(now) > 0.001;
                if open {
                    clip.toc_dismiss(reduce_motion, now);
                }
                open
            });
            if dismissed {
                cx.notify();
                return;
            }
        }

        // 5.65 正文原位活跃视频播放快捷键（已在全部输入框与模态之后，绝不劫持搜索/批注打字）。
        if !cmd
            && !mods.alt
            && !mods.shift
            && self.space == AppSpace::Clips
            && let Some((active_item, active_vid)) = self.video.active_video.clone()
        {
            match key {
                "space" => {
                    self.snapshot_webview.eval_video_cmd("toggle");
                    return;
                }
                "left" => {
                    self.snapshot_webview.eval_video_cmd("seek:-5");
                    return;
                }
                "right" => {
                    self.snapshot_webview.eval_video_cmd("seek:+5");
                    return;
                }
                "up" => {
                    self.snapshot_webview.eval_video_cmd("vol:+5");
                    return;
                }
                "down" => {
                    self.snapshot_webview.eval_video_cmd("vol:-5");
                    return;
                }
                "m" | "M" => {
                    self.snapshot_webview.eval_video_cmd("mute");
                    return;
                }
                "f" | "F" => {
                    self.open_video_lightbox(active_item, active_vid, None, cx);
                    return;
                }
                _ => {}
            }
        }

        // 5.66 侧栏焦点行上的退格不作用于后台图库选区。
        if matches!(key, "backspace" | "delete")
            && !cmd
            && !mods.alt
            && !mods.shift
            && self.sidebar_focus.is_focused(window)
        {
            return;
        }

        // 5.67 文本输入 / 模态 / 顶层浮层兜底：未消费的边界键一律停在当前层。
        let scope = self.key_scope();
        if matches!(
            scope,
            crate::app::key_scope::KeyScope::TextEntry(_)
                | crate::app::key_scope::KeyScope::Blocked(_)
                | crate::app::key_scope::KeyScope::Overlay(_)
        ) {
            return;
        }

        // 5.68 阅读器作用域：所有按键由阅读器处理器统一裁决，绝不落回图库命令或全局撤回栈。
        if matches!(scope, crate::app::key_scope::KeyScope::Reader) {
            self.handle_reader_key(key, mods, cmd, ev, window, cx);
            return;
        }

        // 5.69 声明式快捷键统一分发：展示表 = 真实绑定表，自定义改键实时生效。
        if let Some(spec) = self.matched_shortcut(key, mods) {
            if self.dispatch_shortcut_command(spec.id, window, cx) {
                cx.notify();
                return;
            }
        }

        // 5.7 图库 / 外部仓库空格快看（独立模块，与预览层共用同一套状态机）。
        if self.handle_gallery_preview_space_key(key, mods, cmd, ev, window, cx) {
            return;
        }

        // 6. 画廊主视图快捷键
        match key {
            "escape" => {
                if self.clip_images.active {
                    // 旧「剪藏配图」独立路由已移除：Esc 退出并回到当前图库视图。
                    self.leave_clip_images_view();
                    self.request_query(true);
                    self.grid_focus.focus(window, cx);
                    cx.notify();
                    return;
                }
                // 阅读器子层 Esc 已由 Reader 作用域处理器统一裁决；此处残留的
                // clip_reader 绝不参与 Gallery/只读视图判断。
                if self.navigation.context_menu.is_some() {
                    self.navigation.context_menu = None;
                } else if self.navigation.search_open {
                    self.dismiss_search_bar(window, cx);
                } else if self.navigation.popup.is_some() {
                    self.close_popup();
                } else if self.interaction.tag_picker_open || self.interaction.folder_picker_open {
                    self.interaction.tag_picker_open = false;
                    self.interaction.folder_picker_open = false;
                } else if self.space == AppSpace::Clips && !self.chrome.inspector_state.collapsed() {
                    // 剪藏信息栏可固定：Esc 先收起它，再按一次才清文章选中。
                    self.set_inspector_open(false);
                } else if !self.collection.selection.is_empty() {
                    self.collection.selection.clear();
                    self.load_selection();
                } else if self.quiet_gallery_active() && !self.quiet.selection.is_empty() {
                    self.clear_quiet_selection(cx);
                } else if !self.navigation.search_text.trim().is_empty() {
                    self.clear_search(window, cx);
                } else if self.clip_focus_mode {
                    // 链条末尾：退出专注阅读，回到常规三栏。
                    self.toggle_clip_focus(cx);
                }
            }
            "space" if self.space == AppSpace::Clips => {
                if let Some(ix) = self
                    .collection.selection
                    .first()
                    .and_then(|id| self.collection.items.iter().position(|i| &i.id == id))
                {
                    self.open_any(ix, window, cx);
                } else if !self.collection.items.is_empty() {
                    self.select_index(0, false, cx);
                    self.open_any(0, window, cx);
                }
            }
            "enter" | "return" => {
                if self.quiet_gallery_active() {
                    // 外部仓库与主图库对称：Enter 进入同源详情工作区。
                    if let Some(ix) = self.quiet_detail_target_index() {
                        self.open_quiet_detail(ix, cx);
                    }
                } else if self.space == AppSpace::Gallery {
                    if let Some(ix) = self.gallery_target_index() {
                        self.open_gallery_item(ix, window, cx);
                    } else if !self.collection.items.is_empty() {
                        self.open_gallery_item(0, window, cx);
                    }
                } else if let Some(ix) = self
                    .collection.selection
                    .first()
                    .and_then(|id| self.collection.items.iter().position(|i| &i.id == id))
                {
                    self.open_any(ix, window, cx);
                } else if !self.collection.items.is_empty() {
                    self.select_index(0, false, cx);
                    self.open_any(0, window, cx);
                }
            }
            "left" | "right" | "up" | "down" => {
                self.navigate_arrow(key, mods.shift, cx);
            }
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui_external_vaults_keyboard_tests.rs"]
mod external_vaults_keyboard_tests;
