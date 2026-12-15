//! Main-window coordination.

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

/// 全局搜索快捷键的唯一判定：只有独立设置大弹窗或 IME 组字态才避让；
/// 面板已打开时再按一次立即关闭（绝不被输入法或焦点丢失吞掉）。
pub(crate) fn global_search_shortcut_action(
    key: &str,
    mods: GlobalKeyMods,
    panel_open: bool,
    settings_modal_open: bool,
    ime_composing: bool,
) -> GlobalSearchShortcut {
    if !key.eq_ignore_ascii_case("k")
        || !(mods.control || mods.platform)
        || mods.alt
        || mods.shift
    {
        return GlobalSearchShortcut::Ignore;
    }
    if settings_modal_open {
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

/// 视图无关的薄封装：各主视图下同一路由，防止未来误加视图级拦截。
pub(crate) fn global_search_shortcut_for_view(
    _view: SearchShortcutView,
    key: &str,
    mods: GlobalKeyMods,
    panel_open: bool,
    settings_modal_open: bool,
    ime_composing: bool,
) -> GlobalSearchShortcut {
    global_search_shortcut_action(key, mods, panel_open, settings_modal_open, ime_composing)
}

impl AppView {
    /// 任意输入框（搜索框、批注框、对话框输入框等）是否处于系统输入法组字态。
    pub(crate) fn any_input_composing(&self, cx: &mut Context<Self>) -> bool {
        if self.navigation.search.read(cx).is_composing() {
            return true;
        }
        if let Some(panel) = &self.navigation.search_panel {
            if panel.input.read(cx).is_composing() {
                return true;
            }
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

    /// 窗口根捕获阶段的全局搜索快捷键：先于任何子控件动作与冒泡处理，
    /// 没有焦点或焦点失联时也能稳定拉起/关闭面板。
    pub(crate) fn handle_global_search_capture(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = GlobalKeyMods::from_gpui(ev.keystroke.modifiers);
        let action = global_search_shortcut_action(
            ev.keystroke.key.as_str(),
            mods,
            self.navigation.search_panel.is_some(),
            self.window_controls.settings_tab.is_some(),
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

        // 0.05 视频放大灯箱：Esc / F 退回正文原位续播；播放控制键直接转发到播放器。
        if self.video.lightbox.is_some() {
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

        // 0. Ctrl+K 全局搜索面板：模态吞掉其余按键；shell 的 capture 已先处理导航键，
        // 这里兜底防止漏键触发主界面快捷键。
        if self.navigation.search_panel.is_some() {
            self.handle_search_panel_key(ev, window, cx);
            return;
        }

        // 0. 设置弹窗（含 ⌘, 切换关闭）；语言下拉展开或快捷键搜索非空时 Esc 逐层收起。
        if self.window_controls.settings_tab.is_some() {
            if key == "escape" {
                let ime_consumed = self.window_controls.settings_ime_esc_consumed.replace(false);
                if !ev.is_held {
                    self.handle_settings_escape(ime_consumed, window, cx);
                }
            } else if key == "," && cmd {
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
        // 0.11 外部仓库选择器（Quiet / Obsidian）：Esc 关闭，其余按键吞掉，
        // 绝不让 Delete / Backspace / Space / Enter 穿透触发背后主图库操作。
        let had_repo_picker = self.quiet.repo_picker.is_some();
        let had_obsidian_picker = self.quiet.obsidian_picker.is_some();
        let mut repo_picker_open = had_repo_picker;
        let mut obsidian_picker_open = had_obsidian_picker;
        if apply_quiet_picker_key(&mut repo_picker_open, &mut obsidian_picker_open, key) {
            if had_obsidian_picker && !obsidian_picker_open {
                self.close_obsidian_picker();
            }
            if had_repo_picker && !repo_picker_open {
                self.close_quiet_repo_picker();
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

        if key == "," && cmd {
            self.open_settings(ui::settings_modal::SettingsTab::General, cx);
            return;
        }

        // 0.2 剪藏右栏内联输入态（底部添加标签 / 编辑批注）
        if let Some(clip) = &mut self.clip_reader {
            if clip.tag_input.is_some() || clip.editing_hl.is_some() {
                if key == "escape" && !ev.is_held {
                    clip.tag_input = None;
                    if clip.editing_hl.is_some() {
                        // Esc 取消批注编辑：不落盘，并吃掉随后可能到达的 Blur 提交。
                        clip.hl_note_cancel = true;
                        clip.peek_hl_id = None;
                    }
                    clip.editing_hl = None;
                    cx.notify();
                }
                return;
            }
        }

        // 0.3 欢迎页
        if self.welcome.is_some() {
            if key == "escape" {
                self.close_welcome();
                cx.notify();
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
            match key {
                "escape" => {
                    self.cancel_dialog(cx);
                }
                "enter" | "return" => {
                    self.confirm_dialog(cx);
                }
                _ => {}
            }
            return;
        }

        // 0.5 搜索输入框聚焦态
        if self.navigation.search_focused {
            if key == "escape" {
                if self.navigation.search_text.trim().is_empty() {
                    self.dismiss_search_bar(window, cx);
                } else {
                    self.clear_search(window, cx);
                }
            }
            return;
        }

        // 0.6 检查器原地编辑态
        if self.interaction.editing.is_some() {
            if key == "escape" {
                self.interaction.editing = None;
                cx.notify();
            } else if cmd && matches!(key, "enter" | "return") {
                self.commit_edit(window, cx);
                cx.notify();
            }
            return;
        }

        // 0.65 阅读器归档确认气泡：Esc 只收起气泡；未确认的归档绝不执行。
        if let Some(clip) = &mut self.clip_reader {
            if clip.archive_confirm_open && (!cmd || key == "escape") {
                if key == "escape" {
                    clip.archive_confirm_open = false;
                    cx.notify();
                }
                return;
            }
        }

        // 0.7 弹出菜单 / 右键菜单打开时，未带修饰键的单键不穿透到底层列表；
        // Esc 只负责收起菜单，⌘/Ctrl 组合键仍照常生效。
        if (self.navigation.popup.is_some() || self.navigation.context_menu.is_some()) && (!cmd || key == "escape") {
            if key == "escape" {
                if self.navigation.context_menu.is_some() {
                    self.navigation.context_menu = None;
                } else {
                    self.close_popup();
                }
                cx.notify();
            }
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

        // 0.85 预览层（单图灯箱 / 快看 / 详情）统一快捷键路由。
        if self.handle_preview_key(key, mods, cmd, ev, window, cx) {
            cx.notify();
            return;
        }

        // 0.4 阅读页叠层快捷键
        if self.reader.is_some() {
            match key {
                "escape" => self.close_reader(),
                "c" if cmd => self.reader_copy(cx),
                _ => {}
            }
            cx.notify();
            return;
        }

        // 0.42 纯净阅读页内查找条：Esc 关闭归还焦点，⌘/Ctrl+F 重新聚焦，
        // Enter / ⇧Enter 跳下一条 / 上一条；输入框聚焦时其余按键全让给输入。
        if self.clip_reader.as_ref().is_some_and(|c| c.find.open) {
            let focused = self
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.find.focused);
            if key == "escape" {
                self.close_reader_find(window, cx);
                return;
            }
            if key == "f" && cmd && !mods.shift {
                self.refocus_reader_find(window, cx);
                return;
            }
            // ⌘⇧F 是专注阅读，不是文本输入：查找条开着（含输入框聚焦）也照常生效，
            // 绝不被下面「输入框让键」的逻辑吞掉。
            if key == "f" && cmd && mods.shift {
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
        if key == "escape" {
            if let Some(clip) = &mut self.clip_reader {
                if clip.toc_open() {
                    clip.toc_pinned = false;
                    clip.toc_hovered = false;
                    clip.toc_dismissed = true;
                    cx.notify();
                    return;
                }
            }
        }

        // 5.4 剪藏阅读区：Shift+E 打开「更多」（含分享 / 导出；E 已统一给「归档 / 取消归档」）。
        if mods.shift && !cmd && !mods.alt && key == "e" && self.space == AppSpace::Clips {
            if self.clip_reader.is_some() {
                if self.navigation.popup == Some(PopupKind::ReaderMore) {
                    self.close_popup();
                } else {
                    self.open_popup(PopupKind::ReaderMore, false);
                }
                cx.notify();
                return;
            }
        }

        // 5.5 剪藏阅读区：划词标注撤销/重做 + 顶栏动作快捷键。
        // 搜索框、批注输入框、检查器编辑态已在上方提前 return，绝不抢文本输入框的撤销。
        if cmd && self.space == AppSpace::Clips && self.clip_reader.is_some() {
            if key == "o" || key == "O" {
                self.open_current_clip_source_url();
                cx.notify();
                return;
            }
            if key == "z" {
                if mods.shift {
                    self.redo_highlight_change(cx);
                } else if !self.undo_last_action(cx) {
                    // 没有可撤销的删除/归档时才回落划词标注撤销，不再误撤高亮。
                    self.undo_highlight_change(cx);
                }
                cx.notify();
                return;
            }
            if key == "y" {
                self.redo_highlight_change(cx);
                cx.notify();
                return;
            }
            if mods.shift {
                match key {
                    "f" => {
                        self.toggle_clip_focus(cx);
                        return;
                    }
                    "h" => {
                        if let Some(c) = &mut self.clip_reader {
                            c.annotations_open = !c.annotations_open;
                        }
                        self.close_popup();
                        cx.notify();
                        return;
                    }
                    "e" => {
                        if self.navigation.popup == Some(PopupKind::ReaderMore) {
                            self.close_popup();
                        } else {
                            self.open_popup(PopupKind::ReaderMore, false);
                        }
                        cx.notify();
                        return;
                    }
                    "a" => {
                        self.toggle_clip_archive(cx);
                        return;
                    }
                    _ => {}
                }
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

        // 5.7 图库 / 外部仓库空格快看（独立模块，与预览层共用同一套状态机）。
        if self.handle_gallery_preview_space_key(key, mods, cmd, ev, window, cx) {
            return;
        }

        // 6. 画廊主视图快捷键
        match key {
            "escape" => {
                let reader_typography = self
                    .clip_reader
                    .as_ref()
                    .is_some_and(|c| c.typography_open);
                let reader_bottom_folder = self
                    .clip_reader
                    .as_ref()
                    .is_some_and(|c| c.bottom_folder_open);
                if reader_typography {
                    // Esc 链条：先收起阅读器排版弹层。
                    if let Some(c) = &mut self.clip_reader {
                        c.typography_open = false;
                    }
                } else if reader_bottom_folder {
                    // 再收起底栏文件夹弹层。
                    if let Some(c) = &mut self.clip_reader {
                        c.bottom_folder_open = false;
                    }
                } else if self.clip_reader.as_ref().is_some_and(|c| {
                    c.pending_sel.is_some()
                        || c.active_hl_pill_open
                        || c.peek_hl_id.is_some()
                }) {
                    if let Some(c) = &mut self.clip_reader {
                        c.pending_sel = None;
                        c.sel_popover_pos = None;
                        c.active_hl_pill_open = false;
                        c.active_hl_pill_anchor = None;
                        c.peek_hl_id = None;
                        c.hover_gen = c.hover_gen.wrapping_add(1);
                        if let Some(tv) = c.tv_state.clone() {
                            tv.update(cx, |s, cx| s.clear_selection(cx));
                        }
                    }
                    cx.notify();
                } else if self.navigation.context_menu.is_some() {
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
            "a" if cmd => {
                if !self.quiet_gallery_active() {
                    self.collection.selection = self.collection.items.iter().map(|i| i.id.clone()).collect();
                    self.collection.anchor_ix = if self.collection.items.is_empty() { None } else { Some(0) };
                    self.load_selection();
                }
            }
            "=" | "+" if cmd && self.space == AppSpace::Clips => {
                let next = (self.settings.reader_font_size + 1).min(22);
                self.settings.reader_font_size = next;
                self.save_preferences();
                self.show_notice(crate::i18n::tf("正文字号 {next} px", &[("next", format!("{}", next))]));
            }
            "-" if cmd && self.space == AppSpace::Clips => {
                let next = self.settings.reader_font_size.saturating_sub(1).max(13);
                self.settings.reader_font_size = next;
                self.save_preferences();
                self.show_notice(crate::i18n::tf("正文字号 {next} px", &[("next", format!("{}", next))]));
            }
            "0" if cmd && self.space == AppSpace::Clips => {
                self.settings.reader_font_size = 15;
                self.save_preferences();
                self.show_notice(crate::i18n::t("正文字号已重置为 15 px").into());
            }
            "c" if cmd => {
                if self.space == AppSpace::Clips && self.clip_reader.is_some() {
                    self.clip_reader_copy(cx);
                } else if !self.collection.selection.is_empty() {
                    self.bg.send(Job::CopyItems(self.collection.selection.clone()));
                }
            }
            "1" if cmd => self.set_space(AppSpace::Clips, window, cx),
            "2" if cmd => self.set_space(AppSpace::Gallery, window, cx),
            "o" | "O" if !cmd && !mods.alt => {
                self.open_current_clip_source_url();
            }
            "v" if cmd => {
                // 剪贴板只有文本且含「视频类」链接时走粘贴秒存；其余保持原图片导入逻辑。
                if !self.paste_video_link(cx) {
                    let target_folder = self.current_folder_id();
                    self.import_from_clipboard(target_folder, cx);
                }
            }
            "f" if cmd => {
                if self.reader_find_available() {
                    // 纯净阅读中的文章：⌘/Ctrl+F 打开页内查找条。
                    self.open_reader_find(window, cx);
                } else if self.navigation.search_open {
                    self.dismiss_search_bar(window, cx);
                } else {
                    self.navigation.search_open = true;
                    let fh = self.navigation.search.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                }
            }
            "k" if cmd && !mods.alt && !mods.shift => {
                if !self.any_input_composing(cx) {
                    self.open_search_panel(window, cx);
                }
            }
            "e" if !cmd && !mods.alt && !mods.shift => {
                self.archive_toggle_selection(cx);
            }
            "t" if !cmd && !mods.alt && !mods.shift => {
                self.open_picker_for_selection(true, cx);
            }
            "m" if !cmd && !mods.alt && !mods.shift => {
                self.open_picker_for_selection(false, cx);
            }
            "j" if !cmd && !mods.alt && !mods.shift => {
                self.navigate_arrow("down", false, cx);
            }
            "k" if !cmd && !mods.alt && !mods.shift => {
                self.navigate_arrow("up", false, cx);
            }
            // 只认 Shift+/ 产出的 "?"：裸 "/" 不弹速查卡（避免与搜索习惯冲突）。
            "?" if !cmd && !mods.alt => {
                self.open_shortcuts(window, cx);
            }
            "u" | "U" => {
                if !cmd && self.navigation.nav == NavSel::Archived && !self.collection.selection.is_empty() {
                    let ids = self.collection.selection.clone();
                    let n = ids.len();
                    self.set_status_for(ids, ItemStatus::Filed, crate::i18n::tf("已取消归档 {n} 项", &[("n", format!("{}", n))]), cx);
                }
            }
            "\\" if cmd => {
                let next = !self.chrome.sidebar_collapsed;
                self.set_sidebar_collapsed(next);
            }
            "i" if cmd => {
                self.toggle_inspector();
            }
            "[" if cmd => self.hist_back(window, cx),
            "]" if cmd => self.hist_forward(window, cx),
            "=" | "+" if cmd => self.adjust_tile_scale(28.0),
            "-" if cmd => self.adjust_tile_scale(-28.0),
            "0" if cmd => self.adjust_tile_scale(0.0),
            "z" if cmd && !mods.shift => {
                // 图库 / 剪藏列表里的删除与归档都支持 Cmd/Ctrl+Z 多步撤回。
                if self.undo_last_action(cx) {
                    cx.stop_propagation();
                }
            }
            "delete" | "backspace" => {
                if !self.quiet_gallery_active() && !self.collection.selection.is_empty() {
                    let ids = self.collection.selection.clone();
                    if self.navigation.nav == NavSel::Trash {
                        self.open_confirm_purge_dialog(ids, cx);
                    } else {
                        self.request_trash(ids, cx);
                    }
                }
            }
            "pagedown" | "pageup" | "home" | "end" => {
                let viewport = self.collection.list_handle.bounds().size.height.as_f32();
                let content = self.collection.list_handle.content_size().height.as_f32();
                let current = -self.collection.list_handle.offset().y.as_f32();
                let target = match key {
                    "pagedown" => current + viewport * 0.9,
                    "pageup" => current - viewport * 0.9,
                    "home" => 0.0,
                    _ => (content - viewport).max(0.0),
                }
                .clamp(0.0, (content - viewport).max(0.0));
                self.collection.list_handle.set_offset(point(px(0.), px(-target)));
            }
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui_external_vaults_keyboard_tests.rs"]
mod external_vaults_keyboard_tests;
