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

impl AppView {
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

        // 0. Ctrl+K 全局搜索面板：模态吞掉其余按键；shell 的 capture 已先处理导航键，
        // 这里兜底防止漏键触发主界面快捷键。
        if self.navigation.search_panel.is_some() {
            self.handle_search_panel_key(ev, window, cx);
            return;
        }

        // 0. 快捷键速查浮层：模态吞掉其余按键；Esc 先清搜索词，再按一次关闭。
        if self.window_controls.shortcuts_open {
            if key == "escape" {
                // 以输入框里的实际文本为准，避免观察尚未同步时误判为「空」而直接关窗。
                let typed = self.window_controls.shortcut_search.read(cx).value().to_string();
                if typed.trim().is_empty() {
                    self.close_shortcuts(window, cx);
                } else {
                    self.window_controls.shortcut_query.clear();
                    self.window_controls.shortcut_search
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    cx.notify();
                }
            }
            return;
        }

        // 0. 设置弹窗（含 ⌘, 切换关闭）
        if self.window_controls.settings_tab.is_some() {
            if key == "escape" || (key == "," && cmd) {
                self.close_settings();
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
                if key == "escape" {
                    clip.tag_input = None;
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

        // 0.85 快照正文图片灯箱：Esc 关闭；单键吞掉，避免落到正文/列表。
        if self.modal.image_preview.is_some() {
            match key {
                "escape" => self.close_image_preview(),
                "0" if cmd => self.image_preview_toggle_actual(),
                "0" => self.image_preview_reset_fit(),
                "+" | "=" if !cmd => self.image_preview_zoom_step(true),
                "-" | "_" if !cmd => self.image_preview_zoom_step(false),
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // 0.9 预览层级快捷键：QuickLook / Detail 分流。
        if self.modal.overlay.is_some() {
            let mode = self.modal.overlay.as_ref().map(|ov| ov.mode);
            // 空格统一走纯状态机：按住/长按连发吞掉；快看图片再按关闭。
            // 预览层的空格一律消费：GPUI 未消费的可打印键会落到 macOS 输入上下文，
            // 触发系统提示音（详情层不响应动作，但同样要吞掉事件）。
            if key == "space" && matches!(mode, Some(PreviewMode::Detail | PreviewMode::QuickLook)) {
                let action = crate::ui::detail_view::space_press_action(
                    mode,
                    None,
                    None,
                    self.collection.items.len(),
                    ev.is_held,
                    self.collection.space_hold_opened_at.is_some(),
                );
                if let crate::ui::detail_view::SpacePress::CloseQuickLook = action {
                    self.close_preview();
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            match mode {
                Some(PreviewMode::Detail) => {
                    match key {
                        "escape" => self.close_preview(),
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "f" if !cmd => {
                            // 预留：不再有星标动作，吞掉裸 F 避免落到输入上下文。
                        }
                        "c" if cmd => {
                            if let Some(id) = self
                                .modal.overlay
                                .as_ref()
                                .and_then(|ov| self.collection.items.get(ov.index))
                                .map(|i| i.id.clone())
                            {
                                self.bg.send(Job::CopyItems(vec![id]));
                            }
                        }
                        "delete" | "backspace" => {
                            if self.preview_source() == PreviewSource::Gallery {
                                self.delete_current_preview_item(cx);
                            }
                        }
                        "0" if cmd => self.toggle_preview_actual(),
                        "0" => self.overlay_reset_fit(),
                        "+" | "=" if !cmd => self.overlay_zoom_step(true),
                        "-" | "_" if !cmd => self.overlay_zoom_step(false),
                        "i" if cmd => self.toggle_inspector(),
                        "?" if !cmd => self.open_shortcuts(window, cx),
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
                Some(PreviewMode::QuickLook) => {
                    match key {
                        "escape" => self.close_preview(),
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "enter" | "return" => {
                            if let Some(ix) = self.modal.overlay.as_ref().map(|ov| ov.index) {
                                if self.preview_source() == PreviewSource::Quiet {
                                    self.open_quiet_detail(ix, cx);
                                } else {
                                    self.open_detail(ix, cx);
                                }
                            }
                        }
                        "0" if cmd => self.toggle_preview_actual(),
                        "0" => self.overlay_reset_fit(),
                        "+" | "=" if !cmd => self.overlay_zoom_step(true),
                        "-" | "_" if !cmd => self.overlay_zoom_step(false),
                        "1" => {
                            if let Some(ov) = &mut self.modal.overlay {
                                ov.actual = true;
                                ov.zoom = 1.0;
                                ov.pan = point(px(0.), px(0.));
                            }
                        }
                        "f" if !cmd => {
                            // 预留：不再有星标动作，吞掉裸 F 避免落到输入上下文。
                        }
                        "c" if cmd => {
                            if let Some(id) = self
                                .modal.overlay
                                .as_ref()
                                .and_then(|ov| self.collection.items.get(ov.index))
                                .map(|i| i.id.clone())
                            {
                                self.bg.send(Job::CopyItems(vec![id]));
                            }
                        }
                        "delete" | "backspace" => {
                            if self.preview_source() == PreviewSource::Gallery {
                                self.delete_current_preview_item(cx);
                            }
                        }
                        "i" if cmd => self.toggle_inspector(),
                        "?" if !cmd => self.open_shortcuts(window, cx),
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
                _ => {}
            }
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

        // 5.7 图库空格：优先已选，其次当前悬停卡片；短按/长按由 key_up 收尾。
        // 空格属于预览交互，无论最终是否打开快看（无目标、长按连发等）都由应用消费：
        // GPUI 未消费的可打印键会落到 macOS 输入上下文，触发系统提示音。
        // Quiet 只读仓库走同一条透明毛玻璃快看，但目标来自 Quiet 选中/悬停。
        if self.space == AppSpace::Gallery
            && self.quiet_gallery_active()
            && key == "space"
            && self.modal.overlay.is_none()
            && !cmd
            && !mods.shift
            && !mods.alt
        {
            cx.stop_propagation();
            if !ev.is_held {
                let selected = self.quiet.selected_flat_index();
                if let crate::ui::detail_view::SpacePress::Open(ix) =
                    crate::ui::detail_view::space_press_action(
                        None,
                        selected,
                        self.quiet.hovered,
                        self.quiet.flat.len(),
                        ev.is_held,
                        self.collection.space_hold_opened_at.is_some(),
                    )
                {
                    self.open_quiet_quicklook(ix, window, cx);
                    cx.notify();
                }
            }
            return;
        }
        if self.space == AppSpace::Gallery
            && !matches!(self.navigation.nav, NavSel::QuietRepo(_))
            && key == "space"
            && self.modal.overlay.is_none()
            && !cmd
            && !mods.shift
            && !mods.alt
        {
            cx.stop_propagation();
            if !ev.is_held {
                let selected = self
                    .collection.selection
                    .first()
                    .and_then(|id| self.collection.items.iter().position(|item| &item.id == id));
                if let crate::ui::detail_view::SpacePress::Open(ix) =
                    crate::ui::detail_view::space_press_action(
                        None,
                        selected,
                        self.collection.hovered_gallery_item,
                        self.collection.items.len(),
                        ev.is_held,
                        self.collection.space_hold_opened_at.is_some(),
                    )
                {
                    // 视频没有图片灯箱：Space 直接进阅读栏/播放器。
                    if self
                        .collection
                        .items
                        .get(ix)
                        .is_some_and(|item| item.kind == crate::api::ItemKind::Video)
                    {
                        self.open_any(ix, window, cx);
                    } else {
                        self.open_quicklook_from_gallery(ix, window, cx);
                    }
                    cx.notify();
                }
            }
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
                } else if self
                    .clip_reader
                    .as_ref()
                    .and_then(|c| c.pending_sel.as_ref())
                    .is_some()
                {
                    if let Some(c) = &mut self.clip_reader {
                        c.pending_sel = None;
                        if let Some(tv) = c.tv_state.clone() {
                            tv.update(cx, |s, cx| s.clear_selection(cx));
                        }
                    }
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
                    // Quiet 图库是只读浏览视图：Enter 不打开图库条目，也不产生隐藏选中。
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
                self.show_notice(format!("正文字号 {next} px"));
            }
            "-" if cmd && self.space == AppSpace::Clips => {
                let next = self.settings.reader_font_size.saturating_sub(1).max(13);
                self.settings.reader_font_size = next;
                self.save_preferences();
                self.show_notice(format!("正文字号 {next} px"));
            }
            "0" if cmd && self.space == AppSpace::Clips => {
                self.settings.reader_font_size = 15;
                self.save_preferences();
                self.show_notice("正文字号已重置为 15 px".into());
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
                self.open_search_panel(window, cx);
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
                    self.set_status_for(ids, ItemStatus::Filed, format!("已取消归档 {n} 项"), cx);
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
